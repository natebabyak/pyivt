"""Release gate: Arrow exports against independent StatCan and Beyond references.

Every expected value comes from a checked-in official StatCan CSV or a Beyond
20/20 Professional Browser export, never from pyivt. The IVT inputs are checked
in too, so the gate needs no download.

release.yml runs this file against every built wheel. Keep it importable with
only pytest and pyarrow installed, and use only pyivt's public API.
"""

import csv
import gzip
import hashlib
import re
from dataclasses import dataclass
from itertools import product
from math import prod
from pathlib import Path

import pyarrow as pa
import pyarrow.compute as pc
import pyivt
import pytest

FIXTURES = Path(__file__).resolve().parent / "fixtures"

Cells = dict[tuple[int, ...], float | None]


@dataclass(frozen=True)
class Reference:
    ivt: str
    ivt_sha256: str
    csv: str
    csv_sha256: str
    # Member counts in dimension order.
    counts: tuple[int, ...]
    # Counted in the reference file. They keep both kinds of cell in the gate.
    zeros: int
    missing: int
    # A Beyond export shows one slice: the labels of the members that it fixes,
    # as {dimension: label}, and the dimensions on its rows and columns. An
    # official CSV has the whole table and leaves these empty.
    fixed: tuple[tuple[str, str], ...] = ()
    axes: tuple[str, str] | None = None
    # The symbol that Beyond displays for a missing cell of this table.
    symbol: str | None = None
    # Beyond rounds what it displays. 0 requires exact equality.
    tolerance: float = 0.0


REFERENCES = [
    # Every cell of two official CSVs, with two and three dimensions.
    Reference(
        ivt="98100018-paged.ivt",
        ivt_sha256="83b1655af6af255f1f4611907892d81caed70a30eda0fc14294dbfb1ab2de56f",
        csv="98100018.csv",
        csv_sha256="402f935ce08bde6d4ae1aac9a52770d538eb9edf5b5065ae27b8dd3d6cf23045",
        counts=(105, 11),
        zeros=5,
        missing=0,
    ),
    Reference(
        ivt="heldout/98100036.ivt",
        ivt_sha256="d730c2e93aa3717f26ba4be37fbe66ee0cead189417c50de8e1a2da0a20c659a",
        csv="heldout/98100036.csv.gz",
        csv_sha256="9dc63e147893c56b1ff0da089f199d12d895c28a75db548fa6e01a962a871cc5",
        counts=(14, 3, 8),
        zeros=3,
        missing=0,
    ),
    # Deleted member: the three years use physical slots 0, 1 and 3, and their
    # codes are not in date order.
    Reference(
        ivt="legacy/tb611996.ivt",
        ivt_sha256="d80a6a7b9c3e55a6ef1f4e3e6cd8c0466990cbee6409e3a3bb690b36cf3acd24",
        csv="legacy/tb611996-browser.csv",
        csv_sha256="1d08d144fe03d7b79c3953f8395c3f6c586ba19aed45e7cf10e63edfc84f10d8",
        counts=(36, 3, 14, 3),
        zeros=3,
        missing=0,
        fixed=(("cause", "All causes"), ("sex", "Male")),
        axes=("region", "annual_rate"),
    ),
    # Sparse axis: 322 industries in 2,048 allocated slots.
    Reference(
        ivt="legacy/PROVSIC3.ivt",
        ivt_sha256="edf82d781529c7a674607b7cdeb6cbd6f5a25d147ded6c38bffb5e05f2e31593",
        csv="legacy/PROVSIC3-browser.csv",
        csv_sha256="b2c8c996a757feea05f9bb6ed913e53a2f84a575b778a8dfd42dba93f9911fc0",
        counts=(13, 322, 9),
        zeros=1544,
        missing=0,
        fixed=(("prov_can", "Newfoundland"),),
        axes=("industry_groups", "empclass"),
    ),
    # A missing cell beside real zeros. The page mask alone tells them apart.
    Reference(
        ivt="missing-values/00060208.ivt",
        ivt_sha256="c718ec9fe1a88b73dea032c9fd314c4450201d06676305fc53571d55b71f4a28",
        csv="missing-values/00060208-browser.csv",
        csv_sha256="0c82ae15428a7f706c18ce22079e632bd52e9266ff78f5df8d78f10537edf205",
        counts=(1, 8, 13, 4),
        zeros=6,
        missing=1,
        fixed=(
            ("quantifier", "Number of women who had a pap smear within past year."),
            ("age", "Total"),
        ),
        axes=("region", "periods"),
        symbol="-",
    ),
    # Missing cells that the file stores as 0.0 without a mask.
    Reference(
        ivt="missing-values/EDDTAB39.ivt",
        ivt_sha256="5fee95730912cd8e6a40c87ea7e0dfcc1db77c59c817f005ac65f0a044ae307a",
        csv="missing-values/EDDTAB39-browser.csv",
        csv_sha256="4dcb65aec2710475b2c7c09fdee5e1683957d81ac1c486ff3f059730c20dfb6e",
        counts=(11, 2, 10, 5),
        zeros=0,
        missing=10,
        fixed=(("geography", "CANADA"), ("number_and", "Farms reporting")),
        axes=("variables", "1976_96"),
        symbol="-",
    ),
    # Missing cells with a reason stated in the file.
    Reference(
        ivt="missing-values/98100017.ivt",
        ivt_sha256="47ffb2b43e083b83853c814467f0ca1c4fa09bffe2e0df7594f780108589de1c",
        csv="missing-values/98100017-browser.csv",
        csv_sha256="66974353de1edd58dea5ba5719341959d32623db4d93e238160f86c8684a9434",
        counts=(14, 25, 4),
        zeros=0,
        missing=2,
        fixed=(("geography", "Canada"),),
        axes=("census_year", "population_and_dwelling_counts_4"),
        symbol="...",
        tolerance=0.0500001,
    ),
]


def _pinned(name: str, sha256: str) -> bytes:
    data = (FIXTURES / name).read_bytes()
    if name.endswith(".gz"):
        data = gzip.decompress(data)
    assert hashlib.sha256(data).hexdigest() == sha256, f"{name} changed"
    return data


def _member_codes(ivt: pyivt.Ivt) -> dict[str, dict[str, int]]:
    """The code of each member by its English label, for each dimension."""
    codes: dict[str, dict[str, int]] = {}
    for row in ivt.to_member_table().to_pylist():
        # The references omit indentation, and Beyond shows a year, not a date.
        label = row["label"].strip().removesuffix("-01-01")
        members = codes.setdefault(row["dimension"], {})
        assert label not in members, f"ambiguous label {label!r}"
        members[label] = row["code"]
    return codes


def _official_cells(reference: Reference, codes: dict[str, dict[str, int]]) -> Cells:
    """Read a StatCan CSV, which numbers every member itself.

    "Coordinate" has the ordinals of all dimensions but the last, and the
    value columns end in the ordinal of the last one: "Gender (8):Men+[2]".
    """
    text = _pinned(reference.csv, reference.csv_sha256).decode("utf-8-sig")
    header, *rows = [row for row in csv.reader(text.splitlines()) if row]
    at = header.index("Coordinate")
    columns = []
    for index in range(at + 1, len(header), 2):
        match = re.fullmatch(r".*?\(\d+\):\s*(.*?)\s*\[(\d+)\]", header[index])
        assert match, header[index]
        assert header[index + 1] in {"Symbol", "Symbols"}
        columns.append((index, match[1], int(match[2])))
    *outer, last = codes.values()
    assert last == {label: ordinal for _, label, ordinal in columns}
    cells: Cells = {}
    for row in rows:
        ordinals = tuple(int(part) for part in row[at].split("."))
        # Columns 0 to 2 are REF_DATE, GEO and DGUID.
        labels = [row[1], *row[3:at]]
        assert ordinals == tuple(
            members[label.strip()] for members, label in zip(outer, labels, strict=True)
        )
        for index, _, ordinal in columns:
            key = (*ordinals, ordinal)
            assert key not in cells
            cells[key] = float(row[index]) if row[index] else None
    return cells


def _beyond_cells(reference: Reference, codes: dict[str, dict[str, int]]) -> Cells:
    """Read a Beyond export, which names the members on its rows and columns."""
    assert reference.axes
    text = _pinned(reference.csv, reference.csv_sha256).decode("cp1252")
    header, *rows = csv.reader(text.splitlines())
    row_axis, column_axis = reference.axes
    position = {slug: codes[slug][label] for slug, label in reference.fixed}
    cells: Cells = {}
    for row in rows:
        position[row_axis] = codes[row_axis][row[0].strip()]
        for label, shown in zip(header[1:], row[1:], strict=True):
            position[column_axis] = codes[column_axis][label.strip()]
            key = tuple(position[slug] for slug in codes)
            assert key not in cells
            cells[key] = None if shown == reference.symbol else float(shown)
    return cells


def _slice(reference: Reference, codes: dict[str, dict[str, int]]) -> dict[str, int]:
    """The selection that exports only the cells of the reference."""
    return {slug: codes[slug][label] for slug, label in reference.fixed}


def _assert_cells(actual: Cells, expected: Cells, tolerance: float) -> None:
    assert actual.keys() == expected.keys()
    wrong = {
        key: (actual[key], value)
        for key, value in expected.items()
        if (
            actual[key] is not value
            if actual[key] is None or value is None
            else abs(actual[key] - value) > tolerance
        )
    }
    assert not wrong, f"{len(wrong)} cells differ as (actual, reference): {wrong}"


@pytest.fixture(params=REFERENCES, ids=lambda reference: Path(reference.ivt).stem)
def reference(request) -> Reference:
    return request.param


@pytest.fixture
def ivt(reference) -> pyivt.Ivt:
    _pinned(reference.ivt, reference.ivt_sha256)
    return pyivt.open(FIXTURES / reference.ivt)


def test_full_export_matches_reference(reference, ivt):
    """Dimension positions, values and nulls, for every cell of the reference."""
    codes = _member_codes(ivt)
    read = _beyond_cells if reference.axes else _official_cells
    expected = read(reference, codes)
    shape = reference.counts[-2:] if reference.axes else reference.counts
    assert len(expected) == prod(shape)
    assert sum(value == 0 for value in expected.values()) == reference.zeros
    assert sum(value is None for value in expected.values()) == reference.missing

    table = ivt.to_arrow()
    assert table.column_names == [*codes, "value"]
    # Each coordinate appears once, with the last dimension changing fastest.
    positions = list(zip(*(table[slug].to_pylist() for slug in codes), strict=True))
    assert positions == list(product(*(range(1, n + 1) for n in reference.counts)))
    cells = dict(zip(positions, table["value"].to_pylist(), strict=True))
    _assert_cells({key: cells[key] for key in expected}, expected, reference.tolerance)

    # The same cells, exported on their own instead of read from the full table.
    fixed = _slice(reference, codes)
    selected = ivt.to_arrow(select=fixed)
    kept = [
        selected[slug].to_pylist()
        if slug not in fixed
        else [fixed[slug]] * selected.num_rows
        for slug in codes
    ]
    actual = dict(
        zip(zip(*kept, strict=True), selected["value"].to_pylist(), strict=True)
    )
    assert len(actual) == selected.num_rows
    _assert_cells(actual, expected, reference.tolerance)


def test_selections_and_batches_match_full_export(reference, ivt):
    codes = _member_codes(ivt)
    full = ivt.to_arrow()
    first, *_, last = codes
    selections = [
        {},
        _slice(reference, codes),
        # Every other member of each dimension, listed backwards.
        {slug: list(range(len(codes[slug]), 0, -2)) for slug in codes},
        # A dropped outer dimension and a filtered inner one.
        {first: len(codes[first]), last: [1, len(codes[last])]},
    ]
    for select in selections:
        expected = full
        for slug, chosen in select.items():
            wanted = chosen if isinstance(chosen, list) else [chosen]
            expected = expected.filter(
                pc.is_in(expected[slug], value_set=pa.array(wanted, pa.int32()))
            )
        # A dimension fixed by a single code has no column.
        dropped = {slug for slug, chosen in select.items() if isinstance(chosen, int)}
        expected = expected.select(
            [name for name in full.column_names if name not in dropped]
        )
        assert expected.num_rows > 0
        table = ivt.to_arrow(select=select)
        assert table.equals(expected), select

        reader = ivt.iter_batches(select=select, batch_size=7)
        batches = list(reader)
        assert len(batches) > 1 or table.num_rows <= 7
        assert all(0 < batch.num_rows <= 7 for batch in batches)
        streamed = pa.Table.from_batches(batches, reader.schema)
        assert streamed.equals(table, check_metadata=True), select
