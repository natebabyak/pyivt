"""Reading metadata must not decode cell values (NAT-544).

These checks count work instead of timing it, so they give the same result on
every machine. ``docs/benchmarks/metadata-read.md`` has the measured times.
"""

from __future__ import annotations

import inspect
import json
import os
import struct
import subprocess
import sys
from pathlib import Path

import pyivt
import pytest
from conftest import DATA_DIR
from metadata_helpers import snapshot
from pyivt import _native

from benchmarks.adapters import (
    LAZY_FIELDS,
    SUMMARY_FIELDS,
    open_summary,
    read_fields,
    read_lazy_fields,
)

_ROOT = Path(__file__).resolve().parents[1]
_FIXTURES = _ROOT / "tests" / "fixtures"
_HELDOUT = Path(os.environ.get("PYIVT_HELDOUT_DIR", _ROOT / ".cache" / "heldout"))
_SMALL = _FIXTURES / "heldout" / "98100036.ivt"

# Bytes read and read operations of open(path). They do not depend on the
# machine. If a change lowers them, lower them here too. Raise them only for
# metadata that open() has to read.
_OPEN_READS = {
    "98100036": (_SMALL, 14_213, 3),
    "98100042": (_FIXTURES / "heldout" / "98100042.ivt", 70_456, 3),
    "98100018-paged": (_FIXTURES / "98100018-paged.ivt", 49_942, 3),
    # A ZIP is extracted first. The counts are for the extracted 27,680 bytes.
    "98100001-zip": (_FIXTURES / "zip" / "98100001.zip", 35_534, 3),
    # 16 MB, of which 13.8 MB describe 63,404 geographies.
    "98100015": (
        DATA_DIR
        / "cf698c42fbb1ae18e0527fe167a5e269fe4ad8064ffaf564f67d2aed6669460c.ivt",
        13_793_399,
        7,
    ),
    # 208 MB, nearly all of it value pages.
    "98100532": (
        _HELDOUT
        / "c87d2a164e699496141bdacce00234a7e44b53245e4fe8ce55c057ea367a2236.ivt",
        179_575,
        4,
    ),
}


def test_field_lists_cover_all_metadata():
    public = {
        name
        for name, _ in inspect.getmembers(pyivt.IvtMetadata, inspect.isdatadescriptor)
        if not name.startswith("_")
    }
    assert set(SUMMARY_FIELDS) | set(LAZY_FIELDS) == public
    assert not set(SUMMARY_FIELDS) & set(LAZY_FIELDS)


@pytest.mark.parametrize("table", _OPEN_READS)
def test_metadata_reads_are_bounded_and_decode_no_values(table):
    path, max_bytes, max_ops = _OPEN_READS[table]
    if not path.is_file() and not path.is_relative_to(_FIXTURES):
        pytest.skip(f"{path.name} is not downloaded")
    decoded = _native._value_pages_decoded()

    ivt = pyivt.open(path)
    metadata = ivt.metadata
    bytes_read, read_ops, _, _ = opened = metadata._io_metrics()
    assert bytes_read <= max_bytes
    assert read_ops <= max_ops

    read_fields(metadata, SUMMARY_FIELDS)
    # The summary neither reads more of the file nor parses the lazy fields.
    assert metadata._io_metrics() == opened
    assert not any(metadata._loaded(name) for name in LAZY_FIELDS)
    assert _native._value_pages_decoded() == decoded

    read_lazy_fields(metadata)
    # open() already read the records that the lazy fields parse. Computing
    # pyivt.table_id would add reads here, and an export would load the file.
    assert metadata._io_metrics() == opened
    assert all(metadata._loaded(name) for name in LAZY_FIELDS)
    assert ivt._full_loads() == 0
    assert _native._value_pages_decoded() == decoded


@pytest.mark.parametrize("wrap", [bytes, bytearray, memoryview])
def test_in_memory_metadata_decodes_no_values(wrap):
    decoded = _native._value_pages_decoded()
    read_lazy_fields(pyivt.open(wrap(_SMALL.read_bytes())).metadata)
    assert _native._value_pages_decoded() == decoded


def test_exports_are_counted():
    """The counter sees every route to cell values, so zero means none."""
    ivt = pyivt.open(_SMALL)
    for export in (
        ivt.to_arrow,
        lambda: ivt.iter_batches().read_all(),
        ivt._legacy_to_arrow,
    ):
        decoded = _native._value_pages_decoded()
        export()
        assert _native._value_pages_decoded() > decoded


def _overwrite_value_pages(data: bytes) -> bytes:
    """Replace every value page of a table that has a flat page directory."""
    out = bytearray(data)
    # Slot 1 of the slot table, whose offset is at byte 12, is the directory.
    slot = struct.unpack_from("<I", data, 12)[0] + 14
    directory, _, count, flags = struct.unpack_from("<IIIH", data, slot)
    assert flags & 1 == 0
    pages = 0
    for index in range(count):
        offset, length = struct.unpack_from("<IH", data, directory + 8 * index)
        if offset:
            out[offset : offset + length] = b"\xff" * length
            pages += 1
    assert pages > 0
    return bytes(out)


@pytest.mark.parametrize("name", ["98100036", "98100042"])
def test_metadata_does_not_depend_on_value_pages(name, tmp_path):
    """Independent of the counter: unreadable values leave metadata intact."""
    original = _FIXTURES / "heldout" / f"{name}.ivt"
    damaged = tmp_path / "damaged.ivt"
    damaged.write_bytes(_overwrite_value_pages(original.read_bytes()))
    ivt = pyivt.open(damaged)
    assert snapshot(ivt.metadata) == snapshot(pyivt.open(original).metadata)
    with pytest.raises(pyivt.IvtError):
        ivt.to_arrow()


def test_metadata_does_not_read_the_whole_file(tmp_path):
    """Ask the OS, because a read such as a file hash can bypass the counters."""
    psutil = pytest.importorskip("psutil")
    process = psutil.Process()
    if not hasattr(process, "io_counters"):
        pytest.skip("the OS does not count bytes read per process")

    def bytes_read():
        counters = process.io_counters()
        # On Linux, read_bytes leaves out reads served by the page cache.
        return getattr(counters, "read_chars", counters.read_bytes)

    size = 64 * 1024 * 1024
    path = tmp_path / "padded.ivt"
    path.write_bytes(_SMALL.read_bytes())
    with path.open("r+b") as stream:
        stream.truncate(size)

    before = bytes_read()
    read_lazy_fields(open_summary(path))
    assert bytes_read() - before < size // 16

    before = bytes_read()
    path.read_bytes()
    assert bytes_read() - before >= size


def test_metadata_does_not_import_pyarrow():
    code = """
import sys
sys.modules["pyarrow"] = None  # importing it raises ImportError
import json, pyivt
from benchmarks.adapters import extract_metadata_with_pyivt
print(json.dumps([extract_metadata_with_pyivt(p)[1]["dimensions"] for p in sys.argv[1:]]))
"""
    result = subprocess.run(
        [sys.executable, "-c", code, str(_SMALL), str(_OPEN_READS["98100001-zip"][0])],
        cwd=_ROOT,
        env={**os.environ, "PYTHONPATH": str(_ROOT / "python")},
        check=True,
        capture_output=True,
        text=True,
    )
    assert json.loads(result.stdout) == [3, 2]
