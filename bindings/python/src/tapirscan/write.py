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
from dataclasses import dataclass, field
from numbers import Integral, Real
from pathlib import Path
from typing import TYPE_CHECKING, Any, Literal, TypedDict

from typing_extensions import Unpack

from ._write_registry import (
    WRITE_ABI_VERSION,
    WRITE_FORMATS,
    WriteErrorCode,
    WriteFormat,
)

if TYPE_CHECKING:
    from collections.abc import Callable, Mapping

    from .inputs import PixelImage


class WriteError(ValueError):
    """A payload or option the writer rejects, from the library or this binding."""

    def __init__(self, code: WriteErrorCode, message: str) -> None:
        """Keep the stable `code` beside the message."""
        super().__init__(message)
        self.code: WriteErrorCode = code


def _invalid(message: str) -> WriteError:
    """Binding-side checks report the same code as the library's."""
    return WriteError("invalid_option", message)


Payload = str | bytes | bytearray | memoryview
QuietZone = int | tuple[int, int, int, int]
# Application variant of a base format (case-insensitive; "NVE18" = "SSCC18").
# The symbol keeps the base format: ITF14, Leitcode, Identcode over ITF; LOGMARS,
# VIN over Code39; UPUS10, DPD, SSCC18, EAN14 over Code128; HIBC over Code39,
# Code128, DataMatrix, QRCode, PDF417, MicroPDF417, Aztec; UPNQR over QRCode;
# Mailmark2D over DataMatrix; Truncated, Stacked, StackedOmni over DataBar; Rune
# over Aztec.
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
OccluderKind = Literal["mixed", "sticker", "tape", "finger", "dirt"]
"""What covers a code; ``"mixed"`` (default) draws from the other kinds."""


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
    version: int
    layers: int
    rows: int
    columns: int
    mask: int
    eci: int
    gs1: bool
    gs1_strict: bool
    shape: Literal["auto", "square", "rectangular"]
    dmre: bool
    compact: bool
    mode: int
    check_digits: int
    add_on: str
    reader_init: bool
    structured_append: tuple[int, int, int]
    primary: str
    multibyte: bool
    composite: str
    composite_type: int
    variant: Variant
    bearer: int


class RenderOptions(SymbolOptions, total=False):
    """Encoder options plus drawing: colors are hex ``RRGGBB`` or ``RRGGBBAA``.

    Gray images use the luma of the color and ignore alpha.
    """

    module_size: float
    """Pixels per module, above 0 (default 4); fractional sizes are anti-aliased."""
    width: int
    """Exact width in pixels of the final image, after ``rotate``. With only one
    of ``width`` and ``height`` the other follows the symbol's aspect ratio. With
    both, a linear code at a quarter-turn rotation gets the module size from
    ``width`` and bars that fill the remaining height (less text and guard bar
    extension); any other symbol or angle is drawn as large as fits with square
    modules and centred, and the rest of the image is ``background``. An error
    together with ``module_size`` or ``bar_height``, and when the module size
    would be under 1 pixel (turn a tall, narrow request with ``rotate``)."""
    height: int
    """Exact height in pixels of the final image; see ``width``."""
    snap: bool
    """With ``width`` or ``height``: use a whole number of pixels per module
    (rounded down, from 1)."""
    quiet_zone: QuietZone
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
    background: str


@dataclass(frozen=True)
class EncodedSymbol:
    """Module grid without the quiet zone; ``modules`` holds one byte per module.

    ``text`` is what a reader returns. ``printed`` is the human-readable text
    drawn with ``human_readable``, which can differ: GS1 application identifiers
    in parentheses, groups separated by spaces; empty for symbols without a
    printed line. ``quiet_zone`` is the format's, without printed text.
    """

    format: WriteFormat
    text: str
    printed: str
    kind: Literal["matrix", "linear", "four_state", "hexagonal", "dots"]
    grid_width: int
    grid_height: int
    modules_wide: float
    modules_high: float
    quiet_zone: tuple[int, int, int, int]
    modules: bytes = field(repr=False)
    variant: Variant | None = None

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
    height: int
    channels: Literal[1, 4]
    data: bytes = field(repr=False)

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


@dataclass
class Code:
    """One code placed in a scene; unset distortions stay off unless ``random``.

    Ranges are inclusive; `scene` raises `WriteError` for values outside them.
    """

    format: WriteFormat
    data: Payload
    at: tuple[float, float] | None = None
    """Centre in pixels; unset places the code where it fits."""
    module_px: float | None = None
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
    invert: bool = False
    foreground: str | None = None
    """Ink color."""
    background: str | None = None
    """Label color, or ``"none"`` for ink straight on the scene background."""
    contrast: float | None = None
    """0-1: contrast between ink and label (default 1, the colors as given)."""
    print_growth: float | None = None
    """-1 to 1: print gain (positive) or loss in modules."""
    quiet_zone: QuietZone | None = None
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
    occluders: int | None = None
    """0-20: number of things in front of the code, of kind ``occluder_kind``."""
    occluder_kind: OccluderKind | None = None
    occluder_size: float | None = None
    """0.1-5: size factor of the occluders (default 1)."""
    occluder_at: tuple[float, float] | None = None
    """Where the occluders sit, in shares of the symbol ((0, 0) top left, (1, 1)
    bottom right), each -5 to 5; unset picks random places. A finger reaches in
    from the nearest label edge with its tip there."""
    halftone: float | None = None
    """0-10: halftone screen period in modules (0 = solid ink)."""
    screen: float | None = None
    """0-10: shown on a display, pixel pitch in modules (0 = printed)."""
    shine: float | None = None
    """0-1: glossy surface with a specular stripe (along the bottle when curved)."""
    grain: float | None = None
    """0-1: paper grain, mottling and fibres of the label (needs a label)."""
    rough_edges: float | None = None
    """0-1: ragged ink edges, ink bleeding and breaking along the paper's fibres."""
    fade: float | None = None
    """0-1: faded, uneven ink in soft patches and mottles."""
    bottle: str | None = None
    """Opaque bottle color ``RRGGBB``, drawn around the label; needs a ``curve``
    of at least 1."""
    off_canvas: float | None = None
    """Share (0-1) of a randomly placed code's width and height allowed off canvas."""
    random: float | None = None
    """0-1: random tilt, curve, warp, crumple, contrast, print growth, damage,
    occluders and shine of this strength, for those left unset (any value you set
    wins, 0 included); never rotates."""
    options: SymbolOptions = field(default_factory=SymbolOptions)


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
    text: str
    printed: str
    corners: tuple[tuple[float, float], ...]
    outline: tuple[tuple[float, float], ...]
    covered: float
    module_px: float
    element_px: float
    mirrored: bool
    inverted: bool
    margin: float
    margin_p5: float
    errors: float
    contrast: float
    visible: float


@dataclass(frozen=True)
class Scene:
    """A synthetic image and the codes in it."""

    image: WrittenImage
    """RGBA with a real alpha channel on a transparent background; see `flatten`."""
    codes: tuple[CodeTruth, ...]
    decoys: tuple[tuple[tuple[float, float], ...], ...] = ()
    """Corners of each decoy patch: places where a reader should find nothing."""


class SceneEffects(TypedDict, total=False):
    """Whole-image camera and print effects; 0 or absent means off.

    Ranges are inclusive; `scene` raises `WriteError` for values outside them.
    """

    gradient: float
    """0-1: uneven illumination, a linear brightness ramp."""
    vignette: float
    """0-1: darkening towards the corners."""
    shadow: float
    """0-1: a soft-edged shadow across part of the image."""
    glare: float
    """0-1: bright specular glare spots."""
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
    white_balance: float
    """0-1: warm or cool cast with a green or magenta tint (color scenes only)."""


class SolidBackground(TypedDict):
    """One opaque color."""

    type: Literal["solid"]
    color: str


# "from" is a keyword, so this one uses the functional syntax.
GradientBackground = TypedDict(
    "GradientBackground", {"type": Literal["gradient"], "from": str, "to": str}
)
"""A linear blend between two opaque colors at a random angle."""


class TextureBackground(TypedDict, total=False):
    """A color modulated by smooth noise; `amount` 0-1 is the depth."""

    type: Literal["texture"]
    color: str
    amount: float


class ClutterBackground(TypedDict):
    """Random shapes and lines over a texture."""

    type: Literal["clutter"]


class TransparentBackground(TypedDict):
    """No background: an RGBA image with a real alpha channel, also for gray scenes."""

    type: Literal["transparent"]


class ImageBackground(TypedDict):
    """A caller-supplied image, scaled to cover the scene."""

    type: Literal["image"]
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
"""Scene background, as in JavaScript; scene colors are opaque ``RRGGBB``."""

_BACKGROUNDS: dict[str, frozenset[str]] = {
    "solid": frozenset({"type", "color"}),
    "gradient": frozenset({"type", "from", "to"}),
    "texture": frozenset({"type", "color", "amount"}),
    "clutter": frozenset({"type"}),
    "image": frozenset({"type", "image"}),
    "transparent": frozenset({"type"}),
}


def encode(
    format: WriteFormat,  # noqa: A002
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
    format: WriteFormat,  # noqa: A002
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
    meta, out = _run([op, *_symbol(format, data, options), *_render(options)])
    return _image(meta, out)


def svg(format: WriteFormat, data: Payload, **options: Unpack[RenderOptions]) -> str:  # noqa: A002
    """Encode to an SVG document; ``module_size`` is a module's size in user units."""
    _known(options, RenderOptions.__optional_keys__)
    _, out = _run(["op=svg", *_symbol(format, data, options), *_render(options)])
    return out.decode()


def scene(  # noqa: PLR0913
    width: int,
    height: int,
    codes: list[Code],
    *,
    seed: int = 0,
    color: bool = False,
    background: SceneBackground | None = None,
    random_effects: float | None = None,
    effects: SceneEffects | None = None,
    decoys: int = 0,
) -> Scene:
    """Draw codes with distortions onto a canvas, repeatable by ``seed``.

    The same arguments give the same image with the same writer library.

    ``background`` is ``{"type": "solid", "color": "RRGGBB"}``,
    ``{"type": "gradient", "from": ..., "to": ...}``,
    ``{"type": "texture", "color": ..., "amount": 0.3}``, ``{"type": "clutter"}``,
    ``{"type": "transparent"}`` (an RGBA image with a real alpha channel)
    or ``{"type": "image", "image": photo}`` to draw on a photo (see
    `ImageBackground`); pass the photo's size to keep it unscaled. ``effects``
    are the whole-image effects; ``random_effects`` (0-1) draws the ones not in
    ``effects`` at random. ``decoys`` (0-255) adds up to that many barcode-like
    patches that are not codes, away from the codes: only as many as find room,
    listed in `Scene.decoys`.
    """
    lines = [
        "op=scene",
        f"width={_num(width)}",
        f"height={_num(height)}",
        f"seed={_num(seed)}",
    ]
    if _flag(color, "color"):
        lines.append("color=1")
    if decoys != 0:
        lines.append(f"decoys={_num(decoys)}")
    if random_effects is not None:
        lines.append(f"random_effects={_num(random_effects)}")
    pixels = b""
    if background is not None:
        bg_lines, pixels = _background(background)
        lines += bg_lines
    if effects is not None:
        _known(effects, SceneEffects.__optional_keys__, "effect")
        lines += [f"{k}={_num(v)}" for k, v in effects.items()]
    for code in codes:
        lines += ["code", *_code(code)]
    meta, out = _run(lines, pixels)
    truths = tuple(
        CodeTruth(
            format=t["format"],
            text=t["text"],
            printed=t["printed"],
            corners=tuple((float(x), float(y)) for x, y in t["corners"]),
            outline=tuple((float(x), float(y)) for x, y in t["outline"]),
            covered=t["covered"],
            module_px=t["module_px"],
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
            value = f"gradient:{_color(b['from'])},{_color(b['to'])}"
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


def _quiet_zone(q: QuietZone) -> str:
    return "quiet_zone=" + ",".join(
        _num(v) for v in (q if isinstance(q, (tuple, list)) else (q,))
    )


def _render(o: RenderOptions) -> list[str]:
    lines = []
    if (size := o.get("module_size")) is not None:
        lines.append(f"module_size={_num(size)}")
    lines += [
        f"{k}={_num(v)}" for k in ("width", "height") if (v := o.get(k)) is not None
    ]
    if _flag(o.get("snap"), "snap"):
        lines.append("snap=1")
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
    "module_px",
    "rotate",
    "distance",
    "curve",
    "warp",
    "crumple",
    "contrast",
    "print_growth",
    "bar_height",
    "damage",
    "occluders",
    "occluder_size",
    "halftone",
    "screen",
    "shine",
    "grain",
    "rough_edges",
    "fade",
    "off_canvas",
    "random",
)


def _label_color(value: object) -> str:
    return "none" if value == "none" else _color(value)


_CODE_STRINGS: tuple[tuple[str, Callable[[Any], str]], ...] = (
    ("foreground", _color),
    ("background", _label_color),
    ("bottle", _color),
    ("damage_kind", _text),
    ("occluder_kind", _text),
)


def _known(
    options: Mapping[str, object], allowed: frozenset[str], what: str = "option"
) -> None:
    """Reject misspelt options, which would otherwise be ignored."""
    for key in options:
        if key not in allowed:
            msg = f"unknown {what} {key!r}"
            raise _invalid(msg)


def _code(code: Code) -> list[str]:
    _known(code.options, SymbolOptions.__optional_keys__)
    lines = _symbol(code.format, code.data, code.options)
    pairs = (("at", code.at), ("tilt", code.tilt), ("occluder_at", code.occluder_at))
    for key, pair in pairs:
        if pair is not None:
            lines.append(f"{key}={_num(pair[0])},{_num(pair[1])}")
    for key in _CODE_NUMBERS:
        if (v := getattr(code, key)) is not None:
            lines.append(f"{key}={_num(v)}")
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
    "ClutterBackground",
    "Code",
    "CodeTruth",
    "DamageKind",
    "EncodedSymbol",
    "GradientBackground",
    "ImageBackground",
    "OccluderKind",
    "RenderOptions",
    "Scene",
    "SceneBackground",
    "SceneEffects",
    "SolidBackground",
    "SymbolOptions",
    "TextureBackground",
    "TransparentBackground",
    "Variant",
    "WriteError",
    "WriteErrorCode",
    "WriteFormat",
    "WrittenImage",
    "encode",
    "image",
    "library_path",
    "scene",
    "svg",
]
