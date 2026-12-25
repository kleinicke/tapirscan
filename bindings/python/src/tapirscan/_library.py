"""The native libraries, with the structures and functions of `tapirscan.h`."""

from __future__ import annotations

import ctypes as c
import platform
import sys
from functools import lru_cache
from pathlib import Path
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from collections.abc import Callable

ABI_VERSION = 8
ERROR_SIZE = 512

directory = Path(__file__).resolve().parent / "_native"
"""Where the libraries are. Only tests and `scripts/compare_scanners.py` set it, to use
another build; a `Scanner` keeps the library that it was created with."""


class ScannerError(RuntimeError):
    """The native scanner failed. The image is not the reason: see `ImageError`."""

    __module__ = "tapirscan"  # What a traceback shows.

    def __init__(self, status: int, message: str) -> None:
        """Keep the native status beside the message."""
        super().__init__(status, message)
        self.status = status
        """Native status code."""
        self.message = message
        """What went wrong."""

    def __str__(self) -> str:
        """Return the message and the status."""
        return f"{self.message} (status {self.status})"


class Structure(c.Structure):
    """A structure that starts with its own size, as those of the C interface do."""

    def __init__(self, **values: object) -> None:
        """Set the size and the given fields."""
        super().__init__(struct_size=c.sizeof(self), **values)


class ScannerOptions(Structure):
    _fields_ = (
        ("struct_size", c.c_uint32),
        ("mode", c.c_uint32),
        ("formats", c.c_uint64),
        ("ean_add_on_policy", c.c_uint32),
        ("parallel", c.c_uint32),
    )


class Image(Structure):
    _fields_ = (
        ("struct_size", c.c_uint32),
        ("channels", c.c_uint32),
        ("length", c.c_uint64),
        ("width", c.c_uint64),
        ("height", c.c_uint64),
        ("stride", c.c_uint64),
        ("data", c.c_char_p),
    )


class ScanOptions(Structure):
    _fields_ = (
        ("struct_size", c.c_uint32),
        ("reserved", c.c_uint32),
        ("formats", c.c_uint64),
        ("stop_after_first", c.c_uint64),
    )


class Point(c.Structure):
    _fields_ = (("x", c.c_double), ("y", c.c_double))


class ResultInfo(Structure):
    _fields_ = (
        ("struct_size", c.c_uint32),
        ("mode", c.c_uint32),
        ("barcode_count", c.c_uint64),
        ("undecoded_count", c.c_uint64),
        ("width", c.c_uint64),
        ("height", c.c_uint64),
        ("elapsed_ms", c.c_double),
    )


class Barcode(Structure):
    _fields_ = (
        ("struct_size", c.c_uint32),
        ("gs1", c.c_int32),
        ("polygon", Point * 4),
        ("support", c.c_uint64),
        ("format", c.c_uint64),
        ("reader_initialization", c.c_int32),
        ("structured_append_parity", c.c_int32),
        ("structured_append_index", c.c_uint64),
        ("structured_append_count", c.c_uint64),
        ("text_length", c.c_uint64),
        ("payload_bytes_length", c.c_uint64),
        ("ean_add_on_length", c.c_uint64),
        ("structured_append_id_length", c.c_uint64),
        ("composite_linear_format", c.c_uint64),
        ("composite_linear_length", c.c_uint64),
    )


class Undecoded(Structure):
    _fields_ = (
        ("struct_size", c.c_uint32),
        ("reserved", c.c_uint32),
        ("polygon", Point * 4),
        ("format", c.c_uint64),
    )


class ContentInfo(Structure):
    _fields_ = (
        ("struct_size", c.c_uint32),
        ("kind", c.c_uint32),
        ("field_count", c.c_uint64),
    )


class ContentField(Structure):
    _fields_ = (
        ("struct_size", c.c_uint32),
        ("reserved", c.c_uint32),
        ("name_length", c.c_uint64),
        ("value_length", c.c_uint64),
    )


_U64 = c.c_uint64
_OUT = c.POINTER(_U64)
_TEXT = (c.c_char_p, _U64, c.c_int32, _OUT, c.c_char_p)
_SCAN = (_U64, c.POINTER(Image), c.POINTER(ScanOptions), _OUT, c.c_char_p)
# The arguments of every function; each returns a status.
_FUNCTIONS = {
    "tapirscan_scanner_create": (c.POINTER(ScannerOptions), _OUT, c.c_char_p),
    "tapirscan_scanner_destroy": (_U64,),
    "tapirscan_scan": _SCAN,
    "tapirscan_inspect": _SCAN,
    "tapirscan_result_count": (_U64, _OUT),
    "tapirscan_result_info": (_U64, c.POINTER(ResultInfo)),
    "tapirscan_result_barcode": (_U64, _U64, c.POINTER(Barcode)),
    "tapirscan_result_undecoded": (_U64, _U64, c.POINTER(Undecoded)),
    "tapirscan_result_copy": (_U64, _U64, c.c_uint32, c.c_char_p, _U64),
    "tapirscan_result_json_length": (_U64, _OUT),
    "tapirscan_result_copy_json": (_U64, c.c_char_p, _U64),
    "tapirscan_result_destroy": (_U64,),
    "tapirscan_parse_content": _TEXT,
    "tapirscan_parse_barcode_content": (_U64, *_TEXT),
    "tapirscan_content_info": (_U64, c.POINTER(ContentInfo)),
    "tapirscan_content_field": (_U64, _U64, c.POINTER(ContentField)),
    "tapirscan_content_copy": (_U64, _U64, c.c_uint32, c.c_char_p, _U64),
    "tapirscan_content_destroy": (_U64,),
}


def open_library(folder: Path, name: str, abi: tuple[str, int]) -> c.CDLL:
    """Open a library whose function `abi[0]` must return the version `abi[1]`."""
    prefix = "" if sys.platform == "win32" else "lib"
    suffix = {"win32": "dll", "darwin": "dylib"}.get(sys.platform, "so")
    path = folder / f"{prefix}{name}.{suffix}"
    fix = (
        "Install a wheel for this platform or, in a source checkout, build the "
        "native libraries (docs/DEVELOPMENT.md)."
    )
    try:
        library = c.CDLL(str(path))
    except OSError as error:
        msg = (
            f"Cannot load the native library {path} "
            f"on {sys.platform} {platform.machine()}: {error}. {fix}"
        )
        raise ImportError(msg) from error
    function, expected = abi
    if (actual := getattr(library, function)()) != expected:
        msg = f"{path} has ABI version {actual}, expected {expected}. {fix}"
        raise ImportError(msg)
    return library


def scanner_library() -> c.CDLL:
    """Return the scanner library; its functions raise `ScannerError`."""
    return _scanner_library(directory)


@lru_cache
def _scanner_library(folder: Path) -> c.CDLL:
    library = open_library(folder, "tapirscan", ("tapirscan_abi_version", ABI_VERSION))
    status_message = library.tapirscan_status_message
    status_message.restype = c.c_char_p

    def check(status: int, _: object, arguments: tuple[object, ...]) -> None:
        if status:
            detail = arguments[-1]  # The error buffer, in functions that have one.
            text = detail.value if isinstance(detail, c.Array) else b""
            raise ScannerError(status, (text or status_message(status)).decode())

    for name, arguments in _FUNCTIONS.items():
        function = getattr(library, name)
        function.argtypes = arguments
        function.errcheck = check
    return library


def copied(function: Callable[..., None], *position: object, length: int) -> bytes:
    """Return the `length` bytes that a native copy function writes."""
    buffer = c.create_string_buffer(length + 1)
    function(*position, buffer, len(buffer))
    return buffer.raw[:length]
