# Missing values evidence

Investigation date: 2026-11-25. This records how pyivt's missing cells and
`IvtMetadata.missing_values` relate to Beyond 20/20's File Summary and to the
symbols it displays in cells.

## Method

- Target: `Brwpro.exe`, SHA-256
  `f9c2a065f6b7c110842f9f4f5eea492f7ff1969df50994e81f95cfe105230bae`.
- Every result is a runtime observation: the File Summary in English and
  French, and File → Save As → CSV of the displayed cells. Files were writable
  copies; "patched" copies change only the named records.
- The missing-value mode is the `u16` at payload offset 2 of the table settings
  record. See [read-only-flag.md](read-only-flag.md).

## File Summary "Missing Values" table

All 31 development files and the four installed samples follow one rule:

| Mode | Legend stored in the file | File Summary table | Files |
| --- | --- | --- | --- |
| 0 | no | absent | `00060117`, `PROVIND`, `PROVSIC3`, `PROVSIC3-1`, `PRVNAIC1` |
| 3 | no | one built-in entry | `00060104`, `00060108`, `00060208`, `tb611996`, `EDDTAB39`, `EMPLOY1` |
| 1, 3 | yes | the stored legend | 20 training files, 4 samples |

The built-in entry is `-`, "Default Missing Value" / "Valeur manquante par
défaut": strings 5596 and 5597 in the browser's `Bres.ini`. It is not in the
file. The samples store a similar entry, with a different French text.

Patched copies agree. Setting mode 0 removes the table even when the file
stores a legend, and setting mode 1 keeps it. Clearing the legend slot replaces
a stored legend with the built-in entry.

The table lists kinds of missing value. It has no counts and no codes, and it
lists entries that no cell uses. "Number of Datapoints" is the full cube,
missing cells included. The File Summary has no figure for missing cells.

## Cells

**Stated reasons.** A status of `n` in an extended page record is the `n`th
legend entry. Cutting the legend of 98100017 to two entries makes Beyond fail on
its first status 3 cell with `ElementPos=2 ElementCount=2`. Clearing the legend
gives `ElementPos=2 ElementCount=1`. So status `n` is element `n - 1`.

**Unstated reasons.** A page mask marks a cell missing without a reason. pyivt
records status `-1`. Beyond displays the first legend entry, or the built-in
entry when none is stored: `-` in `00060208`, and `..` in 98100015. This is not
limited to old files: 98100015 is a 2021 table.

**Mode 0.** Cells still show symbols when the File Summary has no table.

**Zeros.** In a page without extended records:

| Mode | Stored zero, mask present | Stored zero, no mask or blank page |
| --- | --- | --- |
| 3 | missing unless its bit is set | missing |
| 0, 1 | missing if its bit is set | zero |

Mode 3 starts cells out as missing, so publishing a zero needs a mask. pyivt
used to publish the zeros of mask-free pages. In 98100015 that gave population
0 for Kahnawake and 14 other areas that Beyond shows as `..` (60 cells). In
`EDDTAB39` it gave 0 for the whole year 1976, which Beyond shows as `-` (220
cells). The same rule makes 84 cells of `EMPLOY1` missing. canivt, the reference
reader used elsewhere in the tests, also reads these cells as zero.

Patched copies of `EDDTAB39` confirm the mask-free cases. Zeros show as `-` in
mode 3 and as `0.0` in modes 0 and 1. The cells of a blank directory entry show
as `-` in mode 3 and as `0.0` in mode 1.

## What pyivt does

| | File Summary / Beyond | pyivt |
| --- | --- | --- |
| Legend | "Missing Values" table | `metadata.missing_values`: same symbols and descriptions |
| Legend code | not shown | `MissingValue.code`: 1-based legend position |
| Size | "Number of Datapoints" | `metadata.number_of_datapoints`, saturating at `2**63 - 1` |
| Missing cell | a legend symbol | null `value` in `to_arrow()` and `iter_batches()` |
| Reason of a cell | the symbol's description | private stream only; the public API is still planned |

All 317,020 cells of 98100015 agree with Beyond's export, as do the displayed
slices of `00060208`, `EDDTAB39` and 98100017. The references are in
[`tests/fixtures/missing-values`](../../tests/fixtures/missing-values/README.md).

## Cases that cannot be represented

- **A status beyond the legend.** Beyond itself fails on such a cell. pyivt
  gives a null value with no symbol. No file in the corpus contains one.
- **Stated and unstated defaults look the same in Beyond.** The private stream
  keeps them apart as status 1 and `-1`; the symbol is the same.
- **The public `value` column has one kind of null.** It does not say which
  legend entry applies, because the public per-cell status API is not designed.

## Limits

- Only displayed slices were compared, apart from 98100015 here and `00060104`
  in the [legacy references](../../tests/fixtures/legacy/README.md). The zero
  cells of `EMPLOY1` were not displayed; they follow the rule above.
- `Products.ivt`, `People.ivt` and `Sample.ivt` are the only original mode 1
  files.
- A file without usable table settings reports only a stored legend. Its values
  cannot be exported.
- The held-out results and `v4-baseline.json` record earlier releases and were
  not regenerated.
