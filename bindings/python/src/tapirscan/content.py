"""Structured content of decoded text: GS1, URLs, Wi-Fi, contacts, payments and IDs."""

from __future__ import annotations

import ctypes as c
from dataclasses import dataclass
from functools import lru_cache
from typing import TYPE_CHECKING, NamedTuple

from ._content_registry import CONTENT_KINDS, ContentKind
from ._format_registry import FORMAT_BITS
from ._library import Signatures, bind, check, library_path, load

if TYPE_CHECKING:
    import os
    from collections.abc import Iterator
    from pathlib import Path

    from .results import Barcode


class ContentField(NamedTuple):
    """One named value; names repeat where the payload repeats them."""

    name: str
    """Field name; names repeat where the payload repeats them."""
    value: str
    """Field value."""


@dataclass(frozen=True)
class Content:
    """Structured content of decoded text, with fields in payload order."""

    kind: ContentKind
    """Kind of structured content, such as `"GS1"`."""
    fields: tuple[ContentField, ...]
    """Fields in payload order."""

    def get(self, name: str) -> str | None:
        """Return the first value of a field, or None."""
        return next((f.value for f in self.fields if f.name == name), None)

    def get_all(self, name: str) -> list[str]:
        """Return every value of a field in payload order."""
        return [f.value for f in self.fields if f.name == name]

    def __iter__(self) -> Iterator[ContentField]:
        """Iterate over the fields."""
        return iter(self.fields)


class _ContentSummary(c.Structure):
    _fields_ = [
        ("struct_size", c.c_uint32),
        ("kind", c.c_uint32),
        ("field_count", c.c_uint64),
    ]


class _ContentLengths(c.Structure):
    _fields_ = [
        ("struct_size", c.c_uint32),
        ("reserved", c.c_uint32),
        ("name_length", c.c_uint64),
        ("value_length", c.c_uint64),
    ]


# Shared with Scanner, which binds them on its own library handle.
CONTENT_SIGNATURES: Signatures = {
    "tapirscan_parse_content": (
        [c.c_char_p, c.c_uint64, c.c_int32, c.POINTER(c.c_uint64), c.c_void_p],
        c.c_int32,
    ),
    "tapirscan_parse_barcode_content": (
        [
            c.c_uint64,
            c.c_char_p,
            c.c_uint64,
            c.c_int32,
            c.POINTER(c.c_uint64),
            c.c_void_p,
        ],
        c.c_int32,
    ),
    "tapirscan_content_info": (
        [c.c_uint64, c.POINTER(_ContentSummary)],
        c.c_int32,
    ),
    "tapirscan_content_field": (
        [c.c_uint64, c.c_uint64, c.POINTER(_ContentLengths)],
        c.c_int32,
    ),
    "tapirscan_content_copy": (
        [c.c_uint64, c.c_uint64, c.c_uint32, c.c_void_p, c.c_uint64],
        c.c_int32,
    ),
    "tapirscan_content_destroy": ([c.c_uint64], c.c_int32),
}


@lru_cache(maxsize=4)
def _library(path: Path) -> c.CDLL:
    lib = load(path)
    bind(lib, CONTENT_SIGNATURES)
    return lib


def parse_content(
    source: str | Barcode,
    *,
    gs1: bool | None = None,
    library_dir: str | os.PathLike[str] | None = None,
) -> Content | None:
    """Recognize the structure of decoded text, or of a barcode.

    `gs1=True` parses the text as a GS1 element string with GS (0x1D)
    separators; for a barcode it defaults to the barcode's GS1 flag. A
    barcode's format settles text that is ambiguous alone, such as an ITF-14
    GTIN or a Deutsche Post Leitcode. Returns None for text without
    recognized structure.
    """
    format_bit = 0
    if isinstance(source, str):
        text = source
    else:
        text = source.text
        format_bit = FORMAT_BITS.get(source.format, 0)
        if gs1 is None:
            gs1 = source.gs1
    lib = _library(library_path(library_dir))
    return _parse(lib, text, gs1=bool(gs1), format_bit=format_bit)


def _parse(lib: c.CDLL, text: str, *, gs1: bool, format_bit: int = 0) -> Content | None:
    """Parse text with a library that has `CONTENT_SIGNATURES` bound.

    `format_bit` is the read's format bit, or 0 for text alone.
    """
    data = text.encode()
    handle = c.c_uint64(0)
    error = c.create_string_buffer(512)
    flag = 1 if gs1 else 0
    status = (
        lib.tapirscan_parse_barcode_content(
            format_bit, data, len(data), flag, c.byref(handle), error
        )
        if format_bit
        else lib.tapirscan_parse_content(data, len(data), flag, c.byref(handle), error)
    )
    check(lib, status, error.value.decode())
    if not handle.value:
        return None
    try:
        summary = _ContentSummary(c.sizeof(_ContentSummary))
        check(lib, lib.tapirscan_content_info(handle, c.byref(summary)))
        fields = []
        for index in range(summary.field_count):
            lengths = _ContentLengths(c.sizeof(_ContentLengths))
            check(lib, lib.tapirscan_content_field(handle, index, c.byref(lengths)))
            parts = []
            for part, length in enumerate((lengths.name_length, lengths.value_length)):
                buffer = c.create_string_buffer(length + 1)
                check(
                    lib,
                    lib.tapirscan_content_copy(handle, index, part, buffer, length + 1),
                )
                parts.append(buffer.raw[:length].decode())
            fields.append(ContentField(*parts))
        return Content(CONTENT_KINDS[summary.kind], tuple(fields))
    finally:
        lib.tapirscan_content_destroy(handle)
