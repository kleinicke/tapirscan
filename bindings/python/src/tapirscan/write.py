"""Barcode generation and synthetic test images (preview API).

The writer is a separate native library (``libtapirscan_write``) next to the
scanner's; importing this module never loads the scanner. Names and options
may still change between minor releases. Every rejected payload or option
raises `WriteError`, whose ``code`` is one of `WriteErrorCode`.

>>> from tapirscan.write import svg, image, scene, Code
>>> svg("QRCode", "https://example.com")  # doctest: +SKIP
>>> img = image("EAN13", "400638133393", module_size=3)  # doctest: +SKIP
>>> s = scene(640, 480, [Code("QRCode", "hi", at=(320, 240))])  # doctest: +SKIP
"""

from __future__ import annotations

import ctypes as c
import json
import math
import os
import re
import sys
import threading
from collections.abc import Mapping
from dataclasses import dataclass, field, fields
from numbers import Integral, Real
from pathlib import Path
from typing import TYPE_CHECKING, Any, Literal, TypedDict, cast

from typing_extensions import NotRequired, Unpack

from . import _write_payload as payload
from ._write_registry import (
    WRITE_ABI_VERSION,
    WRITE_FORMATS,
    WriteErrorCode,
    WriteFormat,
)

if TYPE_CHECKING:
    from collections.abc import Callable, Sequence

    from .formats import BarcodeFormat
    from .inputs import PixelImage


class WriteError(ValueError):
    """A payload or option the writer rejects, from the library or this binding."""

    def __init__(self, code: WriteErrorCode, message: str) -> None:
        """Keep the stable `code` beside the message."""
        super().__init__(message)
        self.code: WriteErrorCode = code
        """Stable error code shared with JavaScript."""


def _invalid(message: str) -> WriteError:
    """Binding-side checks report the same code as the library's."""
    return WriteError("invalid_option", message)


Payload = str | bytes | bytearray | memoryview
ModuleShape = Literal["square", "rounded", "dots"]
"""Data module shape of a QR Code; ``"square"`` is the plain code."""
EyeShape = Literal["square", "rounded", "circle"]
"""Finder pattern (eye) shape of a QR Code."""
QuietZone = int | tuple[int, int, int, int]
Padding = int | tuple[int, int, int, int]
# Application variant of a base format (case-insensitive; "NVE18" = "SSCC18").
# The symbol keeps the base format: ITF14, Leitcode, Identcode over ITF; LOGMARS,
# VIN over Code39; UPUS10, DPD, SSCC18, EAN14 over Code128; HIBC over Code39,
# Code128, DataMatrix, QRCode, PDF417, MicroPDF417, Aztec; UPNQR, SwissQR, EPCQR
# over QRCode; Mailmark2D over DataMatrix; Truncated, Stacked, StackedOmni over
# DataBar; Rune over Aztec.
Variant = Literal[
    "ITF14",
    "Leitcode",
    "Identcode",
    "LOGMARS",
    "VIN",
    "UPUS10",
    "HIBC",
    "DPD",
    "SSCC18",
    "EAN14",
    "UPNQR",
    "SwissQR",
    "EPCQR",
    "Mailmark2D",
    "Truncated",
    "Stacked",
    "StackedOmni",
    "Rune",
]


DamageKind = Literal[
    "mixed", "scratches", "scuffs", "voids", "blots", "dropout", "tears", "cells"
]
"""What print damage looks like; ``"mixed"`` (default) is a worn label with
rare tears, ``"cells"`` flips independent module cells."""
OccluderKind = Literal["sticker", "tape", "finger", "dirt"]
"""What covers a code."""


class SymbolOptions(TypedDict, total=False):
    """Encoder options.

    Ranges, and for ``ecc``, ``rows`` and ``columns`` the unit, depend on the
    format; an option the format (or variant) does not use raises
    `WriteError` instead of being ignored.

    ``ecc``: QR 0-3 (L, M, Q, H), Micro QR 0-2, rMQR 1 (M) or 3 (H), PDF417 0-8,
    Aztec minimum check-word percentage, Han Xin 1-4. ``version``: QR 1-40,
    Micro QR 1-4, Han Xin 1-84. ``layers``: Aztec 1-4 compact, 1-32 full.
    ``rows``/``columns``: PDF417 3-90 x 1-30 and MicroPDF417 4-44 x 1-4 codewords,
    Data Matrix and rMQR in modules; ``columns`` is also DotCode width in dots
    and DataBar Expanded segments per row. ``mask``: QR 0-7, Micro QR 0-3,
    Han Xin 0-3, DotCode 0-7. ``mode``: MaxiCode 2-6. ``check_digits``: Code 39,
    ITF, Codabar, Industrial/IATA/Matrix/Datalogic 2 of 5 take 0 or 1,
    Code 11 0-2.
    ``structured_append``: (index from 1, count, file id); the id is the QR
    parity 0-255 or the Data Matrix/PDF417/Aztec file id, 0 for MaxiCode and
    DotCode.
    """

    ecc: int
    """Error correction: QR 0-3 (L-H), Micro QR 0-2, rMQR 1 (M) or 3 (H), PDF417 0-8,
    Aztec minimum check-word percentage, Han Xin 1-4."""
    version: int
    """QR 1-40, Micro QR 1-4, Han Xin 1-84."""
    layers: int
    """Aztec: 1-4 layers compact, 1-32 full."""
    rows: int
    """PDF417 3-90 and MicroPDF417 4-44 codewords; Data Matrix and rMQR in modules."""
    columns: int
    """PDF417 1-30 and MicroPDF417 1-4 codewords; Data Matrix and rMQR in modules;
    DotCode width in dots; DataBar Expanded segments per row."""
    mask: int
    """QR 0-7, Micro QR 0-3, Han Xin 0-3, DotCode 0-7."""
    eci: int
    """ECI value; QR, rMQR, Data Matrix, PDF417, MicroPDF417, Aztec, MaxiCode,
    Han Xin and DotCode."""
    gs1: bool
    """Encode as GS1: Code 128, QR, rMQR, Data Matrix, Aztec, DotCode."""
    gs1_strict: bool
    """With `gs1`: also check application identifier lengths, dates and check digits."""
    shape: Literal["auto", "square", "rectangular"]
    """Data Matrix: `"auto"`, `"square"` or `"rectangular"`."""
    dmre: bool
    """Data Matrix: allow the rectangular DMRE sizes."""
    compact: bool
    """Aztec: compact form (1-4 layers) instead of full range."""
    mode: int
    """MaxiCode mode, 2-6."""
    check_digits: int
    """Check digits: 0 or 1 for Code 39, ITF, Codabar and the 2 of 5 formats;
    0-2 for Code 11 (default 2)."""
    add_on: str
    """EAN/UPC supplement; EAN-13, UPC-A, EAN-8, UPC-E."""
    reader_init: bool
    """Reader-initialization flag; Code 128, Data Matrix, PDF417, Aztec, MaxiCode,
    DotCode."""
    structured_append: tuple[int, int, int]
    """Multipart position `(index from 1, count, file id)`; the id is the QR parity
    0-255 or the Data Matrix/PDF417/Aztec file id, 0 for MaxiCode and DotCode."""
    primary: str
    """MaxiCode primary message."""
    multibyte: bool
    """Read the payload as Shift JIS (QR, Micro QR, rMQR) or GB 18030 (Han Xin)."""
    composite: str
    """GS1 Composite 2D component; EAN/UPC, every DataBar and GS1-128."""
    composite_type: int
    """GS1-128 Composite type: 1 = CC-A, 2 = CC-B, 3 = CC-C."""
    variant: Variant
    """Application variant of the base format."""
    bearer: int
    """ITF bearer box width in modules (ITF-14: 5)."""


class RenderOptions(SymbolOptions, total=False):
    """Encoder options plus drawing: colors are hex ``RRGGBB`` or ``RRGGBBAA``.

    Gray images use the luma of the color and ignore alpha.
    """

    module_size: float
    """Pixels per module, above 0 (default 4); fractional sizes are anti-aliased."""
    module_mm: float
    """Physical size of a module in millimetres; needs ``dpi`` and gives a module
    of ``module_mm / 25.4 * dpi`` pixels. An error together with ``module_size``,
    ``width`` or ``height``. The SVG then also gets its physical width and height
    in millimetres (the ``viewBox`` stays in pixels)."""
    dpi: float
    """Pixels per inch for ``module_mm``; an error without it."""
    width: int
    """Exact width in pixels of the final image, after ``rotate``. With only one
    of ``width`` and ``height`` the other follows the symbol's aspect ratio. With
    both, a linear code at a quarter-turn rotation gets the module size from
    ``width`` and bars that fill the remaining height (less text and guard bar
    extension); any other symbol or angle is drawn as large as fits with square
    modules and centred, and the rest of the image is ``background``. ``padding``
    counts towards it. An error together with ``module_size``, ``module_mm`` or
    ``bar_height``, and when the module size would be under 1 pixel (turn a
    tall, narrow request with ``rotate``)."""
    height: int
    """Exact height in pixels of the final image; see ``width``."""
    snap: bool
    """With ``width`` or ``height``: use a whole number of pixels per module
    (rounded down, from 1)."""
    padding: Padding
    """Pixels of background colour around the finished image, one whole number or
    ``(left, right, top, bottom)``: outside the quiet zone, which is in modules,
    and after ``rotate``, so left is the left of the image. ``width`` and
    ``height`` include it."""
    quiet_zone: QuietZone
    """Quiet zone in modules, one whole number or `(left, right, top, bottom)`."""
    bar_height: float
    """Bar height in modules for linear codes."""
    human_readable: bool
    """Draw `EncodedSymbol.printed`: the retail layout for EAN, UPC and their
    add-ons, one line below the bars for other linear codes. Other symbols have
    none. The quiet zone grows to hold the text."""
    guard_bars: bool | None
    """Longer guard bars on EAN and UPC codes; unset means on."""
    asterisks: bool
    """Print Code 39 (and Code 32) text between its start and stop asterisks."""
    rotate: float
    """Clockwise degrees; the canvas grows to fit, corners use ``background``."""
    foreground: str
    """Color of the dark modules, `RRGGBB` or `RRGGBBAA` (default `000000`)."""
    background: str
    """Color of the light areas, `RRGGBB` or `RRGGBBAA` (default `ffffff`)."""
    module_shape: ModuleShape
    """QR Code only: shape of the data modules (default ``"square"``). A style
    other than the default needs a foreground/background contrast of at least
    3:1."""
    eye_shape: EyeShape
    """QR Code only: shape of the finder patterns (default ``"square"``).
    ``"square"`` is the only shape every reader handles. ``"rounded"`` and
    ``"circle"`` are read by Tapirscan, zxing-cpp and zbar but not by OpenCV's
    detectors: use them only when you know the readers."""
    swiss_cross: bool
    """Variant ``"SwissQR"`` only: draw the Swiss cross (7/46 of the code's side) in
    the middle; not with a ``logo``."""
    eye_color: str
    """QR Code only: hex color of the finder patterns (default ``foreground``);
    at least 3:1 against ``background``."""
    logo: Logo | Mapping[str, Any]
    """QR Code only: a picture in the middle, as `Logo` or a dict with the same
    keys. Makes the error correction level H unless ``ecc`` is given."""


@dataclass(frozen=True)
class Logo:
    """A picture drawn over the middle of a QR Code, as raw RGBA pixels.

    ``size`` is the share of the symbol's width it covers (default 0.2) and
    ``margin`` the clear space around it in modules (default 1); ``round``
    cuts it to a circle. The writer rejects a logo that would hide function
    patterns or too much of the error correction.
    """

    width: int
    """Width of the picture in pixels."""
    height: int
    """Height of the picture in pixels."""
    data: bytes | bytearray | memoryview = field(repr=False)
    """Raw RGBA pixels, row by row."""
    size: float | None = None
    """Share of the symbol's width the logo covers; None means 0.2."""
    margin: float | None = None
    """Clear space around the logo in modules; None means 1."""
    round: bool = False
    """Cut the logo to a circle."""

    @classmethod
    def from_image(cls, img: WrittenImage, **options: Any) -> Logo:  # noqa: ANN401
        """Use an RGBA `WrittenImage` (``channels=4``) as the logo."""
        if img.channels != 4:  # noqa: PLR2004
            msg = "a logo needs an RGBA image (channels=4)"
            raise _invalid(msg)
        return cls(img.width, img.height, img.data, **options)


@dataclass(frozen=True)
class EncodedSymbol:
    """Module grid without the quiet zone; ``modules`` holds one byte per module.

    ``text`` is what a reader returns. ``printed`` is the human-readable text
    drawn with ``human_readable``, which can differ: GS1 application identifiers
    in parentheses, groups separated by spaces; empty for symbols without a
    printed line. ``quiet_zone`` is the format's, without printed text.
    """

    format: WriteFormat
    """Format of the symbol."""
    text: str
    """Text a reader returns."""
    printed: str
    """Human-readable text drawn with `human_readable`; empty for symbols without a
    printed line."""
    kind: Literal["matrix", "linear", "four_state", "hexagonal", "dots"]
    """Symbol family."""
    grid_width: int
    """Width of the module grid in modules."""
    grid_height: int
    """Height of the module grid in modules."""
    modules_wide: float
    """Symbol width in modules; fractional for MaxiCode hexagons."""
    modules_high: float
    """Symbol height in modules; fractional for MaxiCode hexagons."""
    quiet_zone: tuple[int, int, int, int]
    """Quiet zone the format needs, in modules on four sides, without printed text."""
    modules: bytes = field(repr=False)
    """One byte per module, row by row; 1 is dark."""
    variant: Variant | None = None
    """Application variant that was set, or None."""

    def grid(self) -> list[bytes]:
        """Split the grid into rows of ``grid_width`` bytes; 1 is dark."""
        w = self.grid_width
        return [self.modules[y * w : (y + 1) * w] for y in range(self.grid_height)]


@dataclass(frozen=True)
class WrittenImage:
    """Gray (1 channel) or RGBA (4 channels) pixels, row by row.

    ``img.save("code.png")`` writes a PNG; Jupyter shows the image inline.
    ``img.to_numpy()`` and ``img.to_pil()`` convert when NumPy or Pillow is
    installed (other formats such as JPEG go through Pillow).
    """

    width: int
    """Width in pixels."""
    height: int
    """Height in pixels."""
    channels: Literal[1, 4]
    """1 (gray) or 4 (RGBA)."""
    data: bytes = field(repr=False)
    """Pixel bytes, row by row."""

    def png(self) -> bytes:
        """Lossless PNG file bytes."""
        lines = [
            "op=png",
            f"width={self.width}",
            f"height={self.height}",
            f"channels={self.channels}",
        ]
        return _run(lines, self.data)[1]

    def save(self, path: str | os.PathLike[str]) -> None:
        """Write a PNG file (any extension). Use ``to_pil().save`` for JPEG etc."""
        Path(path).write_bytes(self.png())

    def to_numpy(self) -> Any:  # noqa: ANN401
        """``uint8`` array of shape (height, width) or (height, width, 4)."""
        import numpy as np  # noqa: PLC0415

        a = np.frombuffer(self.data, np.uint8)
        shape = (self.height, self.width)
        return a.reshape(shape if self.channels == 1 else (*shape, 4))

    def to_pil(self) -> Any:  # noqa: ANN401
        """Pillow image in mode ``L`` or ``RGBA``."""
        from PIL import Image  # noqa: PLC0415

        mode = "L" if self.channels == 1 else "RGBA"
        return Image.frombytes(mode, (self.width, self.height), self.data)

    def _repr_png_(self) -> bytes:
        return self.png()

    def flatten(self, background: str = "ffffff") -> WrittenImage:
        """Composite over an opaque ``background`` (``RRGGBB``), with alpha 255.

        The scanner ignores alpha, so flatten a transparent render (a
        transparent scene, or a ``background`` with alpha) before reading it.
        Gray and fully opaque images are returned as they are.
        """
        value = _color(background)
        rgba = bytes.fromhex(value)
        if rgba[3:] not in (b"", b"\xff"):
            msg = f"flatten needs an opaque color: {background!r}"
            raise _invalid(msg)
        alpha = self.data[3::4]
        if self.channels != 4 or alpha.count(255) == len(alpha):  # noqa: PLR2004
            return self
        out = bytearray(self.data)
        for pixel, a in enumerate(alpha):
            if a != 255:  # noqa: PLR2004
                i = 4 * pixel
                for k in range(3):
                    out[i + k] = (out[i + k] * a + rgba[k] * (255 - a) + 127) // 255
                out[i + 3] = 255
        return WrittenImage(self.width, self.height, self.channels, bytes(out))

    def pixel_image(self) -> PixelImage:
        """Scanner input: ``tapirscan.scan(img.pixel_image())``.

        The scanner ignores alpha, so transparent pixels are composited over
        white; use `flatten` first for another color.
        """
        from .inputs import PixelImage  # noqa: PLC0415

        return PixelImage(
            self.flatten().data,
            width=self.width,
            height=self.height,
            channels=self.channels,
        )


class Occluder(TypedDict):
    """One thing in front of a code, placed exactly."""

    kind: OccluderKind
    """What covers the code."""
    at: tuple[float, float]
    """In shares of the symbol ((0, 0) its top left, (1, 1) its bottom right),
    each -5 to 5: sticker, tape and dirt are centred there, a finger reaches in
    from the nearest label edge with its tip there."""
    size: NotRequired[float]
    """0.1-5: size factor on its usual size (default 1)."""


class Specular(TypedDict):
    """A glossy stripe; all fields are required."""

    strength: float
    """0-1: how far the stripe washes ink out towards white."""
    position: float
    """-1 to 1: where it sits across the label, as a share of the half label
    width from the middle (-1 left edge, 1 right edge). On a flat label it is a
    straight band; on a curved label (``curve``) the same share of the surface
    angle ``curve``, so the stripe runs along the bottle that far round."""
    width: float
    """0.01-2: half width where the stripe has fallen to 1/e, in the units of
    ``position``."""


class Glare(TypedDict):
    """One bright spot; all fields are required."""

    strength: float
    """0-1: share of the way each pixel at the spot's centre goes to white."""
    x: float
    """0-1: centre across the canvas width (0 left edge, 1 right edge)."""
    y: float
    """0-1: centre down the canvas height (0 top edge, 1 bottom edge)."""
    radius: float
    """0.01-1: radius where the spot has fallen to 1/e of its strength, as a
    share of the canvas's shorter side."""


class Bottle(TypedDict):
    """An opaque bottle around a curved label; only ``color`` is required."""

    color: str
    """Opaque body color ``RRGGBB``."""
    cap: NotRequired[str]
    """Cap color (default ``ebebe6``)."""
    top: NotRequired[float]
    """0-3: body above the label's top edge, in label heights (default 0.4)."""
    bottom: NotRequired[float]
    """0-5: body below the label's bottom edge, in label heights (default 1.05)."""
    shoulder: NotRequired[float]
    """0.05-3: length of the shoulder to the neck (default 0.7)."""
    neck: NotRequired[float]
    """0.1-0.95: neck radius as a share of the body's (default 0.375)."""
    neck_length: NotRequired[float]
    """0-3: length of the neck (default 0.6)."""
    cap_length: NotRequired[float]
    """0.05-2: length of the cap (default 0.35)."""


@dataclass
class Code:
    """One code placed exactly in a scene; unset distortions stay off.

    Nothing is drawn at random: `scene` renders what is given. Ranges are
    inclusive; `scene` raises `WriteError` for values outside them. For codes
    whose open options are drawn from a seed, see `RandomCode` and `random_scene`.
    """

    format: WriteFormat | BarcodeFormat
    """Format to write."""
    data: Payload
    """Text (encoded as UTF-8) or bytes to encode."""
    at: tuple[float, float] | None = None
    """Centre of the label in pixels; `scene` needs it, `random_scene` places a
    code without."""
    seed: int | str | None = None
    """Seed of this code's texture realisations (noise, grain, warp waves,
    creases, damage marks, occluder shapes), up to 2**64 - 1 (an int or decimal
    digits). Unset: the scene seed mixed with a key of the code's format and
    text (identical codes are numbered), so adding or reordering codes never
    changes the others."""
    module_size: float | None = None
    """Smallest module size in pixels after distortion, above 0 to 1000 (default 3)."""
    rotate: float | None = None
    """Clockwise rotation in degrees."""
    tilt: tuple[float, float] | None = None
    """Perspective yaw and pitch in degrees, each -85 to 85."""
    distance: float | None = None
    """Camera distance in label diagonals, 0.5-100 (default 2.5); less is stronger."""
    curve: float | None = None
    """0-80: wrap around a bottle, in degrees the label's half width covers."""
    warp: float | None = None
    """0-10: smooth paper warp amplitude in modules."""
    crumple: float | None = None
    """0-5: crumpled paper, height scale of sharp folds in modules (typically 0.5-3)."""
    mirror: bool = False
    """Draw the code mirrored."""
    invert: bool = False
    """Draw the code light on dark."""
    foreground: str | None = None
    """Ink color, ``RRGGBB`` or ``RRGGBBAA`` (alpha makes the ink translucent)."""
    background: str | None = None
    """Label color (``RRGGBB`` or ``RRGGBBAA``), or ``"transparent"`` for bare ink."""
    contrast: float | None = None
    """0-1: contrast between ink and label (default 1, the colors as given)."""
    print_growth: float | None = None
    """-1 to 1: print gain (positive) or loss in modules."""
    quiet_zone: QuietZone | None = None
    """Quiet zone in modules, one whole number or `(left, right, top, bottom)`."""
    bar_height: int | None = None
    """Bar height in modules for linear codes, 1-65535."""
    human_readable: bool = False
    """Print the human-readable text; distortions apply to it too."""
    guard_bars: bool | None = None
    """Longer guard bars on EAN and UPC codes; unset means on."""
    asterisks: bool = False
    """Print Code 39 (and Code 32) text between its start and stop asterisks."""
    damage: float | None = None
    """Share (0-1) of the symbol area damaged; for ``"cells"``, of cells flipped."""
    damage_kind: DamageKind | None = None
    """What the damage looks like; ``"dropout"`` gives thermal printhead streaks."""
    damage_mix: tuple[float, float, float, float, float, float] | None = None
    """Weights of the kinds of ``"mixed"`` damage, six numbers >= 0, not all zero:
    scratches, scuffs, voids, blots, dropout, tears (default 3, 2, 2.6, 1.4, 0.7,
    0.3; tears only appear with ``damage`` of 0.08 and more)."""
    occluders: Sequence[Occluder] | None = None
    """Exactly these occluders."""
    halftone: float | None = None
    """0-10: halftone screen period in modules (0 = solid ink)."""
    halftone_angles: tuple[float, float, float, float] | None = None
    """Screen angles in degrees of the black, cyan, magenta and yellow screens
    (default 15, 75, 0, 45)."""
    screen: float | None = None
    """0-10: shown on a display, pixel pitch in modules (0 = printed)."""
    specular: Specular | None = None
    """Glossy stripe; see `Specular`."""
    side_shade: float | None = None
    """0-1: how much the dark sides of a curved label are shaded (default 0.3)."""
    samples: int | None = None
    """1-8: samples per pixel and side for anti-aliasing (default 3)."""
    grain: float | None = None
    """0-1: paper grain, mottling and fibres of the label (needs a label)."""
    rough_edges: float | None = None
    """0-1: ragged ink edges, ink bleeding and breaking along the paper's fibres."""
    fade: float | None = None
    """0-1: faded, uneven ink in soft patches and mottles."""
    bottle: str | Bottle | None = None
    """Opaque bottle color ``RRGGBB``, or a `Bottle` with its proportions, drawn
    around the label; needs a ``curve`` of at least 1."""
    options: SymbolOptions = field(default_factory=SymbolOptions)
    """Encoder options (`SymbolOptions`)."""


Draw = float | Literal["auto"] | tuple[float, float]
"""An open option of a random scene: a number is used as it is; ``"auto"`` (the
default) draws it at the code's strength from the option's usual range; a
``(lo, hi)`` pair draws uniformly from that range at any strength."""


class RandomSpecular(TypedDict, total=False):
    """A glossy stripe whose fields are `Draw` values (``"auto"`` when omitted)."""

    strength: Draw
    """Strength of the stripe; see `Specular.strength`."""
    position: Draw
    """Position of the stripe; see `Specular.position`."""
    width: Draw
    """Width of the stripe; see `Specular.width`."""


@dataclass
class RandomCode(Code):
    """A code whose open options `random_scene` draws from the seed.

    Fields left unset are drawn as ``"auto"`` at ``random`` strength (each is
    only used some of the time, see `docs/GENERATING_BARCODES.md`); a number
    pins an option and a ``(lo, hi)`` range draws from it. The drawn values come
    back as an exact `Code` in `RandomScene`; ``rotate`` is never drawn.
    """

    tilt: tuple[Draw, Draw] | None = None  # type: ignore[assignment]
    """Yaw and pitch in degrees; auto: 70 % of the codes get -40 to 40 each."""
    curve: Draw | None = None  # type: ignore[assignment]
    """Auto: 30 % of the codes get 0 to 60."""
    warp: Draw | None = None  # type: ignore[assignment]
    """Auto: 30 %: 0 to 1.5."""
    crumple: Draw | None = None  # type: ignore[assignment]
    """Auto: 15 %: 0.3 to 2."""
    contrast: Draw | None = None  # type: ignore[assignment]
    """Auto: 50 %: 1 minus 0 to 0.6."""
    print_growth: Draw | None = None  # type: ignore[assignment]
    """Auto: 50 %: -0.25 to 0.25."""
    damage: Draw | None = None  # type: ignore[assignment]
    """Auto: 20 %: 0 to 0.06."""
    specular: RandomSpecular | None = None  # type: ignore[assignment]
    """Auto: 30 % get a stripe of strength 0.3 to 0.9, position -0.6 to 0.6,
    width 0.16 to 0.4; each field can be pinned or ranged."""
    occluders: Draw | Sequence[Occluder] | None = None  # type: ignore[assignment]
    """A list places exactly those occluders (nothing more is drawn); a number or
    range of 0-20 draws that many (kind ``occluder_kind``); auto draws one with 15 %."""
    occluder_kind: OccluderKind | None = None
    """Kind of the drawn occluders; mixed when unset."""
    occluder_size: float | None = None
    """0.1-5: size factor of the drawn occluders (default 1)."""
    off_canvas: float | None = None
    """Share (0-1) of a randomly placed code's width and height allowed off canvas."""
    random: float | None = None
    """0-1: strength of this code's auto draws (default: the scene's); 0 draws
    nothing."""


@dataclass(frozen=True)
class CodeTruth:
    """Ground truth of one code in a scene; corners are TL, TR, BR, BL in pixels.

    ``corners`` and ``outline`` bound the bars or modules at their nominal size:
    printed text and longer guard bars lie outside them. ``printed`` is the
    printed line as `EncodedSymbol.printed`, empty without ``human_readable``.

    ``margin`` is the readability margin of the weakest intact module, sampled
    on the final image at the module centre (1 clean, 0 on the threshold,
    negative wrong; linear codes: best of five scan lines; -1 when nothing is
    visible), ``margin_p5`` its 5th percentile, ``errors`` the share of module
    centres on the wrong side (damage and occlusion included), ``contrast``
    the mean light minus mean dark level in 8-bit levels and ``visible`` the
    share (0-1) of module centres on the canvas and facing the camera.

    ``outline`` follows curve, warp and crumple: 64 points clockwise from the
    top-left corner, 16 per edge (corners are points 0, 16, 32 and 48).
    ``covered`` is the share (0-1) of the symbol under occluders where they are
    at least half opaque (stickers, fingers, dirt, dense parts of tape); it is
    set even when a linear code keeps a clean scan line and ``errors`` is 0.
    """

    format: WriteFormat
    """Format of the code."""
    text: str
    """Text a scanner should return."""
    printed: str
    """Printed line, empty without `human_readable`."""
    corners: tuple[tuple[float, float], ...]
    """Symbol corners in output pixels: top-left, top-right, bottom-right,
    bottom-left."""
    outline: tuple[tuple[float, float], ...]
    """64 points in pixels, clockwise from the top-left corner, following curve,
    warp and crumple."""
    covered: float
    """Share (0-1) of the symbol under occluders that are at least half opaque."""
    module_size: float
    """Smallest module size in pixels after distortion."""
    element_px: float
    """Smallest bar or cell in pixels after print growth and downsampling."""
    mirrored: bool
    """Whether the code was drawn mirrored."""
    inverted: bool
    """Whether the code was drawn light on dark."""
    margin: float
    """Readability margin of the weakest intact module: 1 clean, 0 on the threshold,
    negative wrong, -1 when nothing is visible."""
    margin_p5: float
    """5th percentile of the readability margin."""
    errors: float
    """Share of module centres on the wrong side, damage and occlusion included."""
    contrast: float
    """Mean light minus mean dark level, in 8-bit levels."""
    visible: float
    """Share (0-1) of module centres on the canvas and facing the camera."""


@dataclass(frozen=True)
class Scene:
    """A synthetic image and the codes in it."""

    image: WrittenImage
    """RGBA with a real alpha channel on a transparent background; see `flatten`."""
    codes: tuple[CodeTruth, ...]
    """Ground truth of each code in the scene."""
    decoys: tuple[tuple[tuple[float, float], ...], ...] = ()
    """Corners of each decoy patch: places where a reader should find nothing."""


class SceneEffects(TypedDict, total=False):
    """Whole-image camera and print effects; 0 or absent means off.

    Ranges are inclusive; `scene` raises `WriteError` for values outside them.
    """

    gradient: float
    """0-1: uneven illumination, a linear brightness ramp that keeps the mean."""
    gradient_angle: float
    """Direction in degrees in which the gradient gets brighter: 0 towards the
    right, 90 towards the bottom (default 0)."""
    vignette: float
    """0-1: darkening towards the corners."""
    shadow: float
    """0-1: a soft-edged shadow across part of the image."""
    shadow_angle: float
    """Direction in degrees in which the shadow lies: 0 the right side is dark,
    90 the bottom (default 0)."""
    shadow_offset: float
    """-0.5 to 0.5: the shadow's edge from the canvas centre along
    ``shadow_angle``, as a share of the shorter side (default 0)."""
    shadow_softness: float
    """0.001-1: width of the shadow's edge as a share of the shorter side
    (default 0.08)."""
    glare: Glare
    """One bright spot; see `Glare`."""
    defocus: float
    """0-50: defocus blur radius in pixels."""
    blur: float
    """0-50: Gaussian blur sigma in pixels."""
    motion_blur: float
    """0-200: linear motion blur length in pixels."""
    motion_angle: float
    """Direction of the motion blur in degrees (any finite angle)."""
    downsample: float
    """0, or 1-16: resolution is divided by this factor and scaled back up."""
    noise: float
    """0-255: Gaussian sensor noise sigma in 8-bit levels."""
    shot_noise: float
    """0-100: signal-dependent noise sigma at full white in 8-bit levels."""
    salt_pepper: float
    """0-1: share of pixels hit by impulse noise, one channel with a little spread."""
    gamma: float
    """0 (off), or 0.1-10: gamma applied to the final tones (above 1 darkens)."""
    jpeg_quality: int
    """1-100, or 0 for none: JPEG-like block quantisation, 4:2:0 chroma on color."""
    chromatic: float
    """0-50: red/blue shift in pixels at the corners (color scenes only)."""
    warmth: float
    """-1 to 1: white balance warmth, red gains and blue loses 0.3 x warmth of its
    level (negative: cool; color scenes only)."""
    tint: float
    """-1 to 1: white balance tint, green gains 0.1 x tint of its level (negative:
    magenta; color scenes only)."""


class SolidBackground(TypedDict):
    """One color, ``RRGGBB`` or ``RRGGBBAA``."""

    type: Literal["solid"]
    """Discriminator; always "solid"."""
    color: str
    """Color, `RRGGBB` or `RRGGBBAA`."""


# "from" is a keyword, so this one uses the functional syntax.
GradientBackground = TypedDict(
    "GradientBackground",
    {"type": Literal["gradient"], "from": str, "to": str, "angle": float},
    total=False,
)
"""A linear blend from ``from`` to ``to`` along ``angle`` degrees (0 towards the
right, 90 towards the bottom; default 0)."""


class TextureBackground(TypedDict, total=False):
    """A color modulated by smooth noise; `amount` 0-1 is the depth."""

    type: Literal["texture"]
    """Discriminator; always "texture"."""
    color: str
    """Base color, `RRGGBB` or `RRGGBBAA`."""
    amount: float
    """0-1: depth of the noise modulation."""


class ClutterBackground(TypedDict):
    """Random shapes and lines over a texture."""

    type: Literal["clutter"]
    """Discriminator; always "clutter"."""


class TransparentBackground(TypedDict):
    """No background: an RGBA image with a real alpha channel, also for gray scenes."""

    type: Literal["transparent"]
    """Discriminator; always "transparent"."""


class ImageBackground(TypedDict):
    """A caller-supplied image, scaled to cover the scene."""

    type: Literal["image"]
    """Discriminator; always "image"."""
    image: Any
    """A `WrittenImage`, a ``uint8`` NumPy array (H x W, H x W x 3 or 4) or a
    Pillow image, scaled to cover."""


SceneBackground = (
    SolidBackground
    | GradientBackground
    | TextureBackground
    | ClutterBackground
    | TransparentBackground
    | ImageBackground
)
"""Scene background, as in JavaScript; colors are ``RRGGBB`` or ``RRGGBBAA``
(an alpha below ``ff`` needs ``channels=4``)."""

_BACKGROUNDS: dict[str, frozenset[str]] = {
    "solid": frozenset({"type", "color"}),
    "gradient": frozenset({"type", "from", "to", "angle"}),
    "texture": frozenset({"type", "color", "amount"}),
    "clutter": frozenset({"type"}),
    "image": frozenset({"type", "image"}),
    "transparent": frozenset({"type"}),
}


def encode(
    format: WriteFormat | BarcodeFormat,  # noqa: A002
    data: Payload,
    **options: Unpack[SymbolOptions],
) -> EncodedSymbol:
    """Encode ``data`` (text as UTF-8, or bytes) into a module grid."""
    _known(options, SymbolOptions.__optional_keys__)
    meta, out = _run(["op=encode", *_symbol(format, data, options)])
    qz = meta["quiet_zone"]
    return EncodedSymbol(
        format=meta["format"],
        text=meta["text"],
        printed=meta["printed"],
        kind=meta["kind"],
        grid_width=meta["grid_width"],
        grid_height=meta["grid_height"],
        modules_wide=meta["modules_wide"],
        modules_high=meta["modules_high"],
        quiet_zone=(qz[0], qz[1], qz[2], qz[3]),
        modules=out,
        variant=meta.get("variant"),
    )


def image(
    format: WriteFormat | BarcodeFormat,  # noqa: A002
    data: Payload,
    *,
    channels: Literal[1, 4] = 1,
    **options: Unpack[RenderOptions],
) -> WrittenImage:
    """Encode and draw at ``module_size`` pixels per module (fractional is fine)."""
    _known(options, RenderOptions.__optional_keys__)
    if isinstance(channels, bool) or channels not in (1, 4):
        msg = f"channels must be 1 or 4, got {channels!r}"
        raise _invalid(msg)
    op = "op=gray" if channels == 1 else "op=rgba"
    style, pixels = _style(options)
    meta, out = _run(
        [op, *_symbol(format, data, options), *_render(options), *style], pixels
    )
    return _image(meta, out)


def svg(
    format: WriteFormat | BarcodeFormat,  # noqa: A002
    data: Payload,
    **options: Unpack[RenderOptions],
) -> str:
    """Encode to an SVG document; ``module_size`` is a module's size in user units."""
    _known(options, RenderOptions.__optional_keys__)
    style, pixels = _style(options)
    _, out = _run(
        ["op=svg", *_symbol(format, data, options), *_render(options), *style], pixels
    )
    return out.decode()


class VerifyOptions(SymbolOptions, total=False):
    """Encoder and drawing options for `verify`.

    The ones that set the scale (``module_size``, ``module_mm``, ``dpi``,
    ``width``, ``height``, ``snap`` and ``rotate``) are chosen by `verify`.
    """

    padding: Padding
    """Pixels of background colour around the image, one whole number or
    `(left, right, top, bottom)`."""
    quiet_zone: QuietZone
    """Quiet zone in modules, one whole number or `(left, right, top, bottom)`."""
    bar_height: float
    """Bar height in modules for linear codes."""
    human_readable: bool
    """Draw the human-readable text."""
    guard_bars: bool | None
    """Longer guard bars on EAN and UPC codes; unset means on."""
    asterisks: bool
    """Print Code 39 (and Code 32) text between its start and stop asterisks."""
    foreground: str
    """Color of the dark modules, `RRGGBB` or `RRGGBBAA` (default `000000`)."""
    background: str
    """Color of the light areas, `RRGGBB` or `RRGGBBAA` (default `ffffff`)."""
    module_shape: ModuleShape
    """QR Code only: shape of the data modules."""
    eye_shape: EyeShape
    """QR Code only: shape of the finder patterns."""
    eye_color: str
    """QR Code only: hex color of the finder patterns (default `foreground`)."""
    logo: Logo | Mapping[str, Any]
    """QR Code only: a picture in the middle, as `Logo` or a dict with the same keys."""


class VerifyFailure(TypedDict):
    """One render the scanner did not read back as the encoded text."""

    module_size: float
    """Module size in pixels of the failed render."""
    rotate: float
    """Rotation in degrees of the failed render."""
    blur: bool
    """Whether the failed render was blurred."""
    reason: str
    """``"not decoded"``, or ``read '<text>'`` when it read something else."""


@dataclass(frozen=True)
class VerifyContrast:
    """WCAG contrast ratios (1 to 21), transparent colors taken over white."""

    foreground: float
    """Contrast ratio of the foreground against the background."""
    eye: float
    """Contrast ratio of the finder-pattern color against the background."""


@dataclass(frozen=True)
class VerifyResult:
    """What `verify` found: ``ok`` when every try decoded to the encoded text."""

    ok: bool
    """True when every try decoded to the encoded text."""
    passed: int
    """Number of renders that decoded to the encoded text."""
    tried: int
    """Number of renders tried."""
    failures: list[VerifyFailure]
    """The renders that did not decode to the encoded text."""
    contrast: VerifyContrast
    """Contrast ratios of the foreground and the finder patterns."""
    warnings: list[str]
    """Things a pass does not prove, e.g. rounded or circle eyes that OpenCV-based
    readers do not read (``verify`` only tries the Tapirscan scanner)."""


_VERIFY_SIZES = (2.5, 3.0, 4.0)
_VERIFY_ROTATIONS = (0.0, 15.0)
_FIXED_BY_VERIFY = (
    "module_size",
    "module_mm",
    "dpi",
    "width",
    "height",
    "snap",
    "rotate",
)


def verify(
    format: WriteFormat | BarcodeFormat,  # noqa: A002
    data: Payload,
    *,
    scanner_mode: Literal["low", "medium", "high", "very-high"] = "medium",
    **options: Unpack[VerifyOptions],
) -> VerifyResult:
    """Self-check: draw the code small, tilted and softened, and read it back.

    Renders at module sizes 2.5, 3 and 4 px, upright and rotated 15 degrees,
    each with and without a mild 3x3 box blur (12 tries), and decodes each with
    the Tapirscan scanner restricted to ``format``. The scanner is loaded here,
    never when this module is imported. This is a check of the artwork, not a
    replacement for testing the printed or displayed code on the phones and
    scanners it is meant for.

    Raises `WriteError` for options the writer rejects, as `image` does (a styled
    code with too little contrast never gets drawn).
    """
    _known(options, VerifyOptions.__optional_keys__)
    for key in _FIXED_BY_VERIFY:
        if key in options:
            msg = f"`{key}` is set by verify"
            raise _invalid(msg)
    symbol = {k: v for k, v in options.items() if k in SymbolOptions.__optional_keys__}
    expected = encode(format, data, **cast("SymbolOptions", symbol)).text
    tries = [
        (size, rotate, blur)
        for size in _VERIFY_SIZES
        for rotate in _VERIFY_ROTATIONS
        for blur in (False, True)
    ]
    # Draw everything first: a rejected option raises before the scanner loads.
    drawn = []
    for size, rotate, blur in tries:
        scaled = {**options, "module_size": size, "rotate": rotate}
        img = image(format, data, channels=4, **cast("RenderOptions", scaled)).flatten()
        drawn.append(_gray(img, blur=blur))
    from . import Scanner  # noqa: PLC0415

    scanner = Scanner(mode=scanner_mode, formats=[cast("Any", format)])
    failures: list[VerifyFailure] = []
    for (size, rotate, blur), pixels in zip(tries, drawn, strict=True):
        texts = [b.text for b in scanner.scan(pixels).barcodes]
        if expected in texts:
            continue
        reason = f"read {texts[0]!r}" if texts else "not decoded"
        failures.append(
            {"module_size": size, "rotate": rotate, "blur": blur, "reason": reason}
        )
    page = _over(options.get("background", "ffffff"), (255.0, 255.0, 255.0))
    bg = _luminance(page)
    fg = _luminance(_over(options.get("foreground", "000000"), page))
    eye = _luminance(
        _over(options.get("eye_color", options.get("foreground", "000000")), page)
    )
    warnings = []
    if format == "QRCode" and options.get("eye_shape", "square") != "square":
        warnings.append(
            "verify only tests the Tapirscan scanner; "
            "OpenCV-based readers will not read rounded or circle eyes"
        )
    return VerifyResult(
        ok=not failures,
        passed=len(tries) - len(failures),
        tried=len(tries),
        failures=failures,
        contrast=VerifyContrast(_ratio(fg, bg), _ratio(eye, bg)),
        warnings=warnings,
    )


def _gray(img: WrittenImage, *, blur: bool) -> PixelImage:
    """Opaque RGBA to gray pixels, optionally blurred by a 3x3 box (edges repeat)."""
    from .inputs import PixelImage  # noqa: PLC0415

    w, h, d = img.width, img.height, img.data
    luma = [
        (299 * d[i] + 587 * d[i + 1] + 114 * d[i + 2] + 500) // 1000
        for i in range(0, len(d), 4)
    ]
    if blur:
        out = []
        for y in range(h):
            rows = [luma[min(max(y + dy, 0), h - 1) * w :][:w] for dy in (-1, 0, 1)]
            sums = [a + b + c for a, b, c in zip(*rows, strict=True)]
            for x in range(w):
                total = sums[max(x - 1, 0)] + sums[x] + sums[min(x + 1, w - 1)]
                out.append((total + 4) // 9)
        luma = out
    return PixelImage(bytes(luma), width=w, height=h, channels=1)


def _over(color: object, base: tuple[float, ...]) -> tuple[float, ...]:
    """Composite a hex color over ``base`` (RGB 0-255)."""
    raw = bytes.fromhex(_color(color).ljust(8, "f"))
    a = raw[3] / 255
    return tuple(v * a + b * (1 - a) for v, b in zip(raw[:3], base, strict=True))


def _luminance(rgb: tuple[float, ...]) -> float:
    """WCAG relative luminance of an opaque RGB (0-255)."""
    lin: list[float] = []
    for v in rgb:
        u = v / 255
        lin.append(u / 12.92 if u <= 0.03928 else ((u + 0.055) / 1.055) ** 2.4)  # noqa: PLR2004
    return 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]


def _ratio(a: float, b: float) -> float:
    hi, lo = max(a, b), min(a, b)
    return round((hi + 0.05) / (lo + 0.05), 2)


def scene(  # noqa: PLR0913
    width: int,
    height: int,
    codes: Sequence[Code],
    *,
    seed: int | str = 0,
    channels: Literal[1, 4] = 1,
    background: SceneBackground | None = None,
    effects: SceneEffects | None = None,
    decoys: int = 0,
) -> Scene:
    """Draw codes exactly as given onto a canvas; nothing is drawn at random.

    The same arguments give the same image with the same writer library
    (``seed`` only drives textures: noise, grain, warp waves, creases).
    Every code needs ``at``. ``random_scene`` draws the open options from a
    seed and returns such an exact scene.

    ``channels`` is 1 (gray, default) or 4 (RGBA; a transparent background or a
    color with alpha below 255 needs it). ``background`` is
    ``{"type": "solid", "color": "RRGGBB"}`` (``RRGGBBAA`` also works),
    ``{"type": "gradient", "from": ..., "to": ...}``,
    ``{"type": "texture", "color": ..., "amount": 0.3}``, ``{"type": "clutter"}``,
    ``{"type": "transparent"}`` (an RGBA image with a real alpha channel)
    or ``{"type": "image", "image": photo}`` to draw on a photo (see
    `ImageBackground`); pass the photo's size to keep it unscaled. ``effects``
    are the whole-image effects. ``decoys`` (0-255) adds up to that many
    barcode-like patches that are not codes, away from the codes: only as many
    as find room, listed in `Scene.decoys`.
    """
    lines, pixels = _scene_head("scene", width, height, seed, channels, decoys)
    lines, pixels = _scene_parts(lines, pixels, background, effects, random=False)
    for code in codes:
        if isinstance(code, RandomCode):
            msg = "a RandomCode has open options; use random_scene()"
            raise _invalid(msg)
        lines += ["code", *_code(code, random=False)]
    meta, out = _run(lines, pixels)
    truths = tuple(
        CodeTruth(
            format=t["format"],
            text=t["text"],
            printed=t["printed"],
            corners=tuple((float(x), float(y)) for x, y in t["corners"]),
            outline=tuple((float(x), float(y)) for x, y in t["outline"]),
            covered=t["covered"],
            module_size=t["module_size"],
            element_px=t["element_px"],
            mirrored=t["mirrored"],
            inverted=t["inverted"],
            margin=t["margin"],
            margin_p5=t["margin_p5"],
            errors=t["errors"],
            contrast=t["contrast"],
            visible=t["visible"],
        )
        for t in meta["codes"]
    )
    quads = tuple(tuple(tuple(p) for p in q) for q in meta.get("decoys", ()))
    return Scene(image=_image(meta, out), codes=truths, decoys=quads)


@dataclass(frozen=True)
class RandomScene:
    """The exact scene `random_scene` drew: what it drew is all in these fields.

    `render` (or `scene` with the same fields) gives the same image every time,
    on any binding.
    """

    width: int
    """Canvas width in pixels."""
    height: int
    """Canvas height in pixels."""
    seed: int
    """Seed the scene was drawn from."""
    channels: Literal[1, 4]
    """1 (gray) or 4 (RGBA)."""
    codes: tuple[Code, ...]
    """Every code with all its drawn options as exact values."""
    effects: SceneEffects
    """The whole-image effects, the ones you gave and the drawn ones."""
    background: SceneBackground | None = None
    """Scene background; None draws a plain white canvas."""
    decoys: int = 0
    """Number of decoy patches, places where a reader should find nothing."""

    def render(self) -> Scene:
        """Draw the scene exactly as stored."""
        return scene(
            self.width,
            self.height,
            self.codes,
            seed=self.seed,
            channels=self.channels,
            background=self.background,
            effects=self.effects,
            decoys=self.decoys,
        )


def random_scene(  # noqa: PLR0913
    width: int,
    height: int,
    codes: Sequence[RandomCode | Code],
    *,
    seed: int | str = 0,
    channels: Literal[1, 4] = 1,
    background: SceneBackground | None = None,
    effects: Mapping[str, Draw | Glare] | None = None,
    random: float = 0.5,
    random_effects: float | None = None,
    decoys: int = 0,
) -> RandomScene:
    """Draw the open options of a scene from ``seed`` and return it exactly.

    The same seed, spec and writer library give the same `RandomScene` (and
    image) on every binding. A code without ``at`` is placed where it fits and
    overlaps no other code. ``random`` (0-1, default 0.5) is the strength of the
    codes' ``"auto"`` draws (0 draws nothing), ``random_effects`` that of the
    whole-image effects (default ``random``); an effect you give, as a number
    or a ``(lo, hi)`` range, wins. A bare bottle color gets random proportions.
    Render the result with `RandomScene.render`.
    """
    lines, pixels = _scene_head("random_scene", width, height, seed, channels, decoys)
    lines, pixels = _scene_parts(lines, pixels, background, effects, random=True)
    lines.append(
        f"random_effects={_num(random if random_effects is None else random_effects)}"
    )
    for code in codes:
        lines += ["code", *_code(code, random=True)]
        if getattr(code, "random", None) is None:
            lines.append(f"random={_num(random)}")
    meta, _ = _run(lines, pixels)
    drawn = [_drawn(code, d) for code, d in zip(codes, meta["codes"], strict=True)]
    return RandomScene(
        width=width,
        height=height,
        seed=int(meta["seed"]),
        channels=channels,
        codes=tuple(drawn),
        effects=_drawn_effects(meta["effects"]),
        background=background,
        decoys=decoys,
    )


def _scene_head(  # noqa: PLR0913, PLR0917
    op: str,
    width: int,
    height: int,
    seed: int | str,
    channels: int,
    decoys: int,
) -> tuple[list[str], bytes]:
    if channels not in (1, 4) or isinstance(channels, bool):
        msg = f"channels must be 1 or 4: {channels!r}"
        raise _invalid(msg)
    lines = [
        f"op={op}",
        f"width={_num(width)}",
        f"height={_num(height)}",
        f"seed={_seed(seed)}",
        f"channels={channels}",
    ]
    if decoys != 0:
        lines.append(f"decoys={_num(decoys)}")
    return lines, b""


def _scene_parts(
    lines: list[str],
    pixels: bytes,
    background: SceneBackground | None,
    effects: Mapping[str, Any] | None,
    *,
    random: bool,
) -> tuple[list[str], bytes]:
    if background is not None:
        bg_lines, pixels = _background(background)
        lines = [*lines, *bg_lines]
    if effects is not None:
        _known(effects, SceneEffects.__optional_keys__, "effect")
        for key, value in effects.items():
            if key == "glare":
                lines.append(f"glare={_parts(value, 'glare', _GLARE)}")
            else:
                lines.append(f"{key}={_draw(value) if random else _num(value)}")
    return lines, pixels


def _drawn_effects(meta: Mapping[str, Any]) -> SceneEffects:
    """Convert the drawn effects JSON to `SceneEffects`."""
    out: dict[str, Any] = dict(meta)
    if "jpeg_quality" in out:
        out["jpeg_quality"] = round(out["jpeg_quality"])
    return cast("SceneEffects", out)


def _drawn(code: Code, d: Mapping[str, Any]) -> Code:
    """Put the drawn values from the library's JSON into the code."""
    base = {f.name: getattr(code, f.name) for f in fields(Code)}
    base["at"] = tuple(d["at"])
    base["seed"] = int(d["seed"])
    for key in (
        "rotate",
        "curve",
        "warp",
        "crumple",
        "contrast",
        "print_growth",
        "damage",
    ):
        base[key] = d.get(key)
    base["tilt"] = tuple(d["tilt"]) if "tilt" in d else None
    base["specular"] = d.get("specular")
    base["occluders"] = [
        {"kind": o["kind"], "at": tuple(o["at"]), "size": o["size"]}
        for o in d.get("occluders", ())
    ]
    base["bottle"] = d.get("bottle")
    return Code(**base)


def _background(bg: SceneBackground) -> tuple[list[str], bytes]:
    """Request lines and photo pixels of a scene background."""
    b: dict[str, Any] = dict(bg) if isinstance(bg, dict) else {}
    kind = b.get("type")
    if not isinstance(kind, str) or kind not in _BACKGROUNDS:
        msg = f"unknown background: {bg!r}"
        raise _invalid(msg)
    _known(b, _BACKGROUNDS[kind], "background option")
    if kind == "image":
        w, h, ch, pixels = _photo(b["image"])
        return [
            "background=image",
            f"image_width={w}",
            f"image_height={h}",
            f"image_channels={ch}",
        ], pixels
    try:
        if kind == "solid":
            value = f"solid:{_color(b['color'])}"
        elif kind == "gradient":
            angle = _num(b.get("angle", 0))
            value = f"gradient:{_color(b['from'])},{_color(b['to'])},{angle}"
        elif kind == "texture":
            value = f"texture:{_color(b['color'])},{_num(b.get('amount', 0.3))}"
        else:
            value = kind
    except KeyError as missing:
        msg = f"{kind} background needs {missing}"
        raise _invalid(msg) from None
    return [f"background={value}"], b""


def _num(value: object) -> str:
    # NumPy scalars and fractions are Real too; bools and strings are not numbers.
    if (
        isinstance(value, bool)
        or not isinstance(value, Real)
        or not math.isfinite(value)
    ):
        msg = f"expected a finite number, got {value!r}"
        raise _invalid(msg)
    # Integral as an integer, else a float the library rejects where it wants one.
    return str(int(value)) if isinstance(value, Integral) else repr(float(value))


def _flag(value: object, name: str) -> bool:
    if value is not None and not isinstance(value, bool):
        msg = f"`{name}` must be True or False, got {value!r}"
        raise _invalid(msg)
    return value is True


def _text(value: str) -> str:
    if not isinstance(value, str):
        msg = f"expected a string, got {value!r}"
        raise _invalid(msg)
    if "\n" in value or "\r" in value:
        msg = "option values cannot contain line breaks"
        raise _invalid(msg)
    return value


_COLOR = re.compile(r"#?[0-9a-fA-F]{6}([0-9a-fA-F]{2})?")


def _color(value: object) -> str:
    if not isinstance(value, str) or not _COLOR.fullmatch(value):
        msg = f"color must be RRGGBB or RRGGBBAA: {value!r}"
        raise _invalid(msg)
    return value.lstrip("#")


def _photo(image: Any) -> tuple[int, int, int, bytes]:  # noqa: ANN401
    """Width, height, channels and bytes of a scene background image."""
    if isinstance(image, WrittenImage):
        return image.width, image.height, image.channels, bytes(image.data)
    if hasattr(image, "mode") and hasattr(image, "tobytes"):  # Pillow
        if image.mode not in ("L", "RGB", "RGBA"):
            image = image.convert("RGBA" if "A" in image.mode else "RGB")
        ch = {"L": 1, "RGB": 3, "RGBA": 4}[image.mode]
        return int(image.width), int(image.height), ch, bytes(image.tobytes())
    shape = getattr(image, "shape", None)
    if shape is not None and len(shape) in (2, 3) and str(image.dtype) == "uint8":
        ch = 1 if len(shape) == 2 else shape[2]  # noqa: PLR2004
        if ch in (1, 3, 4):
            pixels = bytes(image.tobytes(order="C"))
            return int(shape[1]), int(shape[0]), int(ch), pixels
    msg = "background image must be a WrittenImage, uint8 array or Pillow image"
    raise _invalid(msg)


def _symbol(format: str, data: Payload, o: SymbolOptions) -> list[str]:  # noqa: A002
    if isinstance(data, str):
        raw = data.encode()
    elif isinstance(data, (bytes, bytearray, memoryview)):
        raw = bytes(data)
    else:  # bytes(5) would be five NUL bytes
        msg = f"data must be str or bytes, got {type(data).__name__}"
        raise _invalid(msg)
    lines = [f"format={_text(format)}", f"data={raw.hex()}"]
    if isinstance(data, str):  # text, not bytes: ECI 26 (Code 128: Latin-1) as needed
        lines.append("text=1")
    numbers = {
        "ecc": o.get("ecc"),
        "version": o.get("version"),
        "layers": o.get("layers"),
        "rows": o.get("rows"),
        "columns": o.get("columns"),
        "mask": o.get("mask"),
        "check_digits": o.get("check_digits"),
        "eci": o.get("eci"),
        "mode": o.get("mode"),
        "composite_type": o.get("composite_type"),
        "bearer": o.get("bearer"),
    }
    lines += [f"{k}={_num(v)}" for k, v in numbers.items() if v is not None]
    flags = {
        "gs1": o.get("gs1"),
        "gs1_strict": o.get("gs1_strict"),
        "dmre": o.get("dmre"),
        "reader_init": o.get("reader_init"),
        "multibyte": o.get("multibyte"),
    }
    lines += [f"{k}=1" for k, v in flags.items() if _flag(v, k)]
    if (compact := o.get("compact")) is not None:
        lines.append(f"compact={int(_flag(compact, 'compact'))}")
    texts = {
        "shape": o.get("shape"),
        "add_on": o.get("add_on"),
        "primary": o.get("primary"),
        "composite": o.get("composite"),
        "variant": o.get("variant"),
    }
    lines += [f"{k}={_text(v)}" for k, v in texts.items() if v is not None]
    if (sa := o.get("structured_append")) is not None:
        if not isinstance(sa, (tuple, list)):
            msg = f"structured_append must be (index, count, id), got {sa!r}"
            raise _invalid(msg)
        lines.append("structured_append=" + ",".join(_num(v) for v in sa))
    return lines


def _sides(value: QuietZone | Padding) -> str:
    return ",".join(
        _num(v) for v in (value if isinstance(value, (tuple, list)) else (value,))
    )


def _quiet_zone(q: QuietZone) -> str:
    return "quiet_zone=" + _sides(q)


def _render(o: RenderOptions) -> list[str]:
    lines = []
    if (size := o.get("module_size")) is not None:
        lines.append(f"module_size={_num(size)}")
    lines += [
        f"{k}={_num(v)}"
        for k in ("module_mm", "dpi", "width", "height")
        if (v := o.get(k)) is not None
    ]
    if _flag(o.get("snap"), "snap"):
        lines.append("snap=1")
    if (p := o.get("padding")) is not None:
        lines.append("padding=" + _sides(p))
    if (q := o.get("quiet_zone")) is not None:
        lines.append(_quiet_zone(q))
    if (h := o.get("bar_height")) is not None:
        lines.append(f"bar_height={_num(h)}")
    lines += _print(o.get("human_readable"), o.get("guard_bars"), o.get("asterisks"))
    if (r := o.get("rotate")) is not None:
        lines.append(f"rotate={_num(r)}")
    colors = ("foreground", "background")
    lines += [f"{k}={_color(v)}" for k in colors if (v := o.get(k)) is not None]
    return lines


_MODULE_SHAPES = ("square", "rounded", "dots")
_EYE_SHAPES = ("square", "rounded", "circle")
_LOGO_KEYS = frozenset({"width", "height", "data", "size", "margin", "round"})


def _choice(value: object, name: str, allowed: tuple[str, ...]) -> str:
    if value not in allowed:
        msg = f"`{name}` must be one of {', '.join(allowed)}: {value!r}"
        raise _invalid(msg)
    return str(value)


def _style(o: RenderOptions) -> tuple[list[str], bytes]:
    """QR style lines and the logo pixels that travel beside the request."""
    lines = []
    if (shape := o.get("module_shape")) is not None:
        lines.append("module_shape=" + _choice(shape, "module_shape", _MODULE_SHAPES))
    if (eye := o.get("eye_shape")) is not None:
        lines.append("eye_shape=" + _choice(eye, "eye_shape", _EYE_SHAPES))
    if (eye_color := o.get("eye_color")) is not None:
        lines.append(f"eye_color={_color(eye_color)}")
    if _flag(o.get("swiss_cross"), "swiss_cross"):
        lines.append("swiss_cross=1")
    if (logo := o.get("logo")) is None:
        return lines, b""
    more, raw = _logo(logo)
    return lines + more, raw


def _logo(logo: object) -> tuple[list[str], bytes]:
    """Logo request lines and its RGBA bytes."""
    if isinstance(logo, Logo):
        fields_ = {f: getattr(logo, f) for f in _LOGO_KEYS}
    elif isinstance(logo, Mapping):
        _known(logo, _LOGO_KEYS, "logo option")
        fields_ = dict(logo)
    else:
        msg = f"logo must be a Logo or a dict, got {type(logo).__name__}"
        raise _invalid(msg)
    width, height = fields_.get("width"), fields_.get("height")
    pixels = fields_.get("data")
    if not isinstance(pixels, (bytes, bytearray, memoryview)):
        msg = "logo needs `data`: RGBA bytes"
        raise _invalid(msg)
    raw = bytes(pixels)
    for name, v in (("width", width), ("height", height)):
        if isinstance(v, bool) or not isinstance(v, Integral) or v < 1:
            msg = f"logo `{name}` must be a whole number above 0, got {v!r}"
            raise _invalid(msg)
    if len(raw) != int(cast("int", width)) * int(cast("int", height)) * 4:
        msg = f"logo `data` must be width * height * 4 RGBA bytes, got {len(raw)}"
        raise _invalid(msg)
    lines = [f"logo_width={_num(width)}", f"logo_height={_num(height)}"]
    lines += [
        f"logo_{k}={_num(v)}"
        for k in ("size", "margin")
        if (v := fields_.get(k)) is not None
    ]
    if _flag(fields_.get("round"), "logo round"):
        lines.append("logo_round=1")
    return lines, raw


def _print(human_readable: object, guard_bars: object, asterisks: object) -> list[str]:
    lines = []
    if _flag(human_readable, "human_readable"):
        lines.append("human_readable=1")
    # Unset follows `human_readable`, so False is said too.
    if guard_bars is not None:
        lines.append(f"guard_bars={int(_flag(guard_bars, 'guard_bars'))}")
    if _flag(asterisks, "asterisks"):
        lines.append("asterisks=1")
    return lines


_CODE_NUMBERS = (
    "module_size",
    "rotate",
    "distance",
    "bar_height",
    "halftone",
    "screen",
    "side_shade",
    "samples",
    "grain",
    "rough_edges",
    "fade",
)
# Open in a random scene: a number, "auto" or a range there, a number otherwise.
_CODE_DRAWS = ("curve", "warp", "crumple", "contrast", "print_growth", "damage")
_RANDOM_NUMBERS = ("occluder_size", "off_canvas", "random")

_U64_MAX = (1 << 64) - 1


def _seed(value: object) -> str:
    """Spell a seed (an int or decimal digits, up to 2**64 - 1) as decimal digits."""
    if (isinstance(value, str) and value.isascii() and value.isdigit()) or (
        isinstance(value, Integral) and not isinstance(value, bool)
    ):
        number = int(value)
    else:
        msg = f"seed must be a whole number or decimal digits: {value!r}"
        raise _invalid(msg)
    if not 0 <= number <= _U64_MAX:
        msg = f"seed must be between 0 and 2**64 - 1: {value!r}"
        raise _invalid(msg)
    return str(number)


def _draw(value: object) -> str:
    """Spell an open option: a number, ``"auto"`` or a ``(lo, hi)`` range."""
    if isinstance(value, str):
        if value != "auto":
            msg = f'expected a number, "auto" or a (lo, hi) range, got {value!r}'
            raise _invalid(msg)
        return value
    if isinstance(value, (tuple, list)):
        if len(value) != 2:  # noqa: PLR2004
            msg = "a range takes two numbers (lo, hi)"
            raise _invalid(msg)
        return f"{_num(value[0])}:{_num(value[1])}"
    return _num(value)


def _label_color(value: object) -> str:
    return "transparent" if value == "transparent" else _color(value)


_CODE_STRINGS: tuple[tuple[str, Callable[[Any], str]], ...] = (
    ("foreground", _color),
    ("background", _label_color),
    ("damage_kind", _text),
)


_GLARE = ("strength", "x", "y", "radius")
_SPECULAR = ("strength", "position", "width")
_BOTTLE_KEYS = (
    ("top", "bottle_top"),
    ("bottom", "bottle_bottom"),
    ("shoulder", "shoulder"),
    ("neck", "neck"),
    ("neck_length", "neck_length"),
    ("cap_length", "cap_length"),
)


def _parts(value: Mapping[str, object], what: str, names: tuple[str, ...]) -> str:
    """Join the numbers of a mapping whose fields are all required, in order."""
    if not isinstance(value, Mapping):
        msg = f"`{what}` must be a mapping"
        raise _invalid(msg)
    _known(value, frozenset(names), f"{what} option")
    out = []
    for name in names:
        if name not in value:
            msg = f"`{what}` needs `{name}`"
            raise _invalid(msg)
        out.append(_num(value[name]))
    return ",".join(out)


def _list(values: object, length: int, name: str) -> str:
    if not isinstance(values, (tuple, list)) or len(values) != length:
        msg = f"`{name}` takes {length} numbers"
        raise _invalid(msg)
    return ",".join(_num(v) for v in values)


def _occluders(value: object, *, random: bool) -> list[str]:
    if value is None:
        return []
    if isinstance(value, (list, tuple)) and not (
        random and len(value) == 2 and not isinstance(value[0], Mapping)  # noqa: PLR2004
    ):
        lines = []
        for o in value:
            if not isinstance(o, Mapping):
                msg = "`occluders` takes a list of mappings"
                raise _invalid(msg)
            _known(o, frozenset({"kind", "at", "size"}), "occluder option")
            if "kind" not in o or "at" not in o:
                msg = "an occluder needs `kind` and `at`"
                raise _invalid(msg)
            x, y = o["at"]
            size = _num(o.get("size", 1))
            lines.append(f"occluder={_text(o['kind'])},{_num(x)},{_num(y)},{size}")
        if random and not lines:
            lines.append("occluders=0")
        return lines
    if not random:
        msg = "`occluders` must be a list; use random_scene() to draw them"
        raise _invalid(msg)
    return [f"occluders={_draw(value)}"]


def _bottle(value: object) -> list[str]:
    if value is None:
        return []
    if isinstance(value, str):
        return [f"bottle={_color(value)}"]
    if not isinstance(value, Mapping):
        msg = "`bottle` must be a color or a mapping"
        raise _invalid(msg)
    _known(
        value,
        frozenset({"color", "cap", *(k for k, _ in _BOTTLE_KEYS)}),
        "bottle option",
    )
    if "color" not in value:
        msg = "`bottle` needs `color`"
        raise _invalid(msg)
    lines = [f"bottle={_color(value['color'])}"]
    if "cap" in value:
        lines.append(f"cap={_color(value['cap'])}")
    lines += [
        f"{name}={_num(value[key])}" for key, name in _BOTTLE_KEYS if key in value
    ]
    return lines


def _known(
    options: Mapping[str, object], allowed: frozenset[str], what: str = "option"
) -> None:
    """Reject misspelt options, which would otherwise be ignored."""
    for key in options:
        if key not in allowed:
            msg = f"unknown {what} {key!r}"
            raise _invalid(msg)


def _structured(code: Code, *, random: bool) -> list[str]:
    """Lines of the options that take lists or small mappings."""
    lines = []
    for key, count in (("damage_mix", 6), ("halftone_angles", 4)):
        if (v := getattr(code, key)) is not None:
            lines.append(f"{key}={_list(v, count, key)}")
    if code.specular is not None:
        if random:
            sp = code.specular
            _known(sp, frozenset(_SPECULAR), "specular option")
            lines.append(
                "specular=" + ",".join(_draw(sp.get(n, "auto")) for n in _SPECULAR)
            )
        else:
            lines.append(f"specular={_parts(code.specular, 'specular', _SPECULAR)}")
    return [*lines, *_occluders(code.occluders, random=random), *_bottle(code.bottle)]


def _placement(code: Code, *, random: bool) -> list[str]:
    lines = []
    if code.at is not None:
        lines.append(f"at={_num(code.at[0])},{_num(code.at[1])}")
    elif not random:
        msg = "a code in a scene needs `at`; random_scene() places it"
        raise _invalid(msg)
    if code.tilt is not None:
        if len(code.tilt) != 2:  # noqa: PLR2004
            msg = "`tilt` takes 2 values"
            raise _invalid(msg)
        draw = _draw if random else _num
        lines.append(f"tilt={draw(code.tilt[0])},{draw(code.tilt[1])}")
    return lines


def _random_only(code: Code) -> list[str]:
    """Lines of the options only the random layer knows."""
    lines = [
        f"{key}={_num(v)}"
        for key in _RANDOM_NUMBERS
        if (v := getattr(code, key, None)) is not None
    ]
    if (kind := getattr(code, "occluder_kind", None)) is not None:
        lines.append(f"occluder_kind={_text(kind)}")
    return lines


def _code(code: Code, *, random: bool) -> list[str]:  # noqa: C901
    _known(code.options, SymbolOptions.__optional_keys__)
    lines = _symbol(code.format, code.data, code.options)
    lines += _placement(code, random=random)
    lines += _structured(code, random=random)
    for key in _CODE_DRAWS:
        if (v := getattr(code, key)) is not None:
            lines.append(f"{key}={_draw(v) if random else _num(v)}")
    for key in _CODE_NUMBERS:
        if (v := getattr(code, key)) is not None:
            lines.append(f"{key}={_num(v)}")
    if code.seed is not None:
        lines.append(f"seed={_seed(code.seed)}")
    if random:
        lines += _random_only(code)
    lines += _print(code.human_readable, code.guard_bars, code.asterisks)
    if _flag(code.mirror, "mirror"):
        lines.append("mirror=1")
    if _flag(code.invert, "invert"):
        lines.append("invert=1")
    for key, convert in _CODE_STRINGS:
        if (v := getattr(code, key)) is not None:
            lines.append(f"{key}={convert(v)}")
    if code.quiet_zone is not None:
        lines.append(_quiet_zone(code.quiet_zone))
    return lines


def _image(meta: dict[str, Any], data: bytes) -> WrittenImage:
    return WrittenImage(meta["width"], meta["height"], meta["channels"], data)


_lock = threading.Lock()
_lib: c.CDLL | None = None


def library_path(library_dir: str | os.PathLike[str] | None = None) -> Path:
    """Locate the writer in ``library_dir``, ``TAPIRSCAN_LIBRARY_DIR`` or the wheel."""
    directory = library_dir or os.environ.get("TAPIRSCAN_LIBRARY_DIR")
    folder = (
        Path(directory) if directory else Path(__file__).resolve().parent / "_native"
    )
    name = (
        "tapirscan_write.dll"
        if sys.platform == "win32"
        else "libtapirscan_write.dylib"
        if sys.platform == "darwin"
        else "libtapirscan_write.so"
    )
    return folder.expanduser().resolve() / name


def _library() -> c.CDLL:
    global _lib  # noqa: PLW0603
    with _lock:
        if _lib is None:
            path = library_path()
            if not path.is_file():
                msg = (
                    f"Missing {path}. Install a platform wheel, or build it with "
                    "scripts/build_writer.py --native and set TAPIRSCAN_LIBRARY_DIR."
                )
                raise FileNotFoundError(msg)
            lib = c.CDLL(str(path))
            lib.tw_abi_version.restype = c.c_uint32
            if (abi := lib.tw_abi_version()) != WRITE_ABI_VERSION:
                msg = f"Writer ABI {abi} from {path}; expected {WRITE_ABI_VERSION}"
                raise RuntimeError(msg)
            lib.tw_run.argtypes = [c.c_char_p, c.c_size_t, c.c_char_p, c.c_size_t]
            lib.tw_run.restype = c.c_int32
            for name in ("tw_meta_ptr", "tw_data_ptr"):
                getattr(lib, name).restype = c.c_void_p
            for name in ("tw_meta_len", "tw_data_len"):
                getattr(lib, name).restype = c.c_size_t
            _lib = lib
        return _lib


def _run(lines: list[str], pixels: bytes = b"") -> tuple[dict[str, Any], bytes]:
    lib = _library()
    request = "\n".join(lines).encode()
    # Results live in thread-local storage, so each thread reads its own.
    status = lib.tw_run(request, len(request), pixels, len(pixels))
    meta = c.string_at(lib.tw_meta_ptr(), lib.tw_meta_len()).decode()
    if status:
        error = json.loads(meta)
        raise WriteError(error["code"], error["message"])
    data = c.string_at(lib.tw_data_ptr(), lib.tw_data_len())
    return json.loads(meta), data


__all__ = [
    "WRITE_FORMATS",
    "Bottle",
    "ClutterBackground",
    "Code",
    "CodeTruth",
    "DamageKind",
    "Draw",
    "EncodedSymbol",
    "EyeShape",
    "Glare",
    "GradientBackground",
    "ImageBackground",
    "Logo",
    "ModuleShape",
    "Occluder",
    "OccluderKind",
    "RandomCode",
    "RandomScene",
    "RandomSpecular",
    "RenderOptions",
    "Scene",
    "SceneBackground",
    "SceneEffects",
    "SolidBackground",
    "Specular",
    "SymbolOptions",
    "TextureBackground",
    "TransparentBackground",
    "Variant",
    "VerifyContrast",
    "VerifyFailure",
    "VerifyOptions",
    "VerifyResult",
    "WriteError",
    "WriteErrorCode",
    "WriteFormat",
    "WrittenImage",
    "encode",
    "image",
    "library_path",
    "payload",
    "random_scene",
    "scene",
    "svg",
    "verify",
]
