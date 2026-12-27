"""Regression checks for discovery and native-process measurement."""

import json
import subprocess
import sys
import textwrap
from pathlib import Path

import pytest

from benchmarks.file_cache import prepare_file_cache
from benchmarks.harness import (
    OPERATIONS,
    PYIVT_OPERATIONS,
    ROOT,
    BackendUnavailable,
    discover_files,
    measure,
    worker_command,
)


@pytest.mark.parametrize(
    "backend,operation",
    [
        *(("pyivt", operation) for operation in OPERATIONS),
        ("canivt", "metadata"),
        ("canivt", "arrow"),
    ],
)
def test_benchmark_uses_python_worker(backend, operation, tmp_path):
    source = tmp_path / "a table with spaces.ivt"
    library = tmp_path / "R library"
    command = worker_command(backend, operation, source, r_library=library)
    assert command[:6] == [
        sys.executable,
        "-m",
        "benchmarks.worker",
        backend,
        operation,
        str(source),
    ]
    assert command[6:] == ([str(library.resolve())] if backend == "canivt" else [])


@pytest.mark.parametrize("backend,operation", [("unknown", "arrow"), ("pyivt", "bad")])
def test_benchmark_rejects_unknown_workload(backend, operation):
    with pytest.raises(ValueError, match="Unknown benchmark"):
        worker_command(backend, operation, Path("input.ivt"))


@pytest.mark.parametrize(
    "operation,name",
    [*((op, "a.ivt") for op in PYIVT_OPERATIONS), ("metadata", "a.zip")],
)
def test_canivt_skips_workloads_it_cannot_run(operation, name):
    with pytest.raises(BackendUnavailable, match="canivt"):
        worker_command("canivt", operation, Path(name))


def test_file_cache_states_leave_contents_unchanged(tmp_path):
    source = tmp_path / "table.ivt"
    source.write_bytes(b"x" * 100_000)
    prepare_file_cache(source, "warm")
    try:
        prepare_file_cache(source, "cold")
    except BackendUnavailable:
        assert sys.platform not in ("win32", "linux")
    assert source.read_bytes() == b"x" * 100_000
    with pytest.raises(ValueError, match="Unknown cache state"):
        prepare_file_cache(source, "tepid")


def test_metadata_worker_separates_summary_from_member_labels():
    pytest.importorskip("psutil")
    source = ROOT / "tests" / "fixtures" / "zip" / "98100001.zip"
    for operation in (*PYIVT_OPERATIONS, "metadata"):
        sample = measure(worker_command("pyivt", operation, source))
        assert sample["product_id"] == "98100001"
        assert sample["value_pages_decoded"] == 0
        if operation in ("summary", "summary-repeat"):
            assert sample["loaded_fields"] == []
            assert "member_labels" not in sample
        else:
            assert sample["dimensions"] == 2
            assert sample["member_labels"] == 50
        if operation == "lazy":
            assert sample["loaded_fields"] == ["dimensions"]
            assert sample["bytes_read"] == sample["read_ops"] == 0
        else:
            assert sample["bytes_read"] > 0
            assert sample["read_ops"] > 0


def test_canivt_worker_missing_rpy2_is_unavailable():
    with pytest.raises(BackendUnavailable, match="rpy2"):
        run_worker(
            """
            import runpy, sys
            sys.modules['rpy2'] = None
            sys.argv = ['worker', 'canivt', 'metadata', 'input.ivt']
            runpy.run_module('benchmarks.worker', run_name='__main__')
            """
        )


@pytest.mark.parametrize("operation", ["metadata", "arrow"])
def test_canivt_worker_embeds_r(operation):
    sources = [p for p in discover_files(ROOT / "data") if p.suffix.lower() == ".ivt"]
    if not sources:
        pytest.skip("No IVT fixtures available")
    pytest.importorskip("psutil")
    try:
        result = measure(
            worker_command(
                "canivt", operation, min(sources, key=lambda p: p.stat().st_size)
            )
        )
    except BackendUnavailable as error:
        pytest.skip(str(error))
    assert result["backend_version"]
    assert result["runtime"]
    assert result["dimensions" if operation == "metadata" else "rows"] > 0
    if operation == "arrow":
        assert result["columns"] > 0
        assert result["arrow_version"]


def test_benchmark_discovery(tmp_path):
    (tmp_path / "nested").mkdir()
    for name in ("b.ivt", "a.IVT", "nested/a.ivt", "c.zip", "ignore.parquet"):
        (tmp_path / name).touch()
    (tmp_path / "directory.ivt").mkdir()
    assert [p.relative_to(tmp_path).as_posix() for p in discover_files(tmp_path)] == [
        "a.IVT",
        "b.ivt",
        "c.zip",
        "nested/a.ivt",
    ]
    assert discover_files(tmp_path / "absent") == []


def run_worker(code, **kwargs):
    pytest.importorskip("psutil")
    return measure([sys.executable, "-u", "-c", textwrap.dedent(code)], **kwargs)


def test_benchmark_measures_worker_memory_and_excludes_startup():
    result = run_worker(
        """
        import json, os, sys, time
        time.sleep(0.2)
        print('startup noise', flush=True)
        print(json.dumps({'ready': True, 'pid': os.getpid()}), flush=True)
        sys.stdin.readline()
        start = time.perf_counter()
        cpu = time.process_time()
        data = bytearray(b'x' * (16 * 1024 * 1024))
        time.sleep(0.03)
        print(json.dumps({'wall_seconds': time.perf_counter() - start,
                          'cpu_seconds': time.process_time() - cpu}), flush=True)
        sys.stdin.readline()
        """
    )
    assert 0 < result["wall_seconds"] < 0.2
    assert result["cpu_seconds"] >= 0
    assert result["sampled_rss_growth_bytes"] >= 8 * 1024 * 1024
    assert result["sampled_peak_rss_bytes"] >= result["baseline_rss_bytes"]
    assert result["rss_samples"] >= 2


def test_benchmark_missing_dependency_is_distinct_from_failure():
    with pytest.raises(BackendUnavailable, match="canivt"):
        run_worker('print(\'{"unavailable":"canivt"}\', flush=True)')
    with pytest.raises(RuntimeError, match="broken decoder"):
        run_worker("raise RuntimeError('broken decoder')")
    with pytest.raises(RuntimeError, match="decode failed after startup"):
        run_worker(
            """
            import json, os, sys
            print(json.dumps({'ready': True, 'pid': os.getpid()}), flush=True)
            sys.stdin.readline()
            raise RuntimeError('decode failed after startup')
            """
        )


def test_benchmark_timeout_kills_worker():
    with pytest.raises(TimeoutError, match="exceeded"):
        run_worker(
            """
            import json, os, sys, time
            print(json.dumps({'ready': True, 'pid': os.getpid()}), flush=True)
            sys.stdin.readline()
            time.sleep(60)
            """,
            timeout=0.5,
        )


def test_benchmark_report_records_each_discovered_failure(tmp_path):
    pytest.importorskip("psutil")
    source = tmp_path / "inputs" / "nested" / "invalid.IVT"
    source.parent.mkdir(parents=True)
    source.write_bytes(b"invalid IVT")
    report = tmp_path / "report.json"
    process = subprocess.run(
        [
            sys.executable,
            "-m",
            "pytest",
            "benchmarks",
            "--ivt-data-dir",
            str(source.parent.parent),
            "--ivt-backends",
            "pyivt",
            "--ivt-rounds",
            "1",
            "--ivt-report",
            str(report),
            "-q",
            "-p",
            "no:cacheprovider",
        ],
        cwd=ROOT,
        check=False,
        capture_output=True,
        text=True,
        timeout=30,
    )
    assert process.returncode == 1, process.stdout + process.stderr
    results = json.loads(report.read_text(encoding="utf-8"))["results"]
    assert len(results) == len(OPERATIONS)
    assert {result["operation"] for result in results} == set(OPERATIONS)
    assert all(result["status"] == "failed" for result in results)
    assert all(result["file"] == "nested/invalid.IVT" for result in results)
    assert all("CorruptFileError" in result["reason"] for result in results)
