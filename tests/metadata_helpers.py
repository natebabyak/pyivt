"""Shared comparison of pyivt metadata objects."""

from __future__ import annotations


def snapshot(value, depth=0):
    """Every public, non-callable attribute, recursively, for exact comparison."""
    if value is None or isinstance(value, (bool, int, float, str)):
        return value
    if isinstance(value, (list, tuple)):
        return [snapshot(item, depth + 1) for item in value]
    if isinstance(value, dict):
        return {str(k): snapshot(v, depth + 1) for k, v in value.items()}
    assert depth < 10, f"unexpected nesting at {type(value).__name__}"
    out = {"type": type(value).__name__}
    for name in dir(value):
        if name.startswith("_"):
            continue
        attribute = getattr(value, name)
        if not callable(attribute):
            out[name] = snapshot(attribute, depth + 1)
    return out
