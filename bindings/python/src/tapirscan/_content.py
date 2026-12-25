"""Structured content of decoded text: GS1, URLs, Wi-Fi, contacts, payments and IDs."""

from __future__ import annotations

import ctypes as c
from collections.abc import Iterator, Mapping
from dataclasses import dataclass
from typing import TYPE_CHECKING

from . import _library as native
from ._content_registry import CONTENT_KINDS, ContentKind
from ._format_registry import FORMAT_BITS

if TYPE_CHECKING:
    from ._results import Barcode


@dataclass(frozen=True, slots=True)
class Content(Mapping[str, str]):  # noqa: PLW1641 - the dataclass adds __hash__.
    """The fields of a structured text, a mapping from name to value.

    A name that occurs more than once stands for its first value; `get_all` and
    `fields` have the others. The names are data, such as `"givenName"`, and the same in
    every language: [docs/CONTENT.md](../../docs/CONTENT.md) lists them for each kind.

    Example:
        >>> content = parse_content("WIFI:T:WPA;S:Cafe;P:secret;;")
        >>> content.kind, content["ssid"], content.get("hidden")
        ('WiFi', 'Cafe', None)

    """

    kind: ContentKind
    """What the text is, such as `"GS1"` or `"WiFi"`."""
    fields: tuple[tuple[str, str], ...]
    """Every name and value in the order of the text; never empty."""

    def get_all(self, name: str) -> list[str]:
        """Return every value of a name, in the order of the text."""
        return [value for key, value in self.fields if key == name]

    def __eq__(self, other: object) -> bool:
        """Compare a `Content` by kind and fields, and other mappings like a dict."""
        if isinstance(other, Content):
            return (self.kind, self.fields) == (other.kind, other.fields)
        return Mapping.__eq__(self, other)

    def __getitem__(self, name: str) -> str:
        """Return the first value of a name."""
        for key, value in self.fields:
            if key == name:
                return value
        raise KeyError(name)

    def __iter__(self) -> Iterator[str]:
        """Iterate over the names."""
        return iter(dict(self.fields))

    def __len__(self) -> int:
        """Return the number of names."""
        return len(dict(self.fields))


def parse_content(source: str | Barcode, *, gs1: bool | None = None) -> Content | None:
    """Find the fields of a structured text, as `scan` does for `Barcode.content`.

    Args:
        source: A text, or a barcode, whose format settles what a text alone leaves
            open, such as whether 14 digits are a GTIN or a Leitcode.
        gs1: Whether the text is a GS1 element string with GS (0x1D) as separator.
            None takes it from the barcode; for a text it means no.

    Returns:
        The content, or None for a text without a known structure.

    Example:
        >>> parse_content("https://example.com").kind
        'URL'

    """
    if isinstance(source, str):
        return read_content(native.scanner_library(), source, 0, gs1=bool(gs1))
    if not hasattr(source, "format"):
        msg = f"Expected a text or a Barcode, not a {type(source).__name__}"
        raise TypeError(msg)
    return read_content(
        native.scanner_library(),
        source.text,
        FORMAT_BITS[source.format],
        gs1=bool(source.gs1 if gs1 is None else gs1),
    )


def read_content(
    library: c.CDLL, text: str, format_bit: int, *, gs1: bool
) -> Content | None:
    """Parse a text with an open library; the format bit 0 stands for no format."""
    data = text.encode()
    handle = c.c_uint64()
    error = c.create_string_buffer(native.ERROR_SIZE)
    arguments = (data, len(data), gs1, c.byref(handle), error)
    if format_bit:
        library.tapirscan_parse_barcode_content(format_bit, *arguments)
    else:
        library.tapirscan_parse_content(*arguments)
    if not handle:
        return None
    try:
        info = native.ContentInfo()
        library.tapirscan_content_info(handle, c.byref(info))
        fields = tuple(
            _field(library, handle, index) for index in range(info.field_count)
        )
    finally:
        library.tapirscan_content_destroy(handle)
    # "WIFI:S:;;" has a kind but no fields; a content is never empty, so never false.
    return Content(CONTENT_KINDS[info.kind], fields) if fields else None


def _field(library: c.CDLL, handle: c.c_uint64, index: int) -> tuple[str, str]:
    lengths = native.ContentField()
    library.tapirscan_content_field(handle, index, c.byref(lengths))
    copy = library.tapirscan_content_copy
    name = native.copied(copy, handle, index, 0, length=lengths.name_length)
    value = native.copied(copy, handle, index, 1, length=lengths.value_length)
    return name.decode(), value.decode()
