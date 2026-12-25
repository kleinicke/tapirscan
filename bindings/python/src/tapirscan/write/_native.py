"""The native writer: one call takes a request and returns its values and bytes."""

from __future__ import annotations

import ctypes as c
import json
from functools import cache
from typing import TYPE_CHECKING, Any

from tapirscan import _library

from ._registry import WRITE_ABI_VERSION

if TYPE_CHECKING:
    from ._registry import WriteErrorCode


class WriteError(ValueError):
    """The writer rejects a payload or an option."""

    __module__ = "tapirscan.write"  # What a traceback shows.

    def __init__(self, code: WriteErrorCode, message: str) -> None:
        """Keep the stable `code` beside the message."""
        super().__init__(code, message)
        self.code: WriteErrorCode = code
        """The cause, which is the same in every language."""
        self.message = message
        """What was rejected."""

    def __str__(self) -> str:
        """Return the message."""
        return self.message


@cache
def writer() -> c.CDLL:
    abi = ("tw_abi_version", WRITE_ABI_VERSION)
    library = _library.open_library(_library.directory, "tapirscan_write", abi)
    library.tw_run.argtypes = [c.c_char_p, c.c_size_t, c.c_char_p, c.c_size_t]
    library.tw_meta_ptr.restype = library.tw_data_ptr.restype = c.c_void_p
    library.tw_meta_len.restype = library.tw_data_len.restype = c.c_size_t
    return library


def run(lines: list[str], pixels: bytes = b"") -> tuple[dict[str, Any], bytes]:
    lib = writer()
    request = "\n".join(lines).encode()
    # Results live in thread-local storage, so each thread reads its own.
    status = lib.tw_run(request, len(request), pixels, len(pixels))
    meta = c.string_at(lib.tw_meta_ptr(), lib.tw_meta_len()).decode()
    if status:
        error = json.loads(meta)
        raise WriteError(error["code"], error["message"])
    data = c.string_at(lib.tw_data_ptr(), lib.tw_data_len())
    return json.loads(meta), data
