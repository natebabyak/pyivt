# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- A release is published only if the Arrow exports of every built wheel and of the sdist match checked-in Statistics Canada CSVs and Beyond 20/20 exports. See [CONTRIBUTING.md](CONTRIBUTING.md#reference-gate).
- [Metadata benchmarks](docs/benchmarks/metadata-read.md) measure summary and member label reads separately for IVT and ZIP paths. Regression tests check that metadata reads decode no cell values.
- `to_arrow(status_codes=True)` and `iter_batches(status_codes=True)` add an `int16` column, `status_code`, that says why a cell is missing. It is 0 for a published value, the `MissingValue.code` of a reason that the file states, or -1 for a missing cell without a stated reason. Beyond 20/20 shows the same symbol for -1 and 1.
- `to_arrow(footnotes=True)` and `iter_batches(footnotes=True)` add a `list<uint16>` column, `footnote_numbers`, with the `Footnote.number` of each footnote on a cell.
- `MissingValue.stored` is `False` for Beyond's built-in "Default Missing Value" entry and `True` for an entry that the file stores.
- [docs/investigations/field-coverage.md](docs/investigations/field-coverage.md) lists the fields that IVT files encode, which ones pyivt exposes, and which ones are still unverified.

### Changed

- `footnote_numbers` is a reserved column name. A dimension with exactly that slug is now called `footnote_numbers_2`. No tested table has one. The default export schema is otherwise unchanged.

## [0.1.0] - 2026-11-27

### Changed

- The stability and deprecation policy in [README.md](README.md) and [docs/api.md](docs/api.md) now applies from v1.0.0 onward (previously v0.1.0).
- The README is shorter, and its examples run against a public StatCan file; a test checks their output. Reference details moved to [docs/api.md](docs/api.md).
- The sdist no longer contains `.agents/`, `skills-lock.json`, `.vscode/` and `.zed/`.

### Fixed

- Respect axis allocation bits and deleted member tombstones across all container versions so `to_arrow()`, `iter_batches()` and `to_member_table()` do not shift coordinates or drop values on overallocated axes.
- **Breaking:** `to_arrow()` and `iter_batches()` return null, not `0.0`, for cells that Beyond 20/20 shows as missing in tables whose cells start out missing (missing-value mode 3). This affects zeros on value pages without a missing-value mask, and blank pages. For example, Kahnawake's 2021 population in 98100015 was 0 and is now null, as are all 1976 values in EDDTAB39, a Census of Agriculture table. Other values are unchanged. **Migration:** if you relied on these zeros, use `pyarrow.compute.fill_null(table["value"], 0)`, which also fills every other missing cell.
- `IvtMetadata.missing_values` matches the "Missing Values" table in Beyond 20/20's File Summary. If missing values are enabled but the file stores no legend, it has Beyond's built-in entry, `-` "Default Missing Value", instead of being empty. If missing values are not enabled, it is empty even when the file stores a legend. See [docs/investigations/missing-values.md](docs/investigations/missing-values.md).
- `IvtMetadata.read_only` reports the table lock that Beyond 20/20 shows as "Read-Only". It used to report the missing-value mode, so it was wrong for locked tables with mode 0 and unlocked tables with mode 1 or 3. It is `None`, not `False`, when the table settings record is missing or malformed.

## [0.0.11] - 2026-11-15

### Changed

- **Breaking:** pyivt requires Python 3.11 or later. Python 3.10 reached end of life in October 2026. Wheels are built for the `abi3-py311` stable ABI (tagged `cp311-abi3`), and Python 3.14 and 3.15 are now listed as supported.
- Linux wheels for musl (`musllinux_1_2`, x86_64 and aarch64) are published, so pyivt installs on Alpine without building from source.
- Every release wheel is installed and smoke-tested on its own OS and architecture, on Python 3.11 and 3.15, before anything is published; a tag build fails if any wheel fails. CI runs the test suite on Linux, Windows and macOS with Python 3.11, 3.14 and 3.15. Supported platforms are listed in the README. Windows ARM64 wheels and free-threaded CPython are not supported for now.
- `to_arrow()`, `iter_batches()` and `to_member_table()` take the dimension selection as `select={slug: code_or_codes}`, for example `ivt.to_arrow(select={"geography": 2, "census_year": [1, 2]})`. Codes and their meaning are unchanged. Keyword selection could collide with options such as `batch_size`. Generated `Dimensions` typed dictionaries are passed the same way: `select=Dimensions(...)`. Combining `select` with keyword dimensions raises `TypeError`, and a `select` that is not a mapping raises `TypeError`.
- `ResourceLimitError` messages for exports name the `max_memory_bytes` limit that was exceeded, for example `exceeds the max_memory_bytes limit of 2 GiB`.
- The public API is now written down in [docs/api.md](docs/api.md): exactly the names in `pyivt.__all__` plus `pyivt.__version__`, with a quick start, a reference for every public item, and a stability and deprecation policy for v0.1.0 onward. A test keeps the documented list, `__all__` and the stubs in sync.
- The type stubs no longer show private members: `Ivt._layout`, `Ivt._member_fields()`, `Ivt._arrow_c_stream()`, `IvtMetadata._loaded()`, `IvtMetadata._io_metrics()`, and the `_source_owner` argument of the native `open()`. They still exist at runtime for pyivt's own code and tests, and remain private.
- `pyivt.__version__` is read from the installed package metadata. The version is declared once, in `Cargo.toml`; `pyproject.toml` takes it from there.
- `pyivt.open.__module__` is `"pyivt"`, like the public classes and exceptions.
- The docstrings of the private `DimensionType` and `Frequency` type aliases no longer suggest importing them from `pyivt`, which does not export them.
- Release builds use fat LTO and strip symbols (`[profile.release]` in `Cargo.toml`). The Linux x86_64 wheel is 22% smaller: 1.79 MB instead of 2.29 MB, with the extension module at 4.6 MB instead of 8.1 MB. macOS and Linux aarch64 wheels are 15–24% smaller. The Windows wheel stays the same size. Value decoding is no slower. `codegen-units = 1` was left out because it made value decoding about 15% slower. Panics still unwind, so a Rust panic raises `PanicException` instead of ending the interpreter. See [docs/benchmarks/release-profile.md](docs/benchmarks/release-profile.md).
- `open()` on a path plans its metadata reads and coalesces nearby ranges, instead of issuing one read per record. On 98100532 it issues 4 reads instead of 206, and the first `pyivt.table_id` issues 3 instead of 131. Metadata is unchanged. Reads no longer take a lock or go through a copying range cache. This mainly helps on network shares, where each read is a round trip.
- Exports from a path memory-map the file instead of reading it fully, when the file still has the length it had at `open()`. Otherwise, and when mapping fails, it is read fully as before. On 98100532, `to_arrow(geography=[1])` takes 0.025 s instead of 0.123 s and peaks at 45 MB instead of 249 MB. Streaming the whole table commits 23 MB of private memory instead of 232 MB, in the same time. Do not modify or truncate a file while an export or stream uses it: on Unix, truncating a mapped file ends the process with `SIGBUS`. Set `PYIVT_MMAP=0` to always read files fully. See [docs/benchmarks/mmap-export.md](docs/benchmarks/mmap-export.md).
- `to_arrow()` and `iter_batches()` build dimension code columns from runs and copied patterns instead of dividing per row, in parallel chunks on the same worker pool as value decoding. Output is unchanged. On 98100532, `to_arrow(geography=list(range(1, 41)))` (88.56M rows) builds its code columns in 0.31 s, against 2.91 s before, and the whole export takes about 0.42 s instead of 3.05 s. With one worker the columns take 1.91 s instead of 2.82 s. See [docs/benchmarks/code-columns.md](docs/benchmarks/code-columns.md).
- `to_arrow()` and `iter_batches()` decode values in parallel. The rows are split into chunks at page boundaries, and each worker walks its pages in contiguous runs instead of dividing per row. Output is unchanged. On 98100532, `to_arrow(geography=list(range(1, 41)))` (88.56M rows) decodes values in 0.55 s with 8 workers, against 5.59 s before. With one worker it takes 2.39 s. The whole export now takes about 2.6 s, down from 5.7 s. Set `RAYON_NUM_THREADS` to limit the number of workers, for example to `1` per process in multi-process jobs. The data directory and missing-value settings are now parsed once per export or stream, not once per batch. See [docs/benchmarks/parallel-decode.md](docs/benchmarks/parallel-decode.md).
- Value pages decompress faster. The presence bitmap is now read one 16-bit word at a time, using a popcount and skipping empty words, instead of bit by bit. On 98100532, `to_arrow()` over the first 30% of the first dimension (39.85M rows) decodes values in a median 131 ms, down from 190 ms. Text labels decode in one pass with one allocation, and layouts no longer build a per-cell member-ID grid. Output is unchanged.
- The compact export's memory estimate counts the source file once instead of three or four times, so `to_arrow()` accepts larger selections from large files.
- **Breaking:** dimension names and slugs use the full dimension title. IVT axis names are stored cut to 15 characters (`Age (in single`). pyivt now reads the full English and French titles from the table notes' `Variable List` / `Liste de variables` line, so `Dimension.name` and `Dimension.description` read `Age (in single years), average age and median age (128)`, matching the StatCan CSV headers. Slugs come from the full English title with the same rules as before (lowercase ASCII, unique, at most 40 characters, now without a trailing `_` after truncation). This changes selection keywords, Arrow column names, member-lookup keys, and generated types. Axes without a full title in the file keep their stored name and slug. For example, in 98100020 `age_in_single` becomes `age_in_single_years_average_age_and_medi`, and in 98100001 `population_and` becomes `population_and_dwelling_counts_11`.

  **Migration:** check each table's new names with `[dim.slug for dim in ivt.metadata.dimensions]`. Then update selection keywords such as `ivt.to_arrow(population_and=...)`, any code that reads Arrow columns by name (including the `_code`, `_english_desc` and other member-field columns, which share the prefix), and regenerate typed modules with `pyivt codegen data.ivt --output dimensions.py`.
- Rejected files report a verdict first. Messages start with `Corrupt IVT file:` for bad signatures or header words, truncation, and offsets outside the file, or `Unsupported IVT file:` for valid files in an unrecognised layout. The previous low-level text follows `Details:`.
- Descriptor errors name the reason and the variant found, such as the axis matrix component header, row width, axis count, or the failing axis. Directory errors name their slot, declared offset and entry count.
- Signature errors show the leading bytes and note files that start with zero bytes or look like HTML.
- **Breaking:** `pyivt.table_id` is no longer the SHA-256 of the whole file. It is now a SHA-256 over the file length, the metadata records and the value page directory, computed in Rust without holding the GIL. `to_arrow()` and `to_member_table()` still carry the same value for the same file, and path and bytes opens agree. IDs saved by earlier versions will not match. `pyivt codegen` still writes the file's own SHA-256 in its `# Source SHA-256:` header.
- `to_member_table()` on a path no longer reads the whole file. It reads members from the metadata catalog that `open()` already builds. On a 208 MB table (98100532) it reads 2% of the file and takes about 11 ms instead of about 300 ms, and adds about 2 MB of memory instead of about 200 MB.
- `to_member_table()` builds its arrays (text, integer, float, Date32 and labels) in Rust and hands them to pyarrow through the Arrow C stream interface, without one Python object per member value. Output is unchanged. On a synthetic axis of 100,000 members with 8 text fields, a cold call takes about 0.29–0.32 s instead of about 0.45 s, a repeat call about 40 ms instead of about 75 ms, and traced Python allocations peak under 0.1 MiB instead of 72 MiB.
- `open()` on in-memory contents keeps one copy instead of two. `bytes`, and a read-only memoryview over a whole `bytes` object, are shared with the reader and not copied. A `bytearray` or writable memoryview is copied once, so later changes still do not affect the reader. On a 208 MB table (98100532), `open(bytes)` takes under 1 ms instead of about 110 ms, and adds under 2 MB of memory instead of about 400 MB.

### Added

- `max_memory_bytes` is public again on `to_arrow()` and `iter_batches()`. It is the memory estimate in bytes that an export may use and defaults to 2 GiB (2,147,483,648), the previous internal limit. Raise it to materialize larger tables at once, or lower it to fail early. Values that are not positive raise `ValueError`.
- `Ivt.iter_batches(*, batch_size=1_048_576, **dims)` streams the compact `to_arrow()` table as a `pyarrow.RecordBatchReader`. Batches keep file order and the same schema and metadata, are decoded on demand without the GIL, and hold about one copy of the file plus two batches. The full 126,198,000-row 98100532 table, which `to_arrow()` refuses, streams in about 5 seconds with a peak working set of 286 MB.
- Typed exceptions: `pyivt.IvtError` (a `ValueError`) and its subclasses `CorruptFileError`, `UnsupportedFormatError`, and `ResourceLimitError` (also a `MemoryError`). Each exception has `offset`, `length`, `file_len`, `slot`, `entry`, and `dimension` attributes when they are known. `ResourceLimitError` adds `estimate` and `limit`. Error kinds come from the Rust error type, not from the message text. Messages are unchanged, and `except ValueError` still catches every parse error.
- `python -m scripts.triage_files PATH ...` records whether each IVT or ZIP opens, is corrupt, or is unsupported, with its size, SHA-256, header bytes and message.

### Deprecated

- Passing dimensions as keyword arguments, as in `ivt.to_arrow(geography=2)`, still works but emits a `DeprecationWarning` that points at the calling line. It will be removed in a later minor release. **Migration:** wrap the keywords in a dictionary, `ivt.to_arrow(select={"geography": 2})`, or replace `**selection` with `select=selection`.

### Fixed

- Dimensions after an empty dimension slot are kept in the selective metadata catalog instead of being dropped.

## [0.0.10] - 2026-11-10

### Added

- Open StatCan ZIP downloads from paths, bytes, or binary files. Use `member=` to select an IVT when an archive contains several.
- Read version-2 IVT tables using native axis allocations, live code slots, and date records, including historical Business Patterns tables.

### Fixed

- Read older bilingual dimension summaries at their declared directory entries and honor native code fields selected for display.
- Validate metadata records identically for path and bytes inputs, with directory context in errors for records extending past EOF.
- Bound dimension slots to the header's declared slot table so 12-axis tables cannot read into the next file region.

## [0.0.9] - 2026-11-05

### Changed

- `Ivt.to_member_table()` exports one Arrow lookup with a dictionary-encoded `dimension` column, followed by `code`, `label`, and native attributes.
- The geographic dimension uses `geography` in Arrow columns, member lookups, selection keywords, and generated types. Time dimension names follow the IVT file.
- Arrow dimension columns and member lookup keys use 1-based positions in file order. Their unsigned widths stay consistent across slices. The combined lookup uses the width of the largest dimension.
- Native `Code` values remain available as text in member lookups. The fact and lookup schemas identify the new encoding with `pyivt.dimension_encoding=one_based_index`.
- Generated enums use the same positions. The generated `NATIVE_CODES` mapping exposes the original text by dimension slug and enum value.

### Documentation

- The README explains how to install `pyarrow-stubs` for editor type hints and shows how to pivot a sliced table by industry and occupation with Polars.

### Migration

- Replace `ivt.members()` with `ivt.to_member_table()`. Filter the result by `dimension` to look up one axis, then cast `code` to the corresponding fact column's type before joining.
- Replace `geo` with `geography` in selection arguments and joins for geographic axes.
- Update selection arguments to use 1-based positions and regenerate codegen modules. Re-export fact tables and member lookups together before joining on the new codes.

## [0.0.8] - 2026-11-04

### Added

- `pyivt codegen INPUT.ivt --output OUTPUT.py` generates dimension enums and a `Dimensions` typed dictionary for one table.
- `Dimension.slug` exposes the dimension key used by Arrow and keyword selection.
- Development type checks resolve PyArrow return types through `pyarrow-stubs`.

### Migration

- Replace `Selection` and positional selection mappings with dimension keywords. Pass an integer to fix a dimension and drop its column, or a list to retain the column. Omitted dimensions retain every member and their columns.
- Replace `to_member_tables()` with `members()`. Use `members(language="fr")` for French values in the `label` column. Write lookup tables separately when migrating from `embed_members=True`.
- Use native integer codes in place of one-based positions. Axes without a native `Code` field still use one-based positions. Non-integer and duplicate native codes raise `ValueError`.
- Use `Dimension.slug` and `Dimension.items` in place of public `Layout` fields. `descriptor_path`, the always-empty dimension and footnote fields, and the `DimensionType` and `Frequency` exports were removed.
- Pass `ivt.to_arrow()` to Arrow consumers in place of the reader's Arrow stream protocol. Selection IDs and JSON round trips were removed with `Selection`.

## [0.0.7] - 2026-11-03

### Breaking changes

- `Ivt.to_arrow(selection)` returns a PyArrow table with native member codes in minimal-width unsigned columns, replacing the `(table, members)` tuple.
- `Ivt.to_member_tables(selection)` replaces `Ivt.members()` and the custom member objects and JSON sidecars. It returns one typed Arrow lookup per included dimension, with English and French labels and native attributes.
- Removed `Dimension.count`. Use `Dimension.items` for the declared member count.
- Removed the public `max_memory_bytes` argument. Compact exports and member preparation use an internal 2 GiB allocation estimate.

### Added

- Immutable, hashable `Selection` with validation, JSON round trips, and shared Arrow buffers for equivalent selections. Plain mappings remain accepted.
- `Ivt.to_arrow(embed_members=True)` embeds the lookup tables as base64-encoded Arrow IPC files in Arrow schema metadata. The fact columns stay compact.

### Fixed

- Time-series member labels use ISO 8601 dates.

### Migration

- Replace `table, members = ivt.to_arrow(sel)` with `table = ivt.to_arrow(sel)` and `members = ivt.to_member_tables(sel)`.
- Join each fact dimension column to its lookup's `code` column; use `label_en`, `label_fr`, and native attribute columns for labels and metadata.
- Save lookups as separate Arrow or Parquet tables, or use `embed_members=True` to keep them with the fact table.
- Replace the removed JSON-based `generate_member_types()` helper and member classes with the Arrow lookup tables.

## [0.0.6] - 2026-11-02

### Breaking changes

- `Ivt.to_arrow(select=None)` returns `(table, members)`. The compact table contains one label dictionary per included dimension and nullable `value`; per-row member fields, statuses and annotations are removed from this table
- Dictionary indices use the smallest unsigned type that fits the selected member count. Indices map to native numeric ordinals through the separate member maps; stored text codes retain leading zeros in member metadata
- Removed `Ivt.to_batches()`. The Arrow C stream provides detailed batches with the default batch size and memory budget.

### Added

- Selection by dimension slug and native integer ordinal, applied before row allocation and decoding. Omitted dimensions retain rows while omitting their column; empty code lists produce zero rows
- Immutable `Members`, `DimensionMembers` and `Member` objects, with standalone `Ivt.members(select)`, versioned JSON round trips, source/selection identities and `validate_table()` mismatch checks
- `Members.to_pandas(table)` remaps duplicate or missing labels into valid pandas categoricals without expanding Python strings per row
- Direct page-to-Arrow value buffers, concurrent value and dictionary-column construction, shared cached buffers and a bounded-memory profiling tool

### Fixed

- Read legacy member attributes in the 2011 National Household Survey profile. Unsigned integer attributes and ordinal fields stored with the note-reference type now export as integers.

### Migration

- Replace `table = ivt.to_arrow()` with `table, members = ivt.to_arrow()`
- Save `members.to_json(path)` alongside the Arrow table; `Member.code` is the native numeric ordinal and native text code fields remain in `Member.metadata`
- Read the Arrow C stream with `pyarrow.RecordBatchReader.from_stream(ivt)` for per-cell statuses, footnotes and expanded member fields. With PyArrow 14, use `pyarrow.RecordBatchReader._import_from_c_capsule(ivt.__arrow_c_stream__())`.
- See `docs/benchmarks/compact-arrow.md` for measured performance and the private-file profiling command

### Other changes

- The detailed Arrow C stream uses bounded row ranges with shared, deduplicated string dictionaries and compact annotation buffers
- Descriptor parsing requires the native axis matrix and exposes `metadata.descriptor_path`; unverified prose scanners and demo-specific scoring are removed
- Unsupported container versions 2 and 3 raise explicit errors for both path and byte sources; version 4 remains supported
- Native axis kinds and language references determine time-series types and translations; arbitrary header text no longer supplies product IDs
- Geography selection uses native geographic kinds or UID member fields; `layout.geo_dim` is `None` when no geography is declared, and `geographies.geo_uid` uses the native DGUID column

## [0.0.5] - 2026-10-29

### Added

- Read-only `Dimension.items` exposes the declared member count; `count` remains an alias
- Offline Arrow regressions compare all 1,155 cells of a committed paged IVT against an official CSV and verify a hand-authored fixture's complete typed output

### Changed

- Time-series `frequency` uses `Frequency`, a literal enum of `"monthly"`, `"quarterly"`, `"semi_annual"`, and `"annual"`; non-time-series and unknown rates return `None`
- Documented and validated the complete Arrow member-field projection: typed native attributes, bilingual labels, dates, missing statuses, and raw annotations

### Fixed

- Blank table and dimension notes consistently return `None`
- Keyword decoding respects stored string boundaries without interpreting framing bytes as control characters or leading spaces
- Arrow export resolves paged data directories using their declared capacity and count, including noncontiguous pages, with checked offsets and ordinal bounds
- Data records use their declared content and allocation lengths; malformed directory entries raise errors with diagnostic context

### Migration

- Replace stored-rate strings in `meta.frequency` checks with `"monthly"`, `"quarterly"`, `"semi_annual"`, or `"annual"`; handle `None` for absent or unknown frequencies
- Treat blank table and dimension notes as `None` instead of `""`

## [0.0.4] - 2026-10-27

### Changed

- Footnotes now contain both translations in `description: LocalizedText`, with one object per legend entry
- Missing-value `label` is renamed to `description`
- Dimension `type` now uses `DimensionType`, a literal enum of `"geographic"`, `"normal"`, and `"time_series"`; `type_label` is removed
- Editor and runtime documentation now includes Markdown examples; stubs describe metadata fields as read-only properties

### Fixed

- Test fixture downloads retry transient HTTP and network failures with exponential backoff
- Keyword parsing preserves all NUL-separated or fixed-width keyword strings, including compressed records and localized language references
- Blank author and category translations return `None`

### Migration

- Replace `footnote.text` and language-specific rows with `footnote.description.en` / `.fr` (or language-key access); `footnote.language` is removed
- Replace `missing.label` with `missing.description`
- Replace numeric dimension types and `dim.type_label` checks with `dim.type == "geographic"`, `"normal"`, or `"time_series"`
- Treat blank author/category translations as `None` instead of `""`

## [0.0.3] - 2026-10-25

### Changed

- Flattened time series onto `IvtMetadata`: `frequency`, `start_date`, `end_date` replace nested `time_series` / `TimeSeries`
- Dimension `name`, `description`, and `notes` now use `LocalizedText`; `members` and `geographies.geo_label` use the new `LocalizedLabels` type, with `.en` / `.fr` and language-key access
- `Ivt.to_arrow()` is parameterless and exports the complete typed member grid, including missing cells, statuses, and raw annotations
- Tests discover local IVT inputs; benchmarks run isolated workers with an optional embedded R backend for `canivt` comparisons

### Added

- Scripts for downloading test inputs and generating metadata and Parquet references
- Local dev/test deps managed with uv (`dependency-groups`, `uv.lock`; `uv sync` installs the default `dev` group)
- Optional benchmark dependencies (`uv sync --group benchmark`)

### Fixed

- Reading paged IVT metadata directories and legacy missing-value entries
- Package, Rust crate, and runtime version identifiers now agree

### Migration

- Replace `meta.time_series.frequency` / `.start` / `.end` with `meta.frequency` / `meta.start_date` / `meta.end_date`
- Replace dimension `_en` / `_fr` fields with `dim.name.en`, `dim.description.fr`, `dim.members.en`, and `dim.notes.fr` (or language-key access)
- Replace `geographies.geo_label_en` / `geo_label_fr` with `geographies.geo_label.en` / `.fr`
- Drop use of `dim.is_geography` (use `dim.type_label == "Geographic"` or `layout.geo_dim` instead)
- `from pyivt import TimeSeries` is removed
- Remove `complete`, `max_cells`, `labels`, and `language` arguments from `to_arrow()` calls

## [0.0.2] - 2026-10-20

### Changed

- Path-based `pyivt.open` uses selective range I/O for files larger than 2 MiB so summary metadata no longer requires reading the entire IVT up front
- `dimensions` and `geographies` load independently (accessing dimensions no longer forces geography member arrays)
- Lazy metadata accessors may raise on I/O failure (`OSError` / `ValueError`) instead of assuming bytes are already in memory

### Added

- Internal positional reader, range coalescing, and I/O metrics (`IvtMetadata._io_metrics()` for benchmarks)
- `docs/ivt-ranges.md` describing IVT pointers and which operations touch the file
- `tests/bench_metadata_io.py` harness (`PYIVT_BENCH_IVT` for an optional large network sample)

### Migration

- Prefer `pyivt.open(path)` over reading the file into Python bytes when only metadata is needed
- If you relied on `dimensions` also populating `geographies`, access `geographies` explicitly
- `to_arrow()` on path-backed objects may trigger a full file read the first time it runs

## [0.0.1] - 2026-10-18

First public release: Rust/PyO3 reader for Statistics Canada Beyond 20/20 `.ivt` files.

### Added

- `pyivt.open(source)` — open from path, bytes-like buffer, or binary file object
- Typed metadata (`IvtMetadata`, `LocalizedText`, `TimeSeries`, `Dimension`, `Geographies`, `Footnote`, `MissingValue`) with lazy-loaded heavy fields
- `Ivt.to_arrow(complete=, max_cells=, labels=, language=)` — published grid as an Apache Arrow table (via pyarrow)
- PEP 561 type stubs (`py.typed`, `_native.pyi`)
- StatCan golden metadata integration tests; Beyond demo fixtures when available locally

### Known limitations

- `Dimension.ordinal` is always `None`; footnote `scope` / `dimension` / `member_id` are unused
- Metadata golden snapshots do not assert geographies or cell values (Arrow tests check row counts)
- Some StatCan fixtures lock truncated dimension names or noisy footnote bytes from current parsing
- Demo IVT tests skip in CI unless Beyond sample files are linked locally
- No CLI or catalogue download; write Parquet yourself via `pyarrow` / Polars / pandas

[Unreleased]: https://github.com/natebabyak/pyivt/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/natebabyak/pyivt/compare/v0.0.11...v0.1.0
[0.0.11]: https://github.com/natebabyak/pyivt/compare/v0.0.10...v0.0.11
[0.0.10]: https://github.com/natebabyak/pyivt/compare/v0.0.9...v0.0.10
[0.0.9]: https://github.com/natebabyak/pyivt/compare/v0.0.8...v0.0.9
[0.0.8]: https://github.com/natebabyak/pyivt/compare/v0.0.7...v0.0.8
[0.0.7]: https://github.com/natebabyak/pyivt/compare/v0.0.6...v0.0.7
[0.0.6]: https://github.com/natebabyak/pyivt/compare/v0.0.5...v0.0.6
[0.0.5]: https://github.com/natebabyak/pyivt/compare/v0.0.4...v0.0.5
[0.0.4]: https://github.com/natebabyak/pyivt/compare/v0.0.3...v0.0.4
[0.0.3]: https://github.com/natebabyak/pyivt/compare/v0.0.2...v0.0.3
[0.0.2]: https://github.com/natebabyak/pyivt/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/natebabyak/pyivt/releases/tag/v0.0.1
