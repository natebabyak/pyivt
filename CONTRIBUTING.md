# Contributing to pyivt

pyivt is a Rust extension built with [maturin](https://www.maturin.rs/) and
[PyO3](https://pyo3.rs/). You need a stable Rust toolchain and
[uv](https://docs.astral.sh/uv/).

## Set up

```sh
uv sync --group dev                   # create .venv and build pyivt into it
uv run maturin develop --release      # rebuild after changing Rust code
```

Some tests read StatCan tables that are not committed. Download them into
`data/` with:

```sh
uv run python scripts/download_test_inputs.py --manifest tests/corpus/training.json
uv run python scripts/download_test_inputs.py --manifest tests/corpus/legacy.json
```

Tests that need a missing table are skipped. Set `PYIVT_REQUIRE_DATA=1` to
make them fail instead, as CI does.

Two scripts manage these inputs and are run by hand:

- `scripts/copy_test_inputs.py` copies the demo tables of an installed Beyond
  20/20 Professional Browser, or of the directories you name, into `data/`.
- `scripts/cleanup.py` empties `data/` and `tests/expected/`. Some files in
  `tests/expected/` are tracked; restore them with `git restore tests/expected`.

## Run the tests

Python tests:

```sh
uv run pytest
```

Rust tests:

```sh
uv run python scripts/cargo_test.py
```

PyO3 enables `extension-module` only through maturin, so a plain `cargo test`
links the test binaries against libpython. It fails with
`unable to find library -lpython3.x` when the Python that cargo finds has no
shared libpython (for example a Debian system Python without
`libpython3-dev`), or at run time when that library is not on the loader path.
`scripts/cargo_test.py` sets `PYO3_PYTHON` to the venv interpreter and adds its
library directory to `PATH`, `LD_LIBRARY_PATH` or `DYLD_LIBRARY_PATH`. If the
venv's Python has no shared libpython, use a uv-managed one:

```sh
uv python install 3.12
uv run python scripts/cargo_test.py --python 3.12
```

Arguments after `--` go to `cargo test`, for example
`uv run python scripts/cargo_test.py -- --release decode::`.

To run `cargo test` by hand, set the same variables yourself (Linux shown):

```sh
export PYO3_PYTHON="$(uv python find --managed-python 3.12)"
export LD_LIBRARY_PATH="$("$PYO3_PYTHON" -c 'import sysconfig; print(sysconfig.get_config_var("LIBDIR"))')"
cargo test
```

`tests/test_metadata_only_path.py` fails if opening a table or reading its
metadata decodes cell values or reads more of the file than recorded there.

## Run the benchmarks

Benchmarks run outside CI. Build with `--release` first, then give them a
directory of `.ivt` and `.zip` files.

```sh
uv run --no-sync pytest benchmarks/test_metadata.py --ivt-backends pyivt \
  --ivt-data-dir data --ivt-rounds 10 --ivt-cache warm --ivt-report report.json
```

On Windows and Linux, `--ivt-cache cold` requests eviction of each input
from the operating system's cache before every round. See the
[metadata baselines](docs/benchmarks/metadata-read.md) for the timing
boundaries and cache conditions. `benchmarks/test_arrow.py` measures exports.
The optional `canivt` backend needs R.

### Reference gate

`tests/test_reference_exports.py` compares Arrow exports with checked-in official
StatCan CSVs and Beyond 20/20 exports: dimension positions, values and nulls. It
also checks that selections and concatenated batches match the full table. It
needs no download and takes a few seconds:

```sh
uv run pytest tests/test_reference_exports.py
```

CI runs it with the other tests. `release.yml` runs it against every built wheel
and the sdist, and publishes nothing if it fails. To add a table, check in the
IVT and its reference, and pin both hashes in `REFERENCES`. Never take an
expected value from pyivt. Keep the tables small; larger ones belong in the
[held-out corpus](tests/corpus/README.md).

## Lint

CI runs all of these and fails on any warning:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
uv run ruff check .
uv run ruff format --check .
uv run ty check python tests/typing
```

## Files outside the package

These tracked files are not part of the package, and are kept on purpose:

- `.agents/` and `skills-lock.json` are third-party agent skills used to work on
  this repo, and the lock file that pins them.
- `.vscode/` and `.zed/` turn on format on save. `pyproject.toml` excludes them
  and the skills from the sdist.
- `docs/investigations/` and `docs/benchmarks/` hold the evidence behind parser
  rules and performance claims, including raw results.
