"""Operations timed by the Python worker (imports happen before timing)."""

from __future__ import annotations

from pathlib import Path
from typing import TYPE_CHECKING

import pyivt

if TYPE_CHECKING:
    import pyarrow as pa

# Fields that open() has already parsed.
SUMMARY_FIELDS = (
    "product_id",
    "title",
    "universe",
    "notes",
    "version",
    "signature",
    "author",
    "category",
    "keywords",
    "number_of_datapoints",
    "frequency",
    "start_date",
    "end_date",
    "read_only",
)
# Fields parsed on first access, including every member label.
LAZY_FIELDS = ("dimensions", "geographies", "footnotes", "missing_values")


def read_fields(metadata: pyivt.IvtMetadata, fields: tuple[str, ...]) -> None:
    for name in fields:
        getattr(metadata, name)


def open_summary(path: Path) -> pyivt.IvtMetadata:
    metadata = pyivt.open(path).metadata
    read_fields(metadata, SUMMARY_FIELDS)
    return metadata


def read_dimensions(metadata: pyivt.IvtMetadata) -> dict[str, int]:
    dimensions = metadata.dimensions
    labels = 0
    for dimension in dimensions:
        members = dimension.members
        labels += len(members.en or []) + len(members.fr or [])
    return {"dimensions": len(dimensions), "member_labels": labels}


def read_lazy_fields(metadata: pyivt.IvtMetadata) -> dict[str, int]:
    counts = read_dimensions(metadata)
    read_fields(metadata, LAZY_FIELDS[1:])
    return counts


def extract_metadata_with_pyivt(path: Path) -> tuple[pyivt.IvtMetadata, dict[str, int]]:
    metadata = open_summary(path)
    return metadata, read_lazy_fields(metadata)


def convert_to_arrow_with_pyivt(path: Path) -> pa.Table:
    return pyivt.open(path).to_arrow()
