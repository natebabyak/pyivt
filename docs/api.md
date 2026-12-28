# pyivt API reference

This page lists the whole public API of pyivt and the rules for changing it.
Anything not listed here is private.

## Quick start

The examples on this page use the 2021 Census table
[98100001](https://www150.statcan.gc.ca/n1/en/tbl/b2020/98100001.zip).

```python
import pyivt
import pyarrow.parquet as pq

ivt = pyivt.open("98100001.zip")  # a path, bytes, a binary file, or a StatCan ZIP
meta = ivt.metadata
print(meta.title.en, [(dim.slug, dim.items) for dim in meta.dimensions])

table = ivt.to_arrow()  # one row per cell: 1-based member codes and `value`
members = ivt.to_member_table()  # labels and native attributes for each code
pq.write_table(table, "98100001.parquet")
pq.write_table(members, "98100001.members.parquet")

# Select by dimension slug: an int fixes a dimension, a list keeps a subset.
subset = ivt.to_arrow(select={"geography": 1, meta.dimensions[1].slug: [1, 2]})

# Stream tables too large to build at once.
with ivt.iter_batches(batch_size=500_000) as reader:
    for batch in reader:
        ...
```

## Public names

These are exactly the names in `pyivt.__all__`, plus `pyivt.__version__`.
A test keeps this list and `__all__` in sync.

<!-- public-api:start -->
| Name | Kind | Summary |
| --- | --- | --- |
| `open` | function | Open an IVT file or a ZIP that contains one. |
| `Ivt` | class | An opened table: metadata and Arrow exports. |
| `IvtMetadata` | class | Read-only table metadata from `Ivt.metadata`. |
| `Dimension` | class | One table axis from `IvtMetadata.dimensions`. |
| `Geographies` | class | Parsed geography member fields from `IvtMetadata.geographies`. |
| `Footnote` | class | One annotation legend entry from `IvtMetadata.footnotes`. |
| `MissingValue` | class | One missing-value entry from `IvtMetadata.missing_values`. |
| `LocalizedText` | class | English and French versions of one text field. |
| `LocalizedLabels` | class | English and French label lists in member order. |
| `IvtError` | exception | Base class for files that cannot be read. A `ValueError`. |
| `CorruptFileError` | exception | The file is damaged. |
| `UnsupportedFormatError` | exception | A valid IVT file in a layout pyivt cannot read. |
| `ResourceLimitError` | exception | A memory estimate exceeds a safety limit. Also a `MemoryError`. |
<!-- public-api:end -->

The `pyivt` command (`pyivt codegen`) is also public. See [Command line](#command-line).

Modules and attributes whose names start with an underscore, such as
`pyivt._native`, `Ivt._layout` and `IvtMetadata._io_metrics()`, are private.
They exist for pyivt's own code, tests and benchmarks, are left out of the
type stubs, and can change or disappear in any release.

## Opening a table

### `pyivt.open(source, *, member=None) -> Ivt`

`source` is one of:

- a path (`str` or `os.PathLike[str]`),
- the complete file contents (`bytes`, `bytearray`, `memoryview`, or an object with `__bytes__`),
- a binary file object, read once from its current position and left open.

The contents may be an IVT file or a ZIP archive. A ZIP with exactly one
`.ivt` member opens it automatically. For an archive with several, pass the
exact, case-sensitive member name as `member`, for example
`pyivt.open("tables.zip", member="folder/table.ivt")`. Passing `member` for a
source that is not a ZIP raises `ValueError`. ZIP tables are streamed to a
private temporary file, which is removed when the reader and its metadata are
released.

Container versions 2 and 4 are supported. Version 2 includes historical survey,
agriculture and Business Patterns tables; the
[verification report](investigations/older-ivt-support.md) lists the tested
files. Version 3 raises `UnsupportedFormatError`, because no real sample was
found to test against.

`open()` parses the summary metadata. Cell values are decoded only by the
export methods. Immutable `bytes` are shared with the reader; mutable
contents are copied once. A reader opened from a path reads the file again
for each export, so keep it in place and unchanged while you use the reader.
Exports from a path memory-map the file, so a selection reads only the pages it
needs. On Unix, truncating a mapped file ends the process. Set `PYIVT_MMAP=0` to
read the whole file into memory instead.

Raises `TypeError` for an unsupported source type, `OSError` when the path
cannot be read, `ValueError` for a bad ZIP or `member`, and an
[`IvtError` subclass](#errors) when the file cannot be read.

## `Ivt`

Returned by `open()`; it cannot be constructed directly and needs no
`close()`. All methods are safe to call from several threads.

| Member | Returns | Notes |
| --- | --- | --- |
| `metadata` | `IvtMetadata` | The same object on every access. |
| `to_arrow(*, select=None, status_codes=False, footnotes=False, max_memory_bytes=2**31)` | `pyarrow.Table` | The whole selection at once. |
| `iter_batches(*, select=None, status_codes=False, footnotes=False, batch_size=1_048_576, max_memory_bytes=2**31)` | `pyarrow.RecordBatchReader` | The same table, streamed. |
| `to_member_table(*, select=None, language="en")` | `pyarrow.Table` | Member lookup. No cells are decoded. |

### Selecting dimensions

All three export methods take `select`, a mapping from dimension slugs
(`Dimension.slug`) to member codes. Codes are **1-based member positions**
in file order.

- An `int` fixes the dimension at one member and drops its column.
- A `list[int]` keeps the column and limits it to those members. An empty list gives zero rows.
- An omitted dimension keeps all members.

An unknown slug, an unknown or duplicate code, or a non-integer code raises
`ValueError` before anything is decoded. A `select` that is not a mapping
raises `TypeError`.

```python
selection = {"geography": 2, "population_and_dwelling_counts_11": [1, 2]}
ivt.to_arrow(select=selection)
ivt.to_member_table(select=selection)
```

**Deprecated:** passing dimensions as keyword arguments, as in
`to_arrow(geography=2)`, still works but emits a `DeprecationWarning` and
will be removed in a later minor release. Combining keyword dimensions with
`select` raises `TypeError`. Keyword selection was replaced because a slug
could collide with an option such as `batch_size`.

### `to_arrow(*, select=None, status_codes=False, footnotes=False, max_memory_bytes=2_147_483_648)`

Returns one row per selected cell in file order. There is one unsigned
integer column per retained dimension, named by its slug and holding member
codes, then a nullable `float64` column named `value`. The schema metadata
carries `pyivt.dimension_encoding=one_based_index` and `pyivt.table_id`.
Each call builds a new table that the reader does not retain.

`pyivt.table_id` matches a member table with its fact table. It is a SHA-256
over the file's length, its metadata (header, members, labels, notes and
legends) and its value page directory, so it is computed without reading value
pages. It is not the SHA-256 of the file bytes and does not check the file's
integrity.

A null `value` is a missing cell: one that Beyond 20/20 displays as a symbol
such as `..` instead of a number. To export the reason too, pass
`status_codes=True`. See [Missing values](#missing-values).

Two options add columns after `value`. Without them, the schema is as described
above.

| Option | Column | Type | Content |
| --- | --- | --- | --- |
| `status_codes=True` | `status_code` | `int16`, never null | 0 for a published value, the `MissingValue.code` of a stated reason, or -1 for a missing cell whose reason the file does not state |
| `footnotes=True` | `footnote_numbers` | `list<uint16>`, never null | the `Footnote.number` of each footnote on the cell, in the order stored in the file; an empty list if there are none |

```python
table = ivt.to_arrow(status_codes=True, footnotes=True)
reasons = {entry.code: entry.symbol for entry in meta.missing_values}
notes = {note.number: note.description.en for note in meta.footnotes}
```

The result plus one copy of the file must fit `max_memory_bytes`, an
estimate in bytes that defaults to 2 GiB. The estimate adds 2 bytes per row for
`status_codes` and 20 for `footnotes`, enough for the 8 footnotes a cell can
hold. Larger selections raise
`ResourceLimitError`; raise the limit, or stream them with `iter_batches()`.
A limit that is not positive raises `ValueError`.

`to_arrow()` and `iter_batches()` decode values in parallel without the GIL, with
one worker per hardware thread. To use fewer, set the `RAYON_NUM_THREADS`
environment variable before the first export, for example `RAYON_NUM_THREADS=1`
in each process of a multi-process job. The output does not depend on the number
of workers.

### `iter_batches(*, select=None, status_codes=False, footnotes=False, batch_size=1_048_576, max_memory_bytes=2_147_483_648)`

Streams the `to_arrow()` table for the same options as a `pyarrow.RecordBatchReader` of
at most `batch_size` rows per batch. Batches keep file order and the same
schema and metadata, so concatenating them equals `to_arrow()`.
Memory stays near one copy of the file plus about two batches, which must
fit `max_memory_bytes`. The reader
supports the Arrow C stream protocol, so Polars and DuckDB can read
it without copying. It can be read once, and it stays valid after the `Ivt`
is released. `batch_size` must be positive.

`Ivt` itself does not implement `__arrow_c_stream__`; call `iter_batches()`.

### `to_member_table(*, select=None, language="en")`

Returns one row per retained member, in dimension order and then member order.
The same `select` picks the same members as `to_arrow()`. The schema metadata
carries `pyivt.dimension_encoding=one_based_index` and, when the selection
retains a dimension, `pyivt.table_id`. The columns are:

- `dimension`: a dictionary-encoded slug.
- `code`: the 1-based position. Its unsigned type is wide enough for the table's
  largest dimension; each fact column uses the width of its own dimension.
- `label`: nullable, in `language`, which is `"en"` or `"fr"`. Time-axis labels
  are ISO dates.
- The file's native member attributes, as strings, integers, floats or `date32`
  dates, null where absent. A name that collides with `dimension`, `code` or
  `label` gets a `native_` prefix. Incompatible attributes with the same name get
  numeric suffixes. A native `Code` field is kept as text, usually as
  `native_Code`, with its leading zeros and duplicate values.

To label a fact table, filter by `dimension` and cast `code` to the fact
column's type before joining:

```python
import pyarrow.compute as pc

lookup = members.filter(pc.equal(members["dimension"], "geography"))
lookup = lookup.select(["code", "label"])
lookup = lookup.set_column(0, "code", lookup["code"].cast(table["geography"].type))
labeled = table.join(lookup, keys="geography", right_keys="code")
```

## Metadata

All metadata objects are read-only snapshots; none can be constructed
directly except `LocalizedText` and `LocalizedLabels`. A missing field is
`None`, except where noted below.

Values keep the form decoded from the file. pyivt does not normalize them
across fields, so related fields can mark "absent" differently, as
`Footnote.number` and `MissingValue.code` do.

### `IvtMetadata`

Reading metadata does not decode cell values, hash the file or import PyArrow.
`open()` reads the records these properties need. Accessing them later
requires no further file reads.

`open()` parses the summary fields `product_id`, `title`, `universe`, `notes`,
`version` (the IVT format version, not pyivt's), `signature`, `author`,
`category`, `keywords`, `number_of_datapoints`, `frequency`
(`"monthly"`, `"quarterly"`, `"semi_annual"`, `"annual"` or `None`),
`start_date`, `end_date` (ISO date strings) and `read_only` (the table lock
stored in the file, or `None` if the file has no usable table settings;
filesystem permissions are ignored).

The following properties are parsed on first access and cached. They can
raise `IvtError` if parsing fails.

- `dimensions: list[Dimension]` in file order.
- `geographies: Geographies`.
- `footnotes: list[Footnote]` in legend order.
- `missing_values: list[MissingValue]` in legend order.

For a raw IVT path, a table with many member labels can take longer to open
than a much larger file with few labels. Each access to `dimensions` or
`geographies` returns a fresh snapshot, so keep the result when using it in
a loop. For a ZIP, `open()` first extracts the entire IVT to a temporary file.
If you open the same table repeatedly, extract it once and pass the IVT path.
See the [metadata benchmarks](benchmarks/metadata-read.md).

### `Dimension`

`slug`, `name`, `description`, `notes`, `items` (the member count),
`type` (`"geographic"`, `"normal"` or `"time_series"`) and `members`
(a `LocalizedLabels`).

**Names and slugs.** IVT files store axis names cut to 15 characters. When
the table notes contain a variable list, `name` and `description` use the
full English and French titles from it; otherwise they keep the stored name.
The geographic axis always has the slug `geography`. Other slugs come from
the full English title: its ASCII letters and digits, lowercased, with
every other run of characters replaced by `_`, cut to at most 40 characters
and made unique within the table with a `_2`, `_3`, ... suffix. Slugs name the
Arrow columns, the `select` keys, the member table's `dimension` values and
the generated types.

### `Geographies`

Parallel lists for the geographic axis: `member_id`, `geo_label`
(`LocalizedLabels`), and fields parsed from the English labels:
`geo_name`, `geo_uid`, `dqf_code` and `tnr_short_form`. Each list may be
`None`, and its entries may be `None`.

### `Footnote`

`symbol`, `number` (the 1-based legend position, or 0 when there is none) and
`description` (`LocalizedText`).

### Footnotes and notes

A file can attach text at four levels:

| Attached to | Where to read it |
| --- | --- |
| A cell | `footnote_numbers` from `to_arrow(footnotes=True)`, explained by `metadata.footnotes` |
| A member | the `_Description` (English) and `_ItemNotes2` (French) columns of `to_member_table()`, when the file has them |
| A dimension | `Dimension.notes` |
| The table | `metadata.notes` |

`metadata.footnotes` lists kinds of footnote, including ones that no cell uses.
Version 2 files do not store cell footnotes.

### `MissingValue`

`symbol`, `description` (`LocalizedText`), `code` (the 1-based legend position, or
`None` when there is none) and `stored` (`True` if the file stores the entry,
`False` for Beyond's built-in entry).

### Missing values

`missing_values` has the same symbols and descriptions as the "Missing Values"
table in Beyond 20/20's File Summary:

- It is empty if missing values are not enabled for the table.
- If they are enabled but the file stores no legend, it holds one entry, Beyond's
  built-in `-`, "Default Missing Value", with `stored` set to `False`.
- It lists kinds of missing value, including ones that no cell uses. Like the
  File Summary, it does not count missing cells.

`number_of_datapoints` is the File Summary's "Number of Datapoints": every
member combination, missing cells included. It equals the row count of a full
`to_arrow()`. The number of missing cells is `table["value"].null_count`; the
File Summary has no such figure.

Entry 1 is the default. Beyond shows it for a missing cell whose reason the file
does not state, which can happen in tables of any age. `status_code` keeps the
two apart: 1 means that the file states reason 1, and -1 means that it states no
reason. To label cells as Beyond does, treat -1 as 1. A cell whose status is not
in the legend has no symbol, and Beyond cannot display it; pyivt still exports a
null `value` and the stored code. See
[the evidence](investigations/missing-values.md).

### `LocalizedText` and `LocalizedLabels`

`LocalizedText(en=None, fr=None)` holds one string per language and
`LocalizedLabels(en=None, fr=None)` one list of labels per language. Read
them with `.en` / `.fr` or `["en"]` / `["fr"]`. A missing translation is
`None`, with no fallback to the other language. Any other key raises
`KeyError`.

## Errors

```text
ValueError
└── pyivt.IvtError
    ├── pyivt.CorruptFileError
    ├── pyivt.UnsupportedFormatError
    └── pyivt.ResourceLimitError   (also a MemoryError)
```

| Exception | Raised when |
| --- | --- |
| `CorruptFileError` | The file is truncated, its signature or header is damaged, or a record or directory points outside the file. The message starts with `Corrupt IVT file:`. |
| `UnsupportedFormatError` | The file is a valid IVT file, but its container version, descriptor or record layout is not supported. The message starts with `Unsupported IVT file:`. |
| `ResourceLimitError` | A memory estimate exceeds a safety limit. Narrow the selection or use `iter_batches()`. |

Every `IvtError` has the attributes `offset`, `length` and `file_len` (in
bytes), `slot` (header slot), `entry` (directory entry) and `dimension`
(zero-based axis), each `None` when unknown. `ResourceLimitError` adds
`estimate` and `limit` in bytes. Errors can come from `open()`, from the
lazy metadata properties, from the exports, and from reading a batch of an
`iter_batches()` stream.

Other failures use built-in exceptions: `OSError` for an unreadable path,
`TypeError` for an unsupported source, and `ValueError` for invalid
arguments such as an unknown slug.

## Command line

```sh
pyivt codegen 98100001.zip --output dimensions.py [--language en|fr]
```

Writes one Python module per table: an `IntEnum` per dimension whose values
are 1-based member codes, a `Dimensions` `TypedDict` to pass as `select`,
and `NATIVE_CODES[slug][code]`, the native code text or `None`. Enum names come
from the labels in `--language`, which defaults to `en`.

```python
from dimensions import Dimensions, Geography

table = ivt.to_arrow(select=Dimensions(geography=[Geography.CANADA]))
```

## Version

`pyivt.__version__` is the installed version, read from the package
metadata. The single source of the version is `Cargo.toml`.

## Typing

pyivt ships `py.typed` and stubs for the native extension. Install
`pyarrow-stubs` to see `pyarrow.Table` and `pyarrow.RecordBatchReader`
return types. The sample in `tests/typing` is checked with ty, mypy and
pyright in CI.

## Supported platforms

pyivt publishes one abi3 wheel per platform, which installs on CPython 3.11
and every later version. Before release, each wheel is installed on its own
platform on Python 3.11 and 3.15, and its Arrow exports are compared with
Statistics Canada CSVs and Beyond 20/20 exports. The test suite runs on
Linux, Windows and macOS with Python 3.11, 3.14 and 3.15.

| OS | Architectures | Wheel tag |
| --- | --- | --- |
| Linux (glibc 2.28+) | x86_64, aarch64 | `manylinux_2_28` |
| Linux (musl 1.2+, e.g. Alpine) | x86_64, aarch64 | `musllinux_1_2` |
| Windows | x64 | `win_amd64` |
| macOS | x86_64, arm64 | `macosx` |

PyArrow 14 has wheels for Python 3.11 and 3.12 only. Newer Pythons need a newer
PyArrow: 18+ for 3.13, 22+ for 3.14, 26+ for 3.15.

There are no wheels for Windows on ARM64. Installing there from the sdist needs a
Rust toolchain and is untested. Other platforms can also try the sdist.

Free-threaded CPython (`3.14t`, `3.15t`) and Python 3.10 and older are not
supported. Free-threaded CPython would need a newer PyO3 and separate non-abi3
builds.

## Stability and deprecation policy

pyivt follows [Semantic Versioning](https://semver.org/). Until 1.0.0 the API
can still change in any release. From 1.0.0 on, these rules apply.

**What is public.** The names in [Public names](#public-names), their
documented attributes, methods, parameters and defaults, the exception
classes and their base classes, `pyivt.__version__`, the `pyivt codegen`
options and the shape of the module it writes, and the export schemas:
column names and types, and the `pyivt.*` schema metadata keys.

**What is not.** Anything with a leading underscore; the exact text of
error messages; `repr()` output; performance and memory use, apart from the
documented bounds; and the value of `pyivt.table_id`, which identifies a
table but is not a stable checksum across versions.

**Breaking changes** include removing or renaming a public name, method,
attribute or parameter; changing a default, a return type or an export
schema; changing how slugs or names are derived for a given file; and
raising an exception that is not a subclass of the one raised before.

**Not breaking:** new public names, methods or attributes; new keyword-only
parameters with defaults; new `IvtError` subclasses below an existing
class; new schema metadata keys; reading files that used to be rejected;
and clearer error messages.

**Deprecation.** From 1.0.0 on, breaking changes ship only in a major release.
Before removing or changing anything public, pyivt emits a `DeprecationWarning`
(or a `FutureWarning` when the change alters results) for at least one minor
release, and the changelog lists it under *Deprecated* with a migration note.
The only exception is a fix for output that was wrong, such as misread values or
truncated names; those changes are marked **Breaking** in the changelog with
migration steps.

## Planned

The [field coverage report](investigations/field-coverage.md) compares what IVT
files encode with what pyivt exposes. The known gaps are text in languages other
than English and French, and a few fields whose meaning is not established yet.
