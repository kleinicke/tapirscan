"""Read barcodes from images.

`scan` reads one image, `scan_many` many of them on all CPUs, and a `Scanner` keeps
options. `tapirscan.write` makes barcodes, and the command `tapirscan` reads files.
"""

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

__version__ = "1.8.1"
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
