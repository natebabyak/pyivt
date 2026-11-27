"""Regression tests for NAT-474: coordinate assignment and fail-fast layout validation."""

import struct
from datetime import date

import pyarrow as pa
import pyivt
import pytest
from arrow_helpers import expanded_table


def _vector(width: int, payload: bytes) -> bytes:
    assert len(payload) % width == 0
    return struct.pack("<BBH", width, 1, len(payload) // width) + payload


def _text_members(*values: str) -> bytes:
    payload = bytearray(struct.pack("<H", len(values)))
    for value in values:
        encoded = value.encode("cp1252")
        payload.extend(bytes([len(encoded)]) + encoded + b"\0")
    return _vector(1, bytes(payload))


def _code_matrix(
    rows: list[tuple[int, str, int]],
) -> bytes:
    """Build a 22-byte-row Code component (type 0x0140).

    Each entry is `(signed_len, text, formula_record)`:
    - `signed_len > 0`: live member (with optional formula record ordinal at +18)
    - `signed_len == 0`: empty/unallocated slot
    - `signed_len < 0`: deleted tombstone slot (Brwpro.exe 0x140206468)
    """
    stride = 22
    out = bytearray(struct.pack("<BBHH", 1, 2, len(rows), stride))
    for signed_len, text, formula_record in rows:
        row = bytearray(stride)
        raw = text.encode("cp1252")
        if signed_len > 0:
            assert signed_len == len(raw) and signed_len <= 17
            row[0] = signed_len
            row[1 : 1 + signed_len] = raw
            struct.pack_into("<i", row, 18, formula_record)
        else:
            row[0] = signed_len & 0xFF
            if raw:
                row[1 : 1 + min(len(raw), 17)] = raw[:17]
        out.extend(row)
    return bytes(out)


def _time_matrix(serials: list[int]) -> bytes:
    """Build an 8-byte-row Time component (type 0x0180).

    `serial > 0` is live, `0` is empty, `< 0` is a deleted tombstone.
    """
    out = bytearray(struct.pack("<BBHH", 1, 2, len(serials), 8))
    for serial in serials:
        out.extend(struct.pack("<iI", serial, 0))
    return bytes(out)


def _build_v4_ivt(
    axes: list[dict],
    cells: dict[tuple[int, ...], float | None],
    *,
    version: int = 4,
    dir_count_override: int | None = None,
) -> bytes:
    """Build a native IVT using Beyond 20/20's exact bit-packed cell addressing.

    Each axis dict has:
    - `name`: str
    - `items`: int (declared live member count)
    - `alloc_bits`: int (stored at axis matrix row+4)
    - `kind`: int (0=normal, 1=geo, 2=time)
    - `fields`: list of `(name, kind_code, record_bytes)`
    - `extra`: optional list of extra directory records (e.g. formula records)

    `cells` maps *physical* coordinate tuples `(p0, p1, ...)` to f64 values
    (or `None` for missing). Unmentioned physical coordinates are missing.
    """
    data = bytearray(1024)
    data[:24] = bytes.fromhex(
        "04 00 20 00 20 00 00 00 40 00 08 00 20 02 00 00 20 00 0e 00 00 10 00 00"
    )
    struct.pack_into("<H", data, 0, version)

    def append(record: bytes) -> int:
        offset = len(data)
        data.extend(record)
        return offset

    def directory(
        slot: int, records: list[bytes], *, count_override: int | None = None
    ) -> None:
        count = len(records) if count_override is None else count_override
        capacity = 1 << (max(count, len(records), 1) - 1).bit_length()
        start = append(bytes(8 * capacity))
        struct.pack_into("<IIIH", data, slot, start, capacity, count, 0)
        for index, record in enumerate(records):
            if not record:
                continue
            offset = append(record)
            struct.pack_into(
                "<IHH", data, start + index * 8, offset, len(record), len(record)
            )

    axis_matrix = bytearray(struct.pack("<BBHH", 1, 2, len(axes), 82))
    for axis_idx, ax in enumerate(axes):
        row = bytearray(82)
        struct.pack_into("<IHH", row, 0, ax["items"], ax["alloc_bits"], ax["kind"])
        name_bytes = ax["name"].encode("latin1")
        row[12 : 12 + len(name_bytes)] = name_bytes
        axis_matrix.extend(row)

        fields = ax["fields"]
        definitions = bytearray(struct.pack("<BBHH", 1, 2, len(fields), 34))
        records: list[bytes] = [b""]
        for fname, fkind, payload in fields:
            frow = bytearray(34)
            fbytes = fname.encode("cp1252")
            frow[0] = len(fbytes)
            frow[1 : 1 + len(fbytes)] = fbytes
            struct.pack_into("<H", frow, 18, fkind)
            struct.pack_into("<I", frow, 26, len(records))
            definitions.extend(frow)
            records.append(_vector(4, struct.pack("<I", len(records) + 1)))
            records.append(payload)
        records[0] = bytes(definitions)
        records.extend(ax.get("extra", ()))
        directory(824 + 14 * axis_idx, records)

    settings = bytearray(32)
    struct.pack_into("<H", settings, 2, 3)  # mode 3: unmasked zeros are missing
    directory(544, [b"", bytes(axis_matrix), _vector(1, bytes(settings))])

    total_bits = sum(ax["alloc_bits"] for ax in axes)
    num_pages = 1 if total_bits < 11 else (1 << (total_bits - 11))
    page_vals: list[dict[int, float]] = [{} for _ in range(num_pages)]
    for phys, val in cells.items():
        if val is None:
            continue
        linear = 0
        for coord, ax in zip(phys, axes):
            assert 0 <= coord < (1 << ax["alloc_bits"])
            linear = (linear << ax["alloc_bits"]) | coord
        page_vals[linear >> 11][linear & 0x7FF] = val

    page_records: list[bytes] = []
    for pdict in page_vals:
        if not pdict:
            page_records.append(b"")
            continue
        payload = bytearray(2048 * 8)
        mask = bytearray(256)
        for bit, val in pdict.items():
            struct.pack_into("<d", payload, bit * 8, val)
            mask[bit // 8] |= 0x80 >> (bit % 8)
        page_records.append(_vector(8, bytes(payload) + bytes(mask)))

    if dir_count_override is not None:
        while len(page_records) < dir_count_override:
            page_records.append(b"")
        page_records = page_records[:dir_count_override]
    directory(558, page_records, count_override=dir_count_override)
    return bytes(data)


@pytest.mark.parametrize("source_kind", ["bytes", "path"])
def test_v4_overallocated_axis_does_not_skip_even_members_or_shift_totals(
    source_kind, tmp_path
):
    """Reproduces NAT-474: a v4 file with allocation_bits > ceil(log2(items)).

    Before this fix, v4 ignored allocation_bits and computed half the true
    stride for Education, causing even industry IDs (2, 4, 6, 8) to land in
    padding (all null) and odd industry IDs to receive shifted data.
    """
    industries = ["000", "11", "110", "111", "112", "113", "114", "115", "21"]
    educations = [
        ("TOT", "Total"),
        ("E1", "0-8 years"),
        ("E2", "Some high school"),
        ("E3", "High school graduate"),
        ("E4", "Postsecondary"),
    ]
    # Realistic 18% / 32% / 36% / 14% education shares for every industry.
    shares = (0.18, 0.32, 0.36, 0.14)
    # Multi-page v4 layout: 9 industries (alloc 16), 5 educations (alloc 16 instead of 8!),
    # 16 regions (alloc 16) -> 16 * 16 * 16 = 4096 cells = 2 pages.
    # Without allocation_bits on v4, Education pads to 8 instead of 16 -> 2x stride error!
    n_regions = 16
    cells: dict[tuple[int, int, int], float] = {}
    expected: dict[tuple[int, int, int], float] = {}
    for ind in range(len(industries)):
        for reg in range(n_regions):
            total = round(100.0 + ind * 17.0 + reg * 3.0, 2)
            parts = [round(total * s, 2) for s in shares[:-1]]
            parts.append(round(total - sum(parts), 2))
            edu_vals = [total, *parts]
            for edu, val in enumerate(edu_vals):
                cells[(ind, edu, reg)] = val
                expected[(ind + 1, edu + 1, reg + 1)] = val

    ind_rows = [(len(c), c, 0) for c in industries] + [(0, "", 0)] * (
        16 - len(industries)
    )
    edu_rows = [(len(c), c, 0) for c, _ in educations] + [(0, "", 0)] * (
        16 - len(educations)
    )
    reg_rows = [(len(f"R{r:02d}"), f"R{r:02d}", 0) for r in range(n_regions)]

    raw = _build_v4_ivt(
        [
            {
                "name": "Industry",
                "items": len(industries),
                "alloc_bits": 4,
                "kind": 0,
                "fields": [
                    ("Code", 0x0140, _code_matrix(ind_rows)),
                    ("English Desc", 0x0001, _text_members(*industries)),
                ],
            },
            {
                "name": "Education",
                "items": len(educations),
                "alloc_bits": 4,  # Over-allocated: 16 slots for 5 items (min is 3 bits = 8).
                "kind": 0,
                "fields": [
                    ("Code", 0x0140, _code_matrix(edu_rows)),
                    (
                        "English Desc",
                        0x0001,
                        _text_members(*(label for _, label in educations)),
                    ),
                ],
            },
            {
                "name": "Region",
                "items": n_regions,
                "alloc_bits": 4,
                "kind": 1,
                "fields": [
                    ("Code", 0x0140, _code_matrix(reg_rows)),
                    (
                        "English Desc",
                        0x0001,
                        _text_members(*(f"Region {r}" for r in range(n_regions))),
                    ),
                ],
            },
        ],
        cells,
    )

    if source_kind == "path":
        path = tmp_path / "overallocated_v4.ivt"
        path.write_bytes(raw)
        ivt = pyivt.open(path)
    else:
        ivt = pyivt.open(raw)

    full = ivt.to_arrow()
    assert full.num_rows == len(industries) * len(educations) * n_regions
    assert full["value"].null_count == 0

    by_coord = {
        (i, e, r): v
        for i, e, r, v in zip(
            full["industry"].to_pylist(),
            full["education"].to_pylist(),
            full["geography"].to_pylist(),
            full["value"].to_pylist(),
        )
    }
    assert by_coord == expected

    # Every industry (including even IDs 2, 4, 6, 8) must have consistent education totals.
    for ind_id in range(1, len(industries) + 1):
        for reg_id in (1, n_regions):
            total = by_coord[(ind_id, 1, reg_id)]
            parts = [by_coord[(ind_id, edu_id, reg_id)] for edu_id in range(2, 6)]
            assert sum(parts) == pytest.approx(total)

    # Full to_arrow(), to_arrow(select=...), iter_batches(), and expanded_table() must agree.
    selected = ivt.to_arrow(select={"industry": [2, 4, 8], "education": [1, 3, 5]})
    for i, e, r, v in zip(
        selected["industry"].to_pylist(),
        selected["education"].to_pylist(),
        selected["geography"].to_pylist(),
        selected["value"].to_pylist(),
    ):
        assert v == by_coord[(i, e, r)]

    streamed = pyivt.open(raw).iter_batches(batch_size=113).read_all()
    assert streamed.equals(full)

    detailed = expanded_table(ivt)
    assert detailed["value"].to_pylist() == full["value"].to_pylist()


def test_v4_sparse_tombstone_and_calculated_member_slots():
    """Sparse, deleted-tombstone, and calculated members map to their exact physical slots."""
    # Industry physical slots: 0 (Total, calculated formula), 1 (empty), 2 (live "11"),
    # 3 (deleted tombstone, signed_len=-2), 4 (live "110"), 5 (empty), 6 (live "111"), 7 (empty).
    # Live physical slots are [0, 2, 4, 6] -> logical IDs 1, 2, 3, 4.
    ind_phys = [0, 2, 4, 6]
    ind_rows = [
        (3, "000", 5),  # calculated/formula member pointing to record 5
        (0, "", 0),  # empty slot
        (2, "11", 0),
        (-2, "XX", 0),  # deleted tombstone slot (i8 == -2)
        (3, "110", 0),
        (0, "", 0),
        (3, "111", 0),
        (0, "", 0),
    ]
    ind_labels = ["Total", "", "Agriculture", "Deleted", "Crop", "", "Animal", ""]

    # Time physical slots: 0 (empty), 1 (2020-01-01), 2 (deleted negative serial), 3 (2021-01-01).
    # Live physical slots are [1, 3] -> logical IDs 1, 2.
    # Days since 1970-01-01: 2020-01-01 = 18262 -> Beyond serial = 18262 + 719469 = 737731.
    # 2021-01-01 = 18628 -> Beyond serial = 18628 + 719469 = 738097.
    time_phys = [1, 3]
    time_serials = [0, 737731, -737000, 738097]

    cells: dict[tuple[int, int], float] = {}
    expected: dict[tuple[int, int], float] = {}
    # Write sentinels into all non-live slots to catch any slot misalignment.
    for pi in range(8):
        for pt in range(4):
            cells[(pi, pt)] = -9999.0
    for li, pi in enumerate(ind_phys):
        for lt, pt in enumerate(time_phys):
            val = float((li + 1) * 100 + (lt + 1))
            cells[(pi, pt)] = val
            expected[(li + 1, lt + 1)] = val

    # Dummy formula record at directory entry 5 (10-byte header + 3 operand slots).
    formula_rec = _vector(1, struct.pack("<HIIiii", 1, 0, 3, 2, 4, 6))

    raw = _build_v4_ivt(
        [
            {
                "name": "Industry",
                "items": len(ind_phys),
                "alloc_bits": 3,
                "kind": 0,
                "fields": [
                    ("Code", 0x0140, _code_matrix(ind_rows)),
                    ("English Desc", 0x0001, _text_members(*ind_labels)),
                ],
                "extra": [formula_rec],
            },
            {
                "name": "Year",
                "items": len(time_phys),
                "alloc_bits": 2,
                "kind": 2,
                "fields": [
                    ("Time", 0x0180, _time_matrix(time_serials)),
                ],
            },
        ],
        cells,
    )

    ivt = pyivt.open(raw)
    full = ivt.to_arrow()
    assert full.num_rows == len(ind_phys) * len(time_phys)
    got = {
        (i, y): v
        for i, y, v in zip(
            full["industry"].to_pylist(),
            full["year"].to_pylist(),
            full["value"].to_pylist(),
        )
    }
    assert got == expected
    assert -9999.0 not in got.values()

    # Member table must expose only the live members in physical order.
    members = ivt.to_member_table()
    ind_ids = [
        code
        for dim, code in zip(
            members["dimension"].to_pylist(), members["code"].to_pylist()
        )
        if dim == "industry"
    ]
    assert ind_ids == [1, 2, 3, 4]
    ind_codes = [
        code
        for dim, code in zip(
            members["dimension"].to_pylist(), members["native_Code"].to_pylist()
        )
        if dim == "industry"
    ]
    assert ind_codes == ["000", "11", "110", "111"]
    year_dates = [
        d
        for dim, d in zip(members["dimension"].to_pylist(), members["Time"].to_pylist())
        if dim == "year"
    ]
    assert year_dates == [date(2020, 1, 1), date(2021, 1, 1)]

    # Full and selected exports must agree on every coordinate.
    selected = ivt.to_arrow(select={"industry": [2, 4], "year": 2})
    assert selected["industry"].to_pylist() == [2, 4]
    assert selected["value"].to_pylist() == [expected[(2, 2)], expected[(4, 2)]]


@pytest.mark.parametrize("dir_count", [1, 4])
def test_mismatched_data_directory_page_count_fails_fast(dir_count):
    """A data directory whose page count disagrees with axis allocations must error."""
    # 16 * 16 * 16 = 4096 allocated cells -> requires exactly 2 data pages.
    # dir_count=1 (too few) or dir_count=4 (too many, like a 2x stride mismatch) must fail.
    axes = [
        {
            "name": f"Axis {a}",
            "items": 16,
            "alloc_bits": 4,
            "kind": 0,
            "fields": [
                (
                    "Code",
                    0x0140,
                    _code_matrix(
                        [(len(f"M{i:02d}"), f"M{i:02d}", 0) for i in range(16)]
                    ),
                )
            ],
        }
        for a in range(3)
    ]
    raw = _build_v4_ivt(axes, {(0, 0, 0): 42.0}, dir_count_override=dir_count)
    ivt = pyivt.open(raw)
    with pytest.raises(
        pyivt.CorruptFileError, match="data directory entry count .* does not match"
    ):
        ivt.to_arrow()
    with pytest.raises(
        pa.ArrowInvalid, match="data directory entry count .* does not match"
    ):
        ivt.iter_batches().read_all()


def test_v4_rejects_undersized_allocation_bits_and_mismatched_slot_counts():
    """Fail fast on v4 when allocation_bits < items or live slots != declared items."""
    # 1) allocation_bits too small for declared items (2^2 = 4 < 5).
    undersized = _build_v4_ivt(
        [
            {
                "name": "Education",
                "items": 5,
                "alloc_bits": 2,
                "kind": 0,
                "fields": [
                    (
                        "Code",
                        0x0140,
                        _code_matrix([(2, f"E{i}", 0) for i in range(5)]),
                    )
                ],
            }
        ],
        {},
    )
    with pytest.raises(
        pyivt.UnsupportedFormatError,
        match="allocates fewer slots than its member count",
    ):
        pyivt.open(undersized)

    # 2) Live code slots count (3) differs from declared axis matrix count (4).
    slot_mismatch = _build_v4_ivt(
        [
            {
                "name": "Industry",
                "items": 4,
                "alloc_bits": 3,
                "kind": 0,
                "fields": [
                    (
                        "Code",
                        0x0140,
                        _code_matrix(
                            [
                                (2, "01", 0),
                                (0, "", 0),
                                (2, "02", 0),
                                (2, "03", 0),
                                (0, "", 0),
                                (0, "", 0),
                                (0, "", 0),
                                (0, "", 0),
                            ]
                        ),
                    )
                ],
            }
        ],
        {},
    )
    with pytest.raises(
        pyivt.UnsupportedFormatError,
        match="code member count 3 differs from the axis matrix 4",
    ):
        pyivt.open(slot_mismatch)

    # 3) Live physical slot (4) exceeds 1 << allocation_bits (4 slots: 0..3).
    slot_oob = _build_v4_ivt(
        [
            {
                "name": "Industry",
                "items": 3,
                "alloc_bits": 2,
                "kind": 0,
                "fields": [
                    (
                        "Code",
                        0x0140,
                        _code_matrix(
                            [
                                (2, "01", 0),
                                (0, "", 0),
                                (2, "02", 0),
                                (0, "", 0),
                                (2, "03", 0),
                            ]
                        ),
                    )
                ],
            }
        ],
        {},
    )
    with pytest.raises(
        pyivt.UnsupportedFormatError, match="outside its allocation of 4 slots"
    ):
        pyivt.open(slot_oob)
