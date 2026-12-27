# Statistics Canada cell symbols

`symbols.json` lists every cell that has a symbol in five official English CSV
downloads. Each number is the zero-based row of the cell in file order, which is
the row order of `to_arrow()`. The symbols are missing reasons (`..`, `...`) and
footnotes (`r`, `E`); `r,E` means both footnotes. `csv_sha256` is the hash of the
CSV inside the archive.

No value here comes from pyivt. The files were downloaded on 2026-12-26 from
`https://www150.statcan.gc.ca/n1/en/tbl/csv/<product>-eng.zip`. To rebuild:

```shell
python scripts/extract_statcan_symbols.py 98100002-eng.zip 98100003-eng.zip \
  98100009-eng.zip 98100010-eng.zip 98100012-eng.zip \
  --output tests/fixtures/statcan-symbols/symbols.json
```

`tests/test_cell_annotations.py` compares every cell of these tables, including
the cells without a symbol. See
[the investigation](../../../docs/investigations/field-coverage.md).

Adapted from Statistics Canada, tables 98-10-0002, 98-10-0003, 98-10-0009,
98-10-0010 and 98-10-0012. This does not constitute an endorsement by Statistics
Canada. Data are supplied under the
[Statistics Canada Open Licence](https://www.statcan.gc.ca/en/terms-conditions/open-licence).
