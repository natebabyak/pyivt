"""Missing cells and legends against Beyond 20/20's File Summary and cell display.

See docs/investigations/missing-values.md for how the references were captured.
"""

import csv
import hashlib
import json
import struct
from math import prod
from pathlib import Path

import pyarrow.compute as pc
import pyivt
import pytest
from arrow_helpers import expanded_table, plain_table
from conftest import DATA_DIR
from test_metadata import _replace_records, _text_record, _zero_suppress
from test_typed_arrow import _typed_fixture

FIXTURES = Path(__file__).parent / "fixtures" / "missing-values"
EXPORTS = json.loads((FIXTURES / "browser-exports.json").read_text(encoding="utf-8"))
DEFAULT_ENTRY = (1, "-", "Default Missing Value", "Valeur manquante par défaut")
TYPED_LEGEND = [
    (1, "x", "Suppressed", "Confidentiel"),
    (2, "..", "Not available", "Non disponible"),
]


def _source(sha256: str) -> Path:
    path = DATA_DIR / f"{sha256}.ivt"
    if not path.is_file():
        pytest.skip("corpus file is not available")
    return path


def _legend(meta):
    return [
        (entry.code, entry.symbol, entry.description.en, entry.description.fr)
        for entry in meta.missing_values
    ]


def _with_mode(data: bytes, mode: int, compressed: bool = False) -> bytes:
    settings = bytearray(_text_record(bytes(32)))
    struct.pack_into("<H", settings, 4 + 2, mode)
    record = _zero_suppress(settings) if compressed else bytes(settings)
    return _replace_records(data, 544, {2: record})


def _without_legend(data: bytes) -> bytes:
    changed = bytearray(data)
    changed[698 : 698 + 14] = bytes(14)
    return bytes(changed)


def _opened(data: bytes, tmp_path):
    """The same table opened from bytes and from a path."""
    path = tmp_path / "table.ivt"
    path.write_bytes(data)
    return pyivt.open(data), pyivt.open(path)


@pytest.mark.parametrize("export", EXPORTS["files"], ids=lambda e: e["export"])
def test_missing_cells_match_beyond_display(export):
    """A missing cell is null and carries the symbol that Beyond displays."""
    path = FIXTURES / export["export"]
    assert hashlib.sha256(path.read_bytes()).hexdigest() == export["sha256"]
    ivt = pyivt.open(_source(export["input_sha256"]))
    table = ivt.to_arrow(select=export["selection"])
    detailed = plain_table(expanded_table(ivt))
    for slug, member in export["selection"].items():
        detailed = detailed.filter(pc.equal(detailed[slug], member))
    with path.open(encoding="cp1252", newline="") as source:
        rows = list(csv.reader(source))[1:]
    shown = [cell for row in rows for cell in row[1:]]
    assert len(shown) == export["cells"] == table.num_rows == detailed.num_rows
    names = {
        entry.symbol: entry.description.en for entry in ivt.metadata.missing_values
    }
    missing = 0
    for cell, value, symbol, status in zip(
        shown,
        table["value"].to_pylist(),
        detailed["symbol"].to_pylist(),
        detailed["status"].to_pylist(),
        strict=True,
    ):
        if cell in names:
            missing += 1
            assert (value, symbol, status) == (None, cell, names[cell])
        else:
            assert value == pytest.approx(float(cell), abs=0.0500001)
            assert symbol is None and status is None
    assert missing == export["missing"]


def test_every_missing_cell_of_98100015_matches_beyond_display():
    """Both kinds of missing cell in one table, including mask-free zero cells."""
    reference = json.loads((FIXTURES / "98100015-browser.json").read_text())
    ivt = pyivt.open(_source(reference["input_sha256"]))
    columns = ivt._layout.counts[1]
    expected: list[str | None] = [None] * reference["cells"]
    for group in reference["missing"]:
        for row in group["rows"]:
            for column in group["columns"]:
                expected[(row - 1) * columns + column - 1] = group["symbol"]
    table = ivt.to_arrow()
    detailed = plain_table(expanded_table(ivt))
    assert detailed["symbol"].to_pylist() == expected
    assert table["value"].is_null().to_pylist() == [s is not None for s in expected]
    # Beyond does not distinguish a stated ".." from an unstated reason.
    statuses = detailed["status_code"].to_pylist()
    assert (statuses.count(-1), statuses.count(3)) == (964, 1)
    # Missing cells are part of the File Summary's "Number of Datapoints".
    assert ivt.metadata.number_of_datapoints == table.num_rows == reference["cells"]


def test_datapoints_include_missing_cells_and_legend_does_not_count_them():
    ivt = pyivt.open(_typed_fixture())
    table = ivt.to_arrow()
    meta = ivt.metadata
    assert table["value"].null_count == 3
    assert meta.number_of_datapoints == table.num_rows == 12
    assert meta.number_of_datapoints == prod(dim.items for dim in meta.dimensions)
    # The legend lists kinds of missing value, whether or not a cell uses them.
    assert _legend(meta) == TYPED_LEGEND


@pytest.mark.parametrize("compressed", [False, True])
@pytest.mark.parametrize(
    "mode, stored, default",
    [
        (0, [], []),
        (1, TYPED_LEGEND, [DEFAULT_ENTRY]),
        (3, TYPED_LEGEND, [DEFAULT_ENTRY]),
    ],
)
def test_legend_follows_missing_value_mode(tmp_path, mode, stored, default, compressed):
    data = _with_mode(_typed_fixture(), mode, compressed)
    for ivt in _opened(data, tmp_path):
        assert _legend(ivt.metadata) == stored
        # Beyond labels missing cells even when its summary has no legend.
        assert expanded_table(ivt)["symbol"].to_pylist()[1:3] == ["x", ".."]
    for ivt in _opened(_without_legend(data), tmp_path):
        assert _legend(ivt.metadata) == default


def test_unusable_settings_report_only_a_stored_legend(tmp_path):
    for record in (b"", _text_record(b"short")):
        data = _replace_records(_typed_fixture(), 544, {2: record})
        for ivt in _opened(data, tmp_path):
            assert _legend(ivt.metadata) == TYPED_LEGEND
        for ivt in _opened(_without_legend(data), tmp_path):
            assert _legend(ivt.metadata) == []


def test_status_without_a_legend_entry_is_null_with_no_symbol(tmp_path):
    """Beyond reports an index error for such a cell instead of a symbol."""
    # Keep only legend entry 1, then drop the legend, which leaves the default.
    index = struct.pack("<BBHHII", 4, 2, 1, 2, 1, 2)
    shortened = _replace_records(_typed_fixture(), 698, {0: index})
    for data, symbol in [(shortened, "x"), (_without_legend(shortened), "-")]:
        for ivt in _opened(data, tmp_path):
            assert [entry.code for entry in ivt.metadata.missing_values] == [1]
            detailed = expanded_table(ivt)
            assert detailed["status_code"].to_pylist()[1:3] == [1, 2]
            assert detailed["symbol"].to_pylist()[1:3] == [symbol, None]
            assert detailed["status"].to_pylist()[2] is None
            assert ivt.to_arrow()["value"].to_pylist()[1:3] == [None, None]


def _patched(export_name: str, mode: int, blank: bool = False) -> bytes:
    export = next(e for e in EXPORTS["files"] if e["export"].startswith(export_name))
    data = bytearray(_with_mode(_source(export["input_sha256"]).read_bytes(), mode))
    if blank:
        directory = struct.unpack_from("<I", data, 558)[0]
        data[directory : directory + 8] = bytes(8)
    return bytes(data)


@pytest.mark.parametrize(
    "mode, blank, expected",
    [
        # Values that Beyond displays for these patched copies; None is "-".
        (0, False, [0.0, 42104.0, 30615.0, 23309.0, 23709.0]),
        (1, False, [0.0, 42104.0, 30615.0, 23309.0, 23709.0]),
        (1, True, [0.0] * 5),
        (3, False, [None, 42104.0, 30615.0, 23309.0, 23709.0]),
        (3, True, [None] * 5),
    ],
)
def test_zeros_without_a_mask_follow_missing_value_mode(mode, blank, expected):
    ivt = pyivt.open(_patched("EDDTAB39", mode, blank))
    assert ivt.to_arrow()["value"].to_pylist()[:5] == expected
    assert expanded_table(ivt)["symbol"].to_pylist()[:5] == [
        "-" if value is None else None for value in expected
    ]


def test_reading_missing_values_does_not_change_table_identity():
    plain = pyivt.open(_typed_fixture())
    read = pyivt.open(_typed_fixture())
    assert read.metadata.missing_values
    assert plain.to_arrow().schema.metadata == read.to_arrow().schema.metadata
