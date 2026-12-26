"""Immutable results of a scan."""

from __future__ import annotations

from collections.abc import Iterator, Sequence
from dataclasses import dataclass, field, fields, is_dataclass
from math import ceil, floor
from typing import (
    TYPE_CHECKING,
    Any,
    Literal,
    NamedTuple,
    TypeAlias,
    cast,
    overload,
)

# Needed at runtime too: typing.get_type_hints() and Pydantic resolve the fields.
from ._content import Content
from ._format_registry import BarcodeFormat

Mode: TypeAlias = Literal["low", "medium", "high"]
"""The effort of a scan."""
EanAddOnPolicy: TypeAlias = Literal["ignore", "read", "require"]
"""What to do with the small code of 2 or 5 digits beside an EAN or UPC."""
ColorOrder: TypeAlias = Literal["RGB", "BGR"]
"""The channel order of an array."""

_LONGEST_TEXT = 60


class Point(NamedTuple):
    """A position in pixels."""

    x: float
    """Distance from the left edge of the image."""
    y: float
    """Distance from the top edge of the image."""


class ImageSize(NamedTuple):
    """The size of an image in pixels."""

    width: int
    """Width in pixels."""
    height: int
    """Height in pixels."""


class Rect(NamedTuple):
    """An upright rectangle in whole pixels.

    Pillow's `crop` takes its `box`: `image.crop(barcode.rect.box)`.
    """

    left: int
    """First column, never below 0."""
    top: int
    """First row, never below 0."""
    width: int
    """Number of columns."""
    height: int
    """Number of rows."""

    @property
    def right(self) -> int:
        """First column to the right of the rectangle."""
        return self.left + self.width

    @property
    def bottom(self) -> int:
        """First row below the rectangle."""
        return self.top + self.height

    @property
    def box(self) -> tuple[int, int, int, int]:
        """The four edges as `(left, top, right, bottom)`."""
        return self.left, self.top, self.right, self.bottom


@dataclass(frozen=True, slots=True)
class StructuredAppend:
    """The place of a symbol in a message that is split over several symbols."""

    index: int
    """Position in the sequence, counted from 1."""
    count: int
    """Number of symbols in the sequence."""
    id: str | None = None
    """Identifier of the sequence, if the symbol has one."""
    parity: int | None = None
    """Parity of the whole message, if the symbol has one."""


@dataclass(frozen=True, slots=True)
class Composite:
    """The parts of a GS1 Composite read.

    `Barcode.text` starts with the element string of the linear symbol; that of the 2D
    component follows.
    """

    linear_format: BarcodeFormat
    """Format of the linear symbol."""
    linear_length: int
    """Characters of `Barcode.text` that belong to the linear symbol."""


def _rect(polygon: tuple[Point, ...]) -> Rect:
    """Return the upright rectangle around the corners, cut at the left and top edge."""
    # In array[top:bottom, left:right], a negative index counts from the other end.
    left = max(0, floor(min(x for x, _ in polygon)))
    top = max(0, floor(min(y for _, y in polygon)))
    right = max(left, ceil(max(x for x, _ in polygon)))
    bottom = max(top, ceil(max(y for _, y in polygon)))
    return Rect(left, top, right - left, bottom - top)


def _center(polygon: tuple[Point, ...]) -> Point:
    """Return the mean of the corners."""
    return Point(
        sum(x for x, _ in polygon) / len(polygon),
        sum(y for _, y in polygon) / len(polygon),
    )


@dataclass(frozen=True, slots=True, repr=False, kw_only=True)
class Barcode:
    """One barcode that was read."""

    text: str = field(kw_only=False)
    """Decoded text."""
    format: BarcodeFormat = field(kw_only=False)
    """Format, which equals its name: `barcode.format == "QRCode"`."""
    polygon: tuple[Point, Point, Point, Point]
    """The corners, in pixels of the scanned image; they can lie just outside it."""
    payload_bytes: bytes | None = None
    """The data bytes that `text` was made from, if the format's reader keeps them."""
    content: Content | None = None
    """The fields of a structured text such as a Wi-Fi login or GS1 data."""
    gs1: bool = False
    """Whether the symbol marks its data as GS1."""
    ean_add_on: str | None = None
    """Digits of the add-on symbol, with `ean_add_on_policy="read"` or `"require"`."""
    structured_append: StructuredAppend | None = None
    """The place in a message that is split over several symbols."""
    composite: Composite | None = None
    """The parts of a GS1 Composite read."""
    symbology_identifier: str | None = None
    """ISO/IEC 15424 identifier ("AIM identifier") such as `"]C1"`, which tells a
    receiver of `text` its symbology and whether it is GS1 data; None for formats
    without a code of their own. `"]E0"` needs 13 digits, also for UPC-A and UPC-E."""
    codabar_start_stop: str | None = None
    """Start and stop character of a Codabar symbol, such as `"AB"`; not in `text`."""
    reader_initialization: bool = False
    """Whether the symbol is meant to program a reader."""
    support: int = 0
    """Evidence for the read, by which a result is sorted. It is no probability, and
    formats count it differently."""

    @property
    def rect(self) -> Rect:
        """The upright rectangle around the corners, cut at the left and top edge."""
        return _rect(self.polygon)

    @property
    def center(self) -> Point:
        """The mean of the corners."""
        return _center(self.polygon)

    def __repr__(self) -> str:
        """Return the text, format, place and kind of content."""
        text = self.text
        if len(text) > _LONGEST_TEXT:
            text = text[:_LONGEST_TEXT] + "…"
        content = f", content={self.content.kind}" if self.content else ""
        return f"Barcode({text!r}, {self.format}, rect={tuple(self.rect)}{content})"

    def as_dict(self) -> dict[str, Any]:
        """Return every field and `rect` as values for JSON; bytes become integers."""
        return cast("dict[str, Any]", _plain(self))


@dataclass(frozen=True, slots=True, repr=False)
class ScanResult(Sequence[Barcode]):
    """The barcodes of one image, a sequence that is empty if none was read.

    Barcodes with more `support` come first.

    Example:
        >>> result = tapirscan.scan("ticket.png")
        >>> if result:
        ...     print(len(result), result[0].text)
        >>> [ticket] = result  # Exactly one barcode, otherwise a ValueError.

    """

    barcodes: tuple[Barcode, ...]
    """The barcodes as a tuple."""
    image_size: ImageSize
    """Size of the scanned image; of a file, after it was turned upright."""

    @property
    def values(self) -> list[str]:
        """The text of every barcode."""
        return [barcode.text for barcode in self.barcodes]

    def as_dict(self) -> dict[str, Any]:
        """Return `values` and the fields as values for JSON, without `diagnostics`.

        See `Barcode.as_dict`.
        """
        return {"values": self.values, **cast("dict[str, Any]", _plain(self))}

    def __len__(self) -> int:
        """Return the number of barcodes."""
        return len(self.barcodes)

    def __iter__(self) -> Iterator[Barcode]:
        """Iterate over the barcodes."""
        return iter(self.barcodes)

    @overload
    def __getitem__(self, index: int) -> Barcode: ...
    @overload
    def __getitem__(self, index: slice) -> tuple[Barcode, ...]: ...
    def __getitem__(self, index: int | slice) -> Barcode | tuple[Barcode, ...]:
        """Return one barcode, or a tuple for a slice."""
        return self.barcodes[index]

    if not TYPE_CHECKING:  # A type checker reports these names itself.

        def __getattr__(self, name: str) -> object:
            """Say what replaced an attribute of 1.8.1."""
            now = {
                "best": "result[0] if result else None",
                "image": "result.image_size",
            }.get(name)
            hint = f"; use `{now}`" if now else ""
            msg = f"{type(self).__name__!r} object has no attribute {name!r}{hint}"
            raise AttributeError(msg, name=name, obj=self)

    def __repr__(self) -> str:
        """Return one line for each barcode."""
        name = type(self).__name__
        if len(self) <= 1:
            return f"{name}({list(self)})"
        return f"{name}([\n" + "".join(f"  {barcode!r},\n" for barcode in self) + "])"


@dataclass(frozen=True, slots=True)
class UndecodedRegion:
    """A place that looks like a barcode but could not be read."""

    polygon: tuple[Point, Point, Point, Point]
    """The corners, in pixels of the scanned image."""
    format: BarcodeFormat | None
    """The likely format, or None."""

    @property
    def rect(self) -> Rect:
        """The upright rectangle around the corners, cut at the left and top edge."""
        return _rect(self.polygon)

    @property
    def center(self) -> Point:
        """The mean of the corners."""
        return _center(self.polygon)


@dataclass(frozen=True, slots=True, repr=False)
class InspectionResult(ScanResult):
    """A scan result with its time, the places that were not read, and diagnostics."""

    mode: Mode
    """Effort of the scan."""
    elapsed_ms: float
    """Time of the native scan in milliseconds, without the image conversion."""
    undecoded: tuple[UndecodedRegion, ...]
    """Places that look like barcodes but could not be read."""
    diagnostics: dict[str, Any] = field(compare=False)
    """The engine's own report. Its content can change in every release."""


def _plain(value: object) -> object:
    """Return a value of a result as dicts, lists, strings and numbers."""
    if isinstance(value, Content):
        named = [{"name": name, "value": text} for name, text in value.fields]
        return {"kind": value.kind, "fields": named}
    if isinstance(value, (Rect, ImageSize)):
        return value._asdict()
    if isinstance(value, (tuple, bytes)):
        return [_plain(item) for item in value]
    if isinstance(value, BarcodeFormat):
        return str(value)
    if not is_dataclass(value):
        return value
    names = [f.name for f in fields(value) if f.name != "diagnostics"]
    plain = {name: _plain(getattr(value, name)) for name in names}
    if isinstance(value, (Barcode, UndecodedRegion)):
        plain["rect"] = _plain(value.rect)
    return plain
