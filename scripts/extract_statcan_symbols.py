"""Extract per-cell symbols from official StatCan CSVs into a test reference.

Reads only the CSV archives and does not import pyivt, so the output is an
independent check of the exported status codes and footnotes. Download
`https://www150.statcan.gc.ca/n1/en/tbl/csv/<product>-eng.zip` for each product.
"""

import argparse
import csv
import hashlib
import io
import json
import zipfile
from pathlib import Path


def symbols(archive: Path) -> dict:
    """Row of every cell that has a symbol, in the table's Cartesian order."""
    product = archive.name.split("-")[0]
    with zipfile.ZipFile(archive) as source:
        content = source.read(f"{product}.csv")
    header, *rows = csv.reader(io.StringIO(content.decode("utf-8-sig"), newline=""))
    rows = [row for row in rows if row]
    coordinate = header.index("Coordinate")
    first = coordinate + 1
    columns = (len(header) - first) // 2
    # These tables have one dimension besides the one spread over the columns.
    if sorted(int(row[coordinate]) for row in rows) != list(range(1, len(rows) + 1)):
        raise ValueError(f"{archive}: expected one row per member of one dimension")
    found: dict[str, list[int]] = {}
    for row in rows:
        base = (int(row[coordinate]) - 1) * columns
        for column in range(columns):
            if symbol := row[first + 2 * column + 1]:
                found.setdefault(symbol, []).append(base + column)
    return {
        "product": product,
        "csv_sha256": hashlib.sha256(content).hexdigest(),
        "cells": len(rows) * columns,
        "symbols": {symbol: sorted(cells) for symbol, cells in sorted(found.items())},
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archives", type=Path, nargs="+")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    tables = [symbols(archive) for archive in sorted(args.archives)]
    lines = ",\n".join(json.dumps(table, separators=(",", ":")) for table in tables)
    args.output.write_text(f"[\n{lines}\n]\n", encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
