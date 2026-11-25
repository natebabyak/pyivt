# Missing-value references

Professional Browser exports of tables with missing cells. The CSVs are original
bytes with **Standard Header** checked, in Windows-1252 encoding.
[`browser-exports.json`](browser-exports.json) pins the executable, the inputs,
the CSV hashes and the selected coordinates.

`98100015-browser.json` is derived from the complete 317,020-cell CSV export of
98100015, which is too large to keep; its SHA-256 is recorded. It lists every
cell that the CSV shows as a symbol, as 1-based geography rows and 1-based
columns. Every other cell of the export is a number.

No value here comes from pyivt. See
[the investigation](../../../docs/investigations/missing-values.md).

Adapted from Statistics Canada, tables 98-10-0015 and 98-10-0017, Health
Statistics at a Glance 1999, and Census of Agriculture 1996. This does not
constitute an endorsement by Statistics Canada. Data are supplied under the
[Statistics Canada Open Licence](https://www.statcan.gc.ca/en/terms-conditions/open-licence).
