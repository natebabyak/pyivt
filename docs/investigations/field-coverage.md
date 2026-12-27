# IVT field coverage

Investigation date: 2026-12-26. This page lists the fields that supported IVT
files encode and says which ones the public API reaches. It also records the
evidence for cell footnotes, which earlier releases read incorrectly.

The survey covers the 31 development files (20 version 4, 11 version 2), the
four tables installed with Beyond 20/20 (version 4), and 98100241.

## Exposed fields

| Field in the file | Public API |
| --- | --- |
| Cell values | `value` in `to_arrow()` and `iter_batches()` |
| Reason a cell is missing | `status_code`, with `status_codes=True` |
| Footnotes on a cell | `footnote_numbers`, with `footnotes=True` |
| Missing-value legend | `metadata.missing_values` |
| Footnote legend | `metadata.footnotes` |
| Notes on a member | `_Description` (English) and `_ItemNotes2` (French) in `to_member_table()` |
| Notes on a dimension | `Dimension.notes` |
| Notes on the table | `metadata.notes` |
| Member codes, labels, dates and custom attributes | `to_member_table()` |
| Dimension names, descriptions, types and sizes | `metadata.dimensions` |
| Title, author, category, keywords | `metadata` |
| Frequency, start and end dates, table lock | `metadata` |

## Where a footnote can attach

"Footnote" means two different things in these files. A legend footnote is a
symbol such as `(R)` that applies to cells. A note is free text on a member, a
dimension or the whole table, and has no legend entry.

| Scope | Encoding | Found in |
| --- | --- | --- |
| Cell | record type 2 on a value page, pointing into the legend | 11 of the 20 version 4 development tables, and `Sample.ivt` |
| Member | a text reference field on the dimension | version 2 and version 4 tables |
| Dimension | a record named by the dimension summary row | version 2 and version 4 tables |
| Table | a text record per language | version 2 and version 4 tables |

No version 2 file has a legend or an extended page record, so none can attach a
footnote to a cell or state why a cell is missing.

Member notes were compared with Statistics Canada's own metadata for the five
tables below. All 8,815 members agree, both those with notes and those without.

## Cell footnote record

A page with flag `0x20` ends with one or two records. Record type 1 holds the
missing reasons. Record type 2 holds the footnotes:

| Part | Size | Meaning |
| --- | --- | --- |
| type | `u8` | 2 |
| id width | `u8` | 1, 2, 4 or 8 bits |
| entry count | `u16` | number of cells with footnotes, at most 2048 |
| entries | `u16` each | `cell << 5 \| count`; count is at most 8 |
| ids | id width each | footnotes of every entry in order, most significant bit first |

An id is zero-based, so id `k` is the legend entry with `Footnote.number`
`k + 1`.

pyivt used to report the raw entry words in a private column and skipped the
ids. Those words are not footnote references: their low bits are a count.

### Evidence from the browser

Target: `Brwpro.exe`, SHA-256
`f9c2a065f6b7c110842f9f4f5eea492f7ff1969df50994e81f95cfe105230bae`. REA
identified the file (evidence
`ev_a9e6dab48e340bbb3b0ce495857e545a4b161f239ace24301f1962ff814e47b5`). The
instructions were read with GNU objdump, so they are shell observations and not
REA Evidence records.

| Address | Observation |
| --- | --- |
| `0x14022d9f7` | rejects an id width other than 1, 2, 4 or 8 |
| `0x14022da44` | rejects more than `0x800` entries |
| `0x14022dadc` | shifts an entry right by 5 to get the cell |
| `0x14022db77` | masks an entry with `0x1f` and rejects a count above 8 |
| `0x140256280` | adds the counts of earlier entries to find a cell's ids |
| `0x1402559d0` | unpacks ids from the most significant bit |

In all 12 files with these records, every record is exactly as long as this
layout predicts, and the entries are in ascending cell order.

### Evidence from Statistics Canada

Official CSV downloads print a symbol next to each value. Every cell of five
tables was compared with `status_code` and `footnote_numbers`, resolved through
the two legends:

| Table | Cells | Cells with a symbol | Disagreements |
| --- | ---: | ---: | ---: |
| 98100002 | 71,084 | 3,236 | 0 |
| 98100003 | 15,067 | 721 | 0 |
| 98100009 | 630 | 8 | 0 |
| 98100010 | 2,464 | 14 | 0 |
| 98100012 | 11,893 | 345 | 0 |

Of these cells, 24 have two footnotes. The CSV always prints `r,E`, but the file
stores either order. pyivt keeps the file's order.
[`tests/fixtures/statcan-symbols`](../../tests/fixtures/statcan-symbols/README.md)
holds the reference, and `tests/test_cell_annotations.py` checks it.

The held-out files were also exported with both columns, without changing the
parser afterwards. All ten succeed. The two JODI tables come from another
producer and put a footnote on every cell, including missing ones; every number
is in their legend. Their footnotes were not compared with JODI's own data.

## Values supplied by Beyond 20/20

These are not in the file. pyivt does not present them as file content.

- **The built-in legend entry.** Without a stored legend, Beyond shows `-`,
  "Default Missing Value". pyivt reports it with `MissingValue.stored` false. A
  stored entry can use the same symbol: `Oecd.ivt` stores its own `-`.
- **The symbol of an unstated reason.** Beyond shows legend entry 1 for a cell
  that is only marked missing. pyivt exports `-1`, not `1`.
- **Parentheses around a footnote symbol.** Beyond adds them if they are absent,
  and `Footnote.symbol` follows Beyond.
- **Rounding.** Beyond rounds what it displays. pyivt exports the stored value.
  The `_Decimals` member attribute is available from `to_member_table()`.

Some public fields are also derived by pyivt rather than stored as such: slugs,
full dimension titles, and `Geographies` fields parsed from labels.

## Remaining gaps

| Field | State |
| --- | --- |
| Languages other than English and French | Present in the four installed tables (Spanish). Member labels and notes are reachable as attributes. Table text, dimension names and legend text are not. Tracked in NAT-644. |
| Legend of a table with missing-value mode 0 | `missing_values` is empty, as in Beyond's File Summary, even if a legend is stored. No surveyed file combines the two. |
| Number stored under a missing cell | Not exported. In every surveyed file, the number under a cell with a stated reason is zero. |

## Unverified fields

pyivt does not expose these, because their meaning is not established. NAT-645
tracks them.

| Field | What was observed |
| --- | --- |
| Header slot 2 | In every version 4 file. One 18-byte record, then a 14-byte row per dimension. Possibly the default view layout. |
| Table settings `+0x04`, `+0x10`, `+0x14` | 0 or 1; always 20; equal to the frequency |
| Table flag bits 1 to 3 | See [read-only-flag.md](read-only-flag.md) |
| Axis matrix row `+8`, `+10`, `+78` | Small numbers |
| Dimension summary row `+20`, `+24` onward | Small numbers |
| Master record 5 | Paths of the source databases, only in the four installed tables |
| Bytes after the last page record | Nonzero in two pages of 98100241; ignored |
