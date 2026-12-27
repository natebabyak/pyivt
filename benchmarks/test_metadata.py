"""Measure opening a table, reading its summary, and parsing its lazy fields."""

from benchmarks.adapters import LAZY_FIELDS


def assert_metadata_only(record):
    for sample in record["samples"]:
        if record["operation"] in ("metadata", "lazy"):
            assert sample["dimensions"] > 0
        if record["backend"] == "pyivt":
            assert sample["value_pages_decoded"] == 0
            expected = {
                "summary": [],
                "summary-repeat": [],
                "lazy": ["dimensions"],
                "metadata": list(LAZY_FIELDS),
            }
            assert sample["loaded_fields"] == expected[record["operation"]]


def test_summary(run_benchmark):
    """open() plus every summary field, the first in its process."""
    assert_metadata_only(run_benchmark("summary"))


def test_summary_repeat(run_benchmark):
    """The same work after one untimed open, without one-time setup costs."""
    assert_metadata_only(run_benchmark("summary-repeat"))


def test_lazy(run_benchmark):
    """Dimensions and both member label lists of a table that is already open."""
    record = run_benchmark("lazy")
    assert_metadata_only(record)
    for sample in record["samples"]:
        assert sample["bytes_read"] == sample["read_ops"] == 0


def test_metadata(run_benchmark):
    """Summary and lazy fields together, which is what canivt also measures."""
    assert_metadata_only(run_benchmark("metadata"))
