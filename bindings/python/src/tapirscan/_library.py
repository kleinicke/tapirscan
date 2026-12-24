"""Locate, version-check and bind the native library shared by scanners and parsing."""

from __future__ import annotations

import ctypes as c
import os
import platform
import sys
from pathlib import Path
from typing import Any, TypeAlias

ABI_VERSION = 8

_ERROR_CODES = {1: "invalid_input", 2: "disposed", 3: "engine", 4: "engine"}

# Native function name -> (argument types, result type).
Signatures: TypeAlias = dict[str, tuple[list[Any], Any]]


class ScannerError(RuntimeError):
    """A native scanner failure; `code` matches the JavaScript error codes."""

    def __init__(self, status: int, message: str) -> None:
        """Keep the native status and name its error code."""
        self.status = status
        """Native status code."""
        self.code = _ERROR_CODES.get(status, "engine")
        """Error code shared with JavaScript: `"invalid_input"`, `"disposed"` or
        `"engine"`."""
        super().__init__(f"{message} (status {status})")


def library_path(library_dir: str | os.PathLike[str] | None) -> Path:
    """Resolve the native library from the argument, environment or wheel."""
    directory = (
        library_dir
        if library_dir is not None
        else os.environ.get("TAPIRSCAN_LIBRARY_DIR") or None
    )
    if directory is None:
        directory = Path(__file__).resolve().parent / "_native"
        if not directory.is_dir():
            msg = (
                "This installation has no bundled native library. "
                "Install a platform wheel, or set library_dir / "
                "TAPIRSCAN_LIBRARY_DIR for a source checkout."
            )
            raise ValueError(msg)
    prefix, suffix = (
        ("", ".dll")
        if sys.platform == "win32"
        else ("lib", ".dylib" if sys.platform == "darwin" else ".so")
    )
    return Path(directory).expanduser().resolve() / f"{prefix}tapirscan{suffix}"


def open_library(path: Path) -> c.CDLL:
    """Open a native library, or say which one failed and what to do."""
    try:
        return c.CDLL(str(path))
    except OSError as error:
        msg = (
            f"Cannot load the native library {path} "
            f"on {sys.platform} {platform.machine()}: {error}. "
            "Install a platform wheel, or point library_dir / "
            "TAPIRSCAN_LIBRARY_DIR at a library built for this platform."
        )
        raise OSError(msg) from error


def load(path: Path) -> c.CDLL:
    """Load the library and check its version before resolving other symbols."""
    lib = open_library(path)
    lib.tapirscan_abi_version.argtypes = []
    lib.tapirscan_abi_version.restype = c.c_uint32
    actual_abi = lib.tapirscan_abi_version()
    if actual_abi != ABI_VERSION:
        msg = (
            f"Native library ABI mismatch: expected {ABI_VERSION}, "
            f"got {actual_abi} from {path}. "
            "Rebuild the native library or reinstall a matching wheel."
        )
        raise RuntimeError(msg)
    bind(lib, {"tapirscan_status_message": ([c.c_int32], c.c_char_p)})
    return lib


def bind(lib: c.CDLL, signatures: Signatures) -> None:
    """Declare the argument and result types of native functions."""
    for name, (args, result) in signatures.items():
        fn = getattr(lib, name)
        fn.argtypes = args
        fn.restype = result


def check(lib: c.CDLL, code: int, detail: str = "") -> None:
    """Raise `ScannerError` for a nonzero native status."""
    if code:
        message = detail or lib.tapirscan_status_message(code).decode()
        raise ScannerError(code, message)
