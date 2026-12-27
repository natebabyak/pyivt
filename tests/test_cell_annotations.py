"""Opt-in status_code and footnote_numbers columns.

StatCan's official CSVs give an independent symbol for every cell; see
tests/fixtures/statcan-symbols/README.md.
"""

import json
import struct
from pathlib import Path

import pyarrow as pa
import pyivt
import pytest
from arrow_helpers import expanded_table
from conftest import DATA_DIR
from test_typed_arrow import _typed_fixture

FIXTURES = Path(__file__).parent / "fixtures"
SYMBOLS = json.loads(
    (FIXTURES / "statcan-symbols" / "symbols.json").read_text(encoding="utf-8")
)
CORPUS = {
    entry["product_id"]: entry["sha256"]
    for entry in json.loads(
        (FIXTURES.parent / "corpus" / "training.json").read_text(encoding="utf-8")
    )["files"]
}
STATUSES = [0, 1, 2, 0, 0, 0, 0, 0, 0, 0, 1, 0]
FOOTNOTES = [[1, 2], [], [], [], [], [2], [], [], [], [], [], [1]]


@pytest.mark.parametrize("table", SYMBOLS, ids=lambda t: t["product"])
def test_annotations_match_every_official_csv_symbol(table):
    path = DATA_DIR / f"{CORPUS[table['product']]}.ivt"
    if not path.is_file():
        pytest.skip("corpus file is not available")
    ivt = pyivt.open(path)
    meta = ivt.metadata
    exported = ivt.to_arrow(status_codes=True, footnotes=True)
    assert exported.num_rows == table["cells"]
    missing = {entry.code: entry.symbol for entry in meta.missing_values}
    notes = {note.number: note.symbol for note in meta.footnotes}
    # The CSV writes footnote "(R)" as "r" and separates symbols with commas.
    actual: dict[int, list[str]] = {}
    for row, (value, status, numbers) in enumerate(
        zip(
            exported["value"].to_pylist(),
            exported["status_code"].to_pylist(),
            exported["footnote_numbers"].to_pylist(),
            strict=True,
        )
    ):
        assert (value is None) == (status != 0)
        symbols = [{"(R)": "r", "(E)": "E"}[notes[number]] for number in numbers]
        if status:
            symbols.append(missing[status])
        if symbols:
            actual[row] = sorted(symbols)
    expected = {
        row: sorted(symbol.split(","))
        for symbol, rows in table["symbols"].items()
        for row in rows
    }
    assert actual == expected


def test_stated_and_unstated_reasons_stay_apart():
    """98100015 shows ".." for 964 unstated cells and "..." for one stated cell."""
    path = DATA_DIR / f"{CORPUS['98100015']}.ivt"
    if not path.is_file():
        pytest.skip("corpus file is not available")
    codes = pyivt.open(path).to_arrow(status_codes=True)["status_code"].to_pylist()
    assert (codes.count(-1), codes.count(3)) == (964, 1)
    assert set(codes) == {-1, 0, 3}


@pytest.mark.parametrize("source_kind", ["bytes", "path"])
def test_columns_are_opt_in_and_follow_value(source_kind, tmp_path):
    data = _typed_fixture()
    path = tmp_path / "typed.ivt"
    path.write_bytes(data)
    ivt = pyivt.open(data if source_kind == "bytes" else path)
    plain = ivt.to_arrow()
    assert plain.column_names == ["geography", "measure", "time", "value"]
    status = pa.field("status_code", pa.int16(), nullable=False)
    notes = pa.field("footnote_numbers", pa.list_(pa.uint16()), nullable=False)
    for options, fields in [
        ({"status_codes": True}, [status]),
        ({"footnotes": True}, [notes]),
        ({"status_codes": True, "footnotes": True}, [status, notes]),
    ]:
        table = ivt.to_arrow(**options)
        assert list(table.schema)[4:] == fields
        assert table.select(plain.column_names).equals(plain, check_metadata=True)
        for name, expected in [
            ("status_code", STATUSES),
            ("footnote_numbers", FOOTNOTES),
        ]:
            if name in table.column_names:
                assert table[name].to_pylist() == expected
    # Codes are plain numbers, so an export does not load either legend.
    assert not ivt.metadata._loaded("footnotes")
    assert not ivt.metadata._loaded("missing_values")
    assert [(n.number, n.symbol) for n in ivt.metadata.footnotes] == [
        (1, "(E)"),
        (2, "(R)"),
    ]


def test_selections_and_batches_keep_annotations_on_their_cells():
    ivt = pyivt.open(_typed_fixture())
    options = {"status_codes": True, "footnotes": True}
    table = ivt.to_arrow(select={"geography": 1, "time": [3, 1]}, **options)
    rows = [0, 2, 3, 5]
    assert table["status_code"].to_pylist() == [STATUSES[row] for row in rows]
    assert table["footnote_numbers"].to_pylist() == [FOOTNOTES[row] for row in rows]
    whole = ivt.to_arrow(**options)
    for batch_size in (1, 5, 100):
        with ivt.iter_batches(batch_size=batch_size, **options) as reader:
            assert reader.schema.equals(whole.schema, check_metadata=True)
            assert reader.read_all().combine_chunks().equals(whole.combine_chunks())
    empty = ivt.to_arrow(select={"measure": []}, **options)
    assert empty.num_rows == 0
    assert empty.schema.equals(whole.schema)


def test_public_columns_agree_with_the_detailed_stream(demo_ivt):
    ivt = pyivt.open(demo_ivt.path)
    if ivt.metadata.number_of_datapoints > 500_000:
        pytest.skip("covered by the smaller tables")
    table = ivt.to_arrow(status_codes=True, footnotes=True)
    detailed = expanded_table(ivt)
    assert table["status_code"].to_pylist() == detailed["status_code"].to_pylist()
    assert table["footnote_numbers"].equals(detailed["footnote_numbers"])
    numbers = {note.number for note in ivt.metadata.footnotes}
    assert set(table["footnote_numbers"].combine_chunks().flatten().to_pylist()) <= (
        numbers
    )


def test_damaged_footnote_ids_fail_only_the_footnote_export():
    data = bytearray(_typed_fixture())
    record = struct.pack("<BBHHHHB", 2, 1, 3, 2, 193, 449, 0b0110_0000)
    assert data.count(record) == 1
    data[data.index(record) + 1] = 3  # Ids are 1, 2, 4 or 8 bits wide.
    ivt = pyivt.open(bytes(data))
    assert ivt.to_arrow(status_codes=True)["status_code"].to_pylist() == STATUSES
    with pytest.raises(pyivt.CorruptFileError, match="footnote id width 3") as raised:
        ivt.to_arrow(footnotes=True)
    assert raised.value.entry == 0


def test_memory_estimate_includes_the_optional_columns():
    data = _typed_fixture()
    ivt = pyivt.open(data)
    limit = len(data) + 1_048_576 + 12 * (9 + 3)
    assert ivt.to_arrow(max_memory_bytes=limit).num_rows == 12
    for options, extra in [({"status_codes": True}, 2), ({"footnotes": True}, 20)]:
        with pytest.raises(pyivt.ResourceLimitError) as raised:
            ivt.to_arrow(max_memory_bytes=limit, **options)
        assert raised.value.estimate == limit + 12 * extra


def test_a_dimension_cannot_take_an_optional_column_name():
    ivt = pyivt.open(_typed_fixture(measure_name="Status code"))
    table = ivt.to_arrow(status_codes=True)
    assert table.column_names == [
        "geography",
        "status_code_2",
        "time",
        "value",
        "status_code",
    ]


def test_built_in_legend_entry_is_not_marked_as_stored():
    data = bytearray(_typed_fixture())
    assert [m.stored for m in pyivt.open(bytes(data)).metadata.missing_values] == [
        True,
        True,
    ]
    data[698 : 698 + 14] = bytes(14)
    (entry,) = pyivt.open(bytes(data)).metadata.missing_values
    assert (entry.symbol, entry.code, entry.stored) == ("-", 1, False)
