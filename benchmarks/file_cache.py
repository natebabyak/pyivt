"""Put an input file into, or drop it from, the operating system's page cache."""

from __future__ import annotations

import os
import sys
from pathlib import Path

from benchmarks.harness import BackendUnavailable

CACHE_STATES = ("warm", "cold")


def prepare_file_cache(path: Path, state: str) -> None:
    """Warm the OS file cache or request eviction for ``path``.

    ``cold`` covers the operating system's cache only. A drive's own cache, and
    file system metadata such as the directory entry, can still be warm.
    Eviction is best effort, for example when another process maps the file.
    """
    if state == "warm":
        with path.open("rb") as stream:
            while stream.read(1 << 20):
                pass
    elif state == "cold":
        _evict(path)
    else:
        raise ValueError(f"Unknown cache state: {state}")


def _evict(path: Path) -> None:
    if sys.platform == "win32":
        import ctypes
        from ctypes import wintypes

        # Windows purges a file's cached pages when it is opened without
        # buffering and no other handle uses the cache.
        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel32.CreateFileW.restype = wintypes.HANDLE
        kernel32.CreateFileW.argtypes = [
            wintypes.LPCWSTR,
            wintypes.DWORD,
            wintypes.DWORD,
            wintypes.LPVOID,
            wintypes.DWORD,
            wintypes.DWORD,
            wintypes.HANDLE,
        ]
        kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
        generic_read, share_all, open_existing = 0x80000000, 0x7, 3
        no_buffering = 0x20000000
        handle = kernel32.CreateFileW(
            str(path), generic_read, share_all, None, open_existing, no_buffering, None
        )
        if handle == wintypes.HANDLE(-1).value:
            raise ctypes.WinError(ctypes.get_last_error())
        kernel32.CloseHandle(handle)
    elif sys.platform == "linux":
        descriptor = os.open(path, os.O_RDONLY)
        try:
            # Only clean pages are dropped, so write back a fresh download first.
            os.fsync(descriptor)
            os.posix_fadvise(descriptor, 0, 0, os.POSIX_FADV_DONTNEED)
        finally:
            os.close(descriptor)
    else:
        raise BackendUnavailable(
            f"--ivt-cache cold is not supported on {sys.platform}; use warm"
        )
