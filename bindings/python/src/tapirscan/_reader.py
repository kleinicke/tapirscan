"""Build results from a native result."""

from __future__ import annotations

import ctypes as c
import json
from contextlib import suppress
from typing import TYPE_CHECKING, cast, get_args

from . import _library as native
from ._content import read_content
from ._format_registry import FORMAT_BITS, BarcodeFormat
from ._results import (
    Barcode,
    Composite,
    ImageSize,
    InspectionResult,
    Mode,
    Point,
    StructuredAppend,
    UndecodedRegion,
)

if TYPE_CHECKING:
    Corners = tuple[Point, Point, Point, Point]

_ABSENT = 2**64 - 1
_FORMATS = {bit: BarcodeFormat(name) for name, bit in FORMAT_BITS.items()}
# The strings of a barcode, by their number in tapirscan_result_copy.
(
    _TEXT,
    _PAYLOAD_BYTES,
    _EAN_ADD_ON,
    _APPEND_ID,
    _CODABAR_START_STOP,
    _SYMBOLOGY_IDENTIFIER,
) = range(6)


def read_barcodes(library: c.CDLL, result: int) -> tuple[Barcode, ...]:
    """Return the barcodes of a native result."""
    count = c.c_uint64()
    library.tapirscan_result_count(result, c.byref(count))
    return tuple(_barcode(library, result, index) for index in range(count.value))


def read_inspection(library: c.CDLL, result: int, size: ImageSize) -> InspectionResult:
    """Return the barcodes, the unread places, the time and the engine's report."""
    info = native.ResultInfo()
    library.tapirscan_result_info(result, c.byref(info))
    regions = []
    for index in range(info.undecoded_count):
        region = native.Undecoded()
        library.tapirscan_result_undecoded(result, index, c.byref(region))
        name = _FORMATS.get(region.format)
        regions.append(UndecodedRegion(_corners(region.polygon), name))
    length = c.c_uint64()
    library.tapirscan_result_json_length(result, c.byref(length))
    report = native.copied(
        library.tapirscan_result_copy_json, result, length=length.value
    )
    return InspectionResult(
        read_barcodes(library, result),
        size,
        mode=get_args(Mode)[info.mode],
        elapsed_ms=info.elapsed_ms,
        undecoded=tuple(regions),
        diagnostics=json.loads(report),
    )


def _barcode(library: c.CDLL, result: int, index: int) -> Barcode:
    found = native.Barcode()
    library.tapirscan_result_barcode(result, index, c.byref(found))

    def data(field: int, length: int) -> bytes | None:
        if length == _ABSENT:
            return None
        copy = library.tapirscan_result_copy
        return native.copied(copy, result, index, field, length=length)

    def string(field: int, length: int) -> str | None:
        value = data(field, length)
        return None if value is None else value.decode()

    text = string(_TEXT, found.text_length) or ""
    form = _FORMATS[found.format]
    append = None
    if found.structured_append_count:
        parity = found.structured_append_parity
        append = StructuredAppend(
            found.structured_append_index,
            found.structured_append_count,
            string(_APPEND_ID, found.structured_append_id_length),
            None if parity < 0 else parity,
        )
    composite = None
    if found.composite_linear_format:
        composite = Composite(
            _FORMATS[found.composite_linear_format], found.composite_linear_length
        )
    identifier = None
    with suppress(native.ScannerError):  # Without a length field, none is an error.
        identifier = string(_SYMBOLOGY_IDENTIFIER, 3)
    return Barcode(
        text,
        form,
        polygon=_corners(found.polygon),
        payload_bytes=data(_PAYLOAD_BYTES, found.payload_bytes_length),
        content=read_content(library, text, found.format, gs1=found.gs1 > 0),
        gs1=_flag(found.gs1),
        ean_add_on=string(_EAN_ADD_ON, found.ean_add_on_length),
        structured_append=append,
        composite=composite,
        symbology_identifier=identifier,
        codabar_start_stop=(
            string(_CODABAR_START_STOP, 2) if form == "Codabar" else None
        ),
        reader_initialization=_flag(found.reader_initialization),
        support=found.support,
    )


def _flag(value: int) -> bool | None:
    return None if value < 0 else bool(value)


def _corners(points: c.Array[native.Point]) -> Corners:
    return cast("Corners", tuple(Point(point.x, point.y) for point in points))
