"""Format selections: names, enum members and groups, in any mix."""

from __future__ import annotations

from collections.abc import Iterable
from difflib import get_close_matches
from typing import TypeAlias, cast

from ._format_registry import (
    FORMAT_BITS,
    FORMAT_GROUPS,
    BarcodeFormat,
    FormatGroup,
    FormatName,
)

FormatSelection: TypeAlias = (
    FormatName
    | BarcodeFormat
    | FormatGroup
    | Iterable[FormatName | BarcodeFormat | FormatGroup]
)
"""A format, a group such as `"1D"`, or any iterable of them."""


def resolve_formats(formats: FormatSelection | None) -> tuple[BarcodeFormat, ...]:
    """Expand names and groups into formats, without repeats."""
    if formats is None:
        return FORMAT_GROUPS["common"]
    names = [formats] if isinstance(formats, str) else formats
    if not isinstance(names, Iterable):
        msg = f"formats must be a name or an iterable of names, not {formats!r}"
        raise TypeError(msg)
    chosen: list[BarcodeFormat] = []
    for name in names:
        if name in FORMAT_GROUPS:
            chosen += FORMAT_GROUPS[cast("FormatGroup", name)]
        elif name in FORMAT_BITS:
            chosen.append(BarcodeFormat(name))
        else:
            msg = f"Unknown barcode format {name!r}.{suggestion(str(name))}"
            raise ValueError(msg)
    if not chosen:
        msg = "formats is empty: choose at least one, or None for the common ones"
        raise ValueError(msg)
    return tuple(dict.fromkeys(chosen))


def format_mask(formats: Iterable[BarcodeFormat]) -> int:
    """Return the native bits of the formats."""
    return sum(FORMAT_BITS[name] for name in formats)


def plain_name(name: str) -> str:
    """Return a name without case and separators, so that "QR_Code" is "qrcode"."""
    return "".join(char for char in name.lower() if char.isalnum())


def known_names() -> dict[str, str]:
    """Return every format and group by its plain name."""
    return {plain_name(name): str(name) for name in (*FORMAT_BITS, *FORMAT_GROUPS)}


# Names that the search for a close one would miss: groups that this version no longer
# has, and what formats are called elsewhere.
OTHER_NAMES = {
    "common1d": 'Use ["retail", "Code128", "Code39", "ITF"].',
    "linear": "Use '1D'.",
    "matrix": "Use '2D'.",
    "gs1": 'Use ["extended", "GS1Composite"]; they read codes without GS1 data too.',
    "pharmacy": "Use 'PZN' for Germany or 'Code32' for Italy.",
    "pharmazentralnummer": "Did you mean 'PZN'?",
    "italianpharmacode": "Did you mean 'Code32'?",
    "aic": "Did you mean 'Code32'?",
    "code39fullascii": "Did you mean 'Code39Extended'?",
}


def suggestion(name: str, names: Iterable[str] | None = None) -> str:
    """Return " Did you mean ...?" for a misspelled name, or ""."""
    known = {plain_name(n): str(n) for n in names} if names else known_names()
    plain = plain_name(name)
    if not names and plain in OTHER_NAMES:
        return f" {OTHER_NAMES[plain]}"
    close = [plain] if plain in known else get_close_matches(plain, known)
    if not close and plain:  # An abbreviation, such as "QR".
        close = [key for key in known if key.startswith(plain)][:3]
    names = " or ".join(repr(known[key]) for key in close)
    return f" Did you mean {names}?" if names else ""
