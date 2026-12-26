"""Read barcodes from images.

`scan` reads one image, `scan_many` many of them on all CPUs, and a `Scanner` keeps
options. `tapirscan.write` makes barcodes, and the command `tapirscan` reads files.
"""

import sys as _sys
import typing as _typing
from importlib import import_module as _import_module

from ._content import Content, parse_content
from ._content_registry import ContentKind
from ._format_registry import FORMAT_GROUPS, BarcodeFormat, FormatGroup, FormatName
from ._formats import FormatSelection
from ._inputs import ImageError, ImageInput, PixelImage
from ._library import ScannerError
from ._results import (
    Barcode,
    ColorOrder,
    Composite,
    EanAddOnPolicy,
    ImageSize,
    InspectionResult,
    Mode,
    Point,
    Rect,
    ScanResult,
    StructuredAppend,
    UndecodedRegion,
)
from ._scanner import Scanner, scan, scan_first, scan_many

__version__ = "2.0.0"
"""The version of the package."""

__all__ = [
    "FORMAT_GROUPS",
    "Barcode",
    "BarcodeFormat",
    "ColorOrder",
    "Composite",
    "Content",
    "ContentKind",
    "EanAddOnPolicy",
    "FormatGroup",
    "FormatName",
    "FormatSelection",
    "ImageError",
    "ImageInput",
    "ImageSize",
    "InspectionResult",
    "Mode",
    "PixelImage",
    "Point",
    "Rect",
    "ScanResult",
    "Scanner",
    "ScannerError",
    "StructuredAppend",
    "UndecodedRegion",
    "__version__",
    "parse_content",
    "scan",
    "scan_first",
    "scan_many",
]

if _typing.TYPE_CHECKING:
    from . import write as write
else:  # A type checker reports these names itself.

    def __getattr__(name: str) -> object:
        """Load `write` at its first use, and say what replaced a name of 1.8.1."""
        if name == "write":
            return _import_module("tapirscan.write")
        now = {
            "Format": "tapirscan.BarcodeFormat",
            "inspect": "tapirscan.Scanner().inspect(image)",
            "retail_formats": 'tapirscan.FORMAT_GROUPS["retail"]',
            "common_linear_formats": '["retail", "Code128", "Code39", "ITF"]',
            "common_formats": 'tapirscan.FORMAT_GROUPS["common"]',
            "linear_formats": 'tapirscan.FORMAT_GROUPS["1D"]',
            "matrix_formats": 'tapirscan.FORMAT_GROUPS["2D"]',
            "ScanSession": "a set of (barcode.format, barcode.text)",
        }.get(name)
        hint = f"; use `{now}`" if now else ""
        msg = f"module 'tapirscan' has no attribute {name!r}{hint}"
        raise AttributeError(msg, name=name, obj=_sys.modules[__name__])
