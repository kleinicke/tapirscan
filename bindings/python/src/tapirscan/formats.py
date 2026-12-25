"""Format names, presets and validation of format selections."""

from collections.abc import Sequence
from typing import Literal, TypeAlias, cast

from ._format_registry import (
    FORMAT_BITS,
    BarcodeFormat,
    Format,
    common_formats,
    common_linear_formats,
    gs1_formats,
    linear_formats,
    matrix_formats,
    retail_formats,
)

__all__ = [
    "FORMAT_BITS",
    "BarcodeFormat",
    "Format",
    "FormatSelection",
    "common_formats",
    "common_linear_formats",
    "format_mask",
    "gs1_formats",
    "linear_formats",
    "matrix_formats",
    "resolve_formats",
    "retail_formats",
]

FormatSelection: TypeAlias = (
    Format
    | BarcodeFormat
    | Sequence[Format | BarcodeFormat]
    | Literal["retail", "common1D", "common", "1D", "2D", "gs1", "all"]
)


def resolve_formats(formats: FormatSelection | None) -> tuple[Format, ...]:
    """Expand public presets and validate a nonempty explicit format selection."""
    if formats is None:
        return common_formats
    if isinstance(formats, BarcodeFormat):
        return (formats.value,)
    if isinstance(formats, str):
        if formats in FORMAT_BITS:
            return (cast("Format", formats),)
        presets = {
            "retail": retail_formats,
            "common1D": common_linear_formats,
            "common": common_formats,
            "1D": linear_formats,
            "2D": matrix_formats,
            "gs1": gs1_formats,
            "all": (*linear_formats, *matrix_formats),
        }
        if formats not in presets:
            msg = f"Unknown format preset: {formats}"
            raise ValueError(msg)
        return presets[formats]
    if not isinstance(formats, Sequence) or not formats:
        msg = "Choose at least one barcode format"
        raise ValueError(msg)
    for name in formats:
        if not isinstance(name, str) or name not in FORMAT_BITS:
            msg = f"Unsupported barcode format: {name}"
            raise ValueError(msg)
    # str() turns enum members into their names.
    names = tuple(dict.fromkeys(str(n) for n in formats))
    return cast("tuple[Format, ...]", names)


def format_mask(formats: FormatSelection | None) -> int:
    """Validate formats before native code is called."""
    mask = 0
    for name in resolve_formats(formats):
        mask |= FORMAT_BITS[name]
    return mask
