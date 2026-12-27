# Metadata reads

All 216 metadata samples decoded **zero value pages**. Opening the 208 MB
IVT and reading its summary took four native reads totaling 179,575 bytes
(0.086% of the file). Fetching dimensions and both languages of member labels
afterward required no more reads. The 16 MB table took longer to open because
its metadata alone required 13.8 MB of reads.

## Inputs and work counts

Each linked Statistics Canada ZIP contained one IVT. Before benchmarking, we
verified that its SHA-256 matched the raw input. The [sample data](metadata-read.json)
includes all six file hashes, elapsed and CPU times, sampled memory growth,
and the work counts shared by every round of each case.

| Table | Cells | Labels, EN + FR | IVT bytes | ZIP bytes | Native bytes read | Reads |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [98100001](https://www150.statcan.gc.ca/n1/en/tbl/b2020/98100001.zip) | 154 | 50 | 27,680 | 9,182 | 35,534 | 3 |
| [98100015](https://www150.statcan.gc.ca/n1/en/tbl/b2020/98100015.zip) | 317,020 | 126,818 | 16,404,508 | 2,422,668 | 13,793,399 | 7 |
| [98100532](https://www150.statcan.gc.ca/n1/en/tbl/b2020/98100532.zip) | 126,198,000 | 1,812 | 208,450,429 | 11,246,300 | 179,575 | 4 |

The native counters sum requested IVT ranges, including overlaps on small
files. They exclude Python's four-byte signature check, ZIP extraction and
OS read-ahead. They were identical for raw and extracted IVTs, and for summary
and full metadata reads. ZIP timings include streaming the entire member to
a temporary file. Reopening a ZIP repeats that work.

## Timings

Each entry gives the median wall time in **milliseconds** and the minimum
and maximum of six runs. Each sample used a fresh worker. Process startup,
imports, cache preparation, result checks and final cleanup were outside
the timer. These are local baselines under load. The overlapping ranges on
the large ZIP make any difference between cold and warm opens inconclusive.

The **summary** operation calls `pyivt.open(path)` and reads every
[summary property](../api.md#ivtmetadata). **Repeat** does the same after
one untimed summary read in the same process, using a new reader.

| Input | Summary, cold | Summary, warm | Repeat, warm |
| --- | ---: | ---: | ---: |
| 98100001.ivt | 4.72 (3.91–5.88) | 3.93 (3.26–4.23) | 1.07 (0.89–1.52) |
| 98100001.zip | 19.45 (18.50–22.21) | 18.70 (17.54–20.53) | 12.32 (10.94–14.58) |
| 98100015.ivt | 46.94 (45.47–57.73) | 44.14 (38.73–49.82) | 41.17 (38.15–46.82) |
| 98100015.zip | 134.27 (129.23–145.30) | 125.97 (124.77–130.16) | 118.78 (117.65–136.63) |
| 98100532.ivt | 5.33 (4.99–6.33) | 3.94 (3.22–4.56) | 1.31 (1.21–1.60) |
| 98100532.zip | 831.09 (801.70–1085.19) | 913.27 (787.37–1003.22) | 796.60 (777.41–811.53) |

**Lazy** times first access to `dimensions` and materializes each dimension's
`members.en` and `members.fr` lists on an already open reader. **All** times
the entire path from open through summary, dimensions, labels, geographies,
footnotes and missing values. Each column is measured independently.

| Input | Lazy, warm | All, cold | All, warm |
| --- | ---: | ---: | ---: |
| 98100001.ivt | 0.18 (0.17–0.30) | 5.03 (4.26–5.66) | 4.82 (3.88–6.79) |
| 98100001.zip | 0.22 (0.18–0.25) | 20.56 (19.77–21.85) | 20.08 (18.70–24.50) |
| 98100015.ivt | 368.29 (345.41–408.69) | 1123.79 (1106.28–1149.18) | 1137.14 (1079.78–1196.53) |
| 98100015.zip | 358.55 (356.30–377.44) | 1194.09 (1180.29–1221.59) | 1198.50 (1186.50–1220.74) |
| 98100532.ivt | 2.68 (2.44–3.31) | 9.21 (8.48–12.37) | 8.50 (6.55–9.40) |
| 98100532.zip | 2.42 (1.81–2.86) | 815.47 (785.30–827.49) | 819.88 (795.54–904.36) |

Two separate diagnostics help explain where time went. Across six runs,
streaming 98100532 from ZIP to disk took 704 ms (677–779) and opening the
new temporary IVT took 24 ms (13–36). For 98100015, reading dimensions and
labels took 354 ms (340–355), geographies took 698 ms (687–713), and the two
legends together took 0.09 ms (0.08–0.12). This table has 63,404 geography
members. Labels alone accounted for roughly a third of its full metadata time.

## Reproduce

Measured December 26, 2026 on Windows 11 x64 build 26300, Intel Core
i7-11800H (16 logical CPUs), 15.7 GiB RAM, CPython 3.13.3 and Rust 1.99.1.
The release build used this branch's instrumentation on base `bd7e9de`.
System CPU use averaged 42–47% per round. We ran one worker at a time,
pairing warm and cold samples and reversing case order on alternate rounds.
All product IDs, dimension and label counts, loaded fields and I/O counts
matched expectations. The worker samples RSS at 1 ms intervals, so short
peaks can be missed. Windows CPU time can round down to zero for short reads.

Warm preparation reads the whole input into the OS cache. Cold preparation
requests eviction of that file on Windows or Linux. This is best effort and
leaves the drive cache and directory entries alone. On this machine a separate
full read of 98100532 registered about 208 MB of disk reads after eviction
and zero after warming. For ZIPs, cache preparation applies to the archive.
Repeat and lazy operations open the input before timing and run only warm.

Put the three ZIPs and their extracted IVTs in a directory called `inputs`.
The following commands run the same cases grouped by cache state. To
interleave states, run one round per invocation and alternate the order.

```sh
uv run --no-sync maturin develop --release
uv run --no-sync pytest benchmarks/test_metadata.py --ivt-backends pyivt \
  --ivt-data-dir inputs --ivt-rounds 6 --ivt-cache warm --ivt-report warm.json
uv run --no-sync pytest benchmarks/test_metadata.py --ivt-backends pyivt \
  --ivt-data-dir inputs --ivt-rounds 6 --ivt-cache cold --ivt-report cold.json
```

[CI checks](../../tests/test_metadata_only_path.py) bound reads per fixture,
check lazy state, and count entries into the value page decoder. Real exports
verify the counter advances. Corrupting value pages leaves metadata unchanged
and makes export fail. On systems with process I/O counters, a padded file
also catches full reads that bypass the native reader. No timing threshold
is used.
