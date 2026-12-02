"""Barcode generation and synthetic test images.

The writer is a separate native library (``libtapirscan_write``) next to the
scanner's; importing this module never loads the scanner.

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
from numbers import Integral
from pathlib import Path
from typing import TYPE_CHECKING, Any, Literal, TypedDict

from typing_extensions import Unpack

if TYPE_CHECKING:
    from collections.abc import Mapping

    from .inputs import PixelImage

ABI_VERSION = 1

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


class SymbolOptions(TypedDict, total=False):
    """Encoder options.

    Ranges, and for ``ecc``, ``rows`` and ``columns`` the unit, depend on the
    format; an option the format (or variant) does not use raises
    ``ValueError`` instead of being ignored.

    ``ecc``: QR 0-3 (L, M, Q, H), Micro QR 0-2, rMQR 1 (M) or 3 (H), PDF417 0-8,
    Aztec minimum check-word percentage, Han Xin 1-4. ``version``: QR 1-40,
    Micro QR 1-4, Han Xin 1-84. ``layers``: Aztec 1-4 compact, 1-32 full.
    ``rows``/``columns``: PDF417 3-90 x 1-30 and MicroPDF417 4-44 x 1-4 codewords,
    Data Matrix and rMQR in modules; ``columns`` is also DotCode width in dots
    and DataBar Expanded segments per row. ``mask``: QR 0-7, Micro QR 0-3,
    Han Xin 0-3, DotCode 0-7. ``mode``: MaxiCode 2-6. ``check_digits``: Code 39,
    ITF, Codabar, Industrial/IATA/Matrix 2 of 5 take 0 or 1, Code 11 0-2.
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
    """Encoder options plus drawing: colours are hex ``RRGGBB`` or ``RRGGBBAA``.

    Gray images use the luma of the colour and ignore alpha.
    """

    module_size: float
    quiet_zone: QuietZone
    bar_height: int
    rotate: float
    """Clockwise degrees; the canvas grows to fit, corners use ``background``."""
    foreground: str
    background: str


@dataclass(frozen=True)
class EncodedSymbol:
    """Module grid without the quiet zone; ``modules`` holds one byte per module."""

    format: str
    text: str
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

    def pixel_image(self) -> PixelImage:
        """Scanner input: ``tapirscan.scan(img.pixel_image())``."""
        from .inputs import PixelImage  # noqa: PLC0415

        return PixelImage(
            self.data, width=self.width, height=self.height, channels=self.channels
        )


@dataclass
class Code:
    """One code placed in a scene; unset distortions stay off unless ``random``."""

    format: str
    data: Payload
    at: tuple[float, float] | None = None
    module_px: float | None = None
    rotate: float | None = None
    tilt: tuple[float, float] | None = None
    distance: float | None = None
    curve: float | None = None
    warp: float | None = None
    mirror: bool = False
    invert: bool = False
    foreground: str | None = None
    background: str | None = None
    """Label colour, or ``"none"`` for ink straight on the scene background."""
    contrast: float | None = None
    print_growth: float | None = None
    quiet_zone: QuietZone | None = None
    bar_height: int | None = None
    damage: float | None = None
    occlude: int | None = None
    halftone: float | None = None
    shine: float | None = None
    """0-1: glossy surface with a specular stripe (along the bottle when curved)."""
    random: float | None = None
    options: SymbolOptions = field(default_factory=SymbolOptions)


@dataclass(frozen=True)
class CodeTruth:
    """Ground truth of one code in a scene; corners are TL, TR, BR, BL in pixels.

    ``margin`` is the readability margin of the weakest intact module, sampled
    on the final image at the module centre (1 clean, 0 on the threshold,
    negative wrong; linear codes: best of five scan lines; -1 when nothing is
    visible), ``margin_p5`` its 5th percentile, ``errors`` the share of module
    centres on the wrong side (damage and occlusion included) and ``contrast``
    the mean light minus mean dark level in 8-bit levels.
    """

    format: str
    text: str
    corners: tuple[tuple[float, float], ...]
    module_px: float
    element_px: float
    mirrored: bool
    inverted: bool
    margin: float
    margin_p5: float
    errors: float
    contrast: float


@dataclass(frozen=True)
class Scene:
    """A synthetic image and the codes in it."""

    image: WrittenImage
    codes: tuple[CodeTruth, ...]
    decoys: tuple[tuple[tuple[float, float], ...], ...] = ()
    """Corners of each decoy patch: places where a reader should find nothing."""


EFFECTS = (
    "gradient",
    "vignette",
    "shadow",
    "glare",
    "defocus",
    "blur",
    "motion_blur",
    "motion_angle",
    "downsample",
    "noise",
    "shot_noise",
    "salt_pepper",
    "gamma",
    "jpeg_quality",
)


def encode(
    format: str,  # noqa: A002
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
    format: str,  # noqa: A002
    data: Payload,
    *,
    channels: Literal[1, 4] = 1,
    **options: Unpack[RenderOptions],
) -> WrittenImage:
    """Encode and draw at ``module_size`` pixels per module (fractional is fine)."""
    _known(options, RenderOptions.__optional_keys__)
    if channels not in (1, 4):
        msg = f"channels must be 1 or 4, got {channels!r}"
        raise ValueError(msg)
    op = "op=gray" if channels == 1 else "op=rgba"
    meta, out = _run([op, *_symbol(format, data, options), *_render(options)])
    return _image(meta, out)


def svg(format: str, data: Payload, **options: Unpack[RenderOptions]) -> str:  # noqa: A002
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
    background: str | WrittenImage | Any | None = None,  # noqa: ANN401
    random_effects: float | None = None,
    decoys: int = 0,
    **effects: float,
) -> Scene:
    """Draw codes with distortions onto a canvas, repeatable by ``seed``.

    The same arguments give the same image with the same writer library.

    ``background`` is ``"solid:RRGGBB"``, ``"gradient:RRGGBB,RRGGBB"``,
    ``"texture:RRGGBB,amount"``, ``"clutter"``, or a photo to draw on: a
    `WrittenImage`, a ``uint8`` NumPy array (H x W, H x W x 3 or 4) or a Pillow
    image, scaled to cover. Pass the photo's size to keep it unscaled.
    Keyword ``effects`` are the whole-image effects in `EFFECTS`;
    ``random_effects`` (0-1) draws the unset ones at random. ``decoys`` adds that
    many barcode-like patches that are not codes, away from the codes.
    """
    lines = [
        "op=scene",
        f"width={_num(width)}",
        f"height={_num(height)}",
        f"seed={int(seed)}",
    ]
    if color:
        lines.append("colour=1")
    if decoys:
        lines.append(f"decoys={int(decoys)}")
    if random_effects is not None:
        lines.append(f"random_effects={_num(random_effects)}")
    pixels = b""
    if background is not None and not isinstance(background, str):
        w, h, ch, pixels = _photo(background)
        lines += [
            "background=image",
            f"image_width={w}",
            f"image_height={h}",
            f"image_channels={ch}",
        ]
    elif background is not None:
        lines.append(f"background={_text(background)}")
    for key, value in effects.items():
        if key not in EFFECTS:
            msg = f"unknown effect {key!r}; expected one of {', '.join(EFFECTS)}"
            raise TypeError(msg)
        lines.append(f"{key}={_num(value)}")
    for code in codes:
        lines += ["code", *_code(code)]
    meta, out = _run(lines, pixels)
    truths = tuple(
        CodeTruth(
            format=t["format"],
            text=t["text"],
            corners=tuple((float(x), float(y)) for x, y in t["corners"]),
            module_px=t["module_px"],
            element_px=t["element_px"],
            mirrored=t["mirrored"],
            inverted=t["inverted"],
            margin=t["margin"],
            margin_p5=t["margin_p5"],
            errors=t["errors"],
            contrast=t["contrast"],
        )
        for t in meta["codes"]
    )
    quads = tuple(tuple(tuple(p) for p in q) for q in meta.get("decoys", ()))
    return Scene(image=_image(meta, out), codes=truths, decoys=quads)


def _num(value: float) -> str:
    if isinstance(value, bool) or not math.isfinite(value):
        msg = f"expected a finite number, got {value!r}"
        raise ValueError(msg)
    # NumPy scalars and fractions too: Integral as an integer, else a float.
    return str(int(value)) if isinstance(value, Integral) else repr(float(value))


def _text(value: str) -> str:
    if "\n" in value or "\r" in value:
        msg = "option values cannot contain line breaks"
        raise ValueError(msg)
    return value


_COLOUR = re.compile(r"#?[0-9a-fA-F]{6}([0-9a-fA-F]{2})?")


def _colour(value: str) -> str:
    if not _COLOUR.fullmatch(value):
        msg = f"colour must be RRGGBB or RRGGBBAA: {value!r}"
        raise ValueError(msg)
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
    raise TypeError(msg)


def _symbol(format: str, data: Payload, o: SymbolOptions) -> list[str]:  # noqa: A002
    raw = data.encode() if isinstance(data, str) else bytes(data)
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
    lines += [f"{k}=1" for k, v in flags.items() if v]
    if (compact := o.get("compact")) is not None:
        lines.append(f"compact={int(bool(compact))}")
    texts = {
        "shape": o.get("shape"),
        "add_on": o.get("add_on"),
        "primary": o.get("primary"),
        "composite": o.get("composite"),
        "variant": o.get("variant"),
    }
    lines += [f"{k}={_text(v)}" for k, v in texts.items() if v is not None]
    if (sa := o.get("structured_append")) is not None:
        lines.append("structured_append=" + ",".join(_num(v) for v in sa))
    return lines


def _quiet_zone(q: QuietZone) -> str:
    return "quiet_zone=" + ",".join(
        _num(v) for v in ((q,) if isinstance(q, int) else q)
    )


def _render(o: RenderOptions) -> list[str]:
    lines = []
    if (size := o.get("module_size")) is not None:
        lines.append(f"module_size={_num(size)}")
    if (q := o.get("quiet_zone")) is not None:
        lines.append(_quiet_zone(q))
    if (h := o.get("bar_height")) is not None:
        lines.append(f"bar_height={_num(h)}")
    if (r := o.get("rotate")) is not None:
        lines.append(f"rotate={_num(r)}")
    colours = ("foreground", "background")
    lines += [f"{k}={_colour(str(v))}" for k in colours if (v := o.get(k)) is not None]
    return lines


_CODE_NUMBERS = (
    "module_px",
    "rotate",
    "distance",
    "curve",
    "warp",
    "contrast",
    "print_growth",
    "bar_height",
    "damage",
    "occlude",
    "halftone",
    "shine",
    "random",
)


def _known(options: Mapping[str, object], allowed: frozenset[str]) -> None:
    """Reject misspelt options, which would otherwise be ignored."""
    for key in options:
        if key not in allowed:
            msg = f"unknown option {key!r}"
            raise TypeError(msg)


def _code(code: Code) -> list[str]:
    _known(code.options, SymbolOptions.__optional_keys__)
    lines = _symbol(code.format, code.data, code.options)
    if code.at is not None:
        lines.append(f"at={_num(code.at[0])},{_num(code.at[1])}")
    if code.tilt is not None:
        lines.append(f"tilt={_num(code.tilt[0])},{_num(code.tilt[1])}")
    for key in _CODE_NUMBERS:
        if (v := getattr(code, key)) is not None:
            lines.append(f"{key}={_num(v)}")
    if code.mirror:
        lines.append("mirror=1")
    if code.invert:
        lines.append("invert=1")
    if code.foreground is not None:
        lines.append(f"foreground={_colour(code.foreground)}")
    if code.background is not None:
        bg = "none" if code.background == "none" else _colour(code.background)
        lines.append(f"background={bg}")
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
            if (abi := lib.tw_abi_version()) != ABI_VERSION:
                msg = f"Writer ABI {abi} from {path}; expected {ABI_VERSION}"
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
        raise ValueError(meta)
    data = c.string_at(lib.tw_data_ptr(), lib.tw_data_len())
    return json.loads(meta), data


__all__ = [
    "EFFECTS",
    "Code",
    "CodeTruth",
    "EncodedSymbol",
    "RenderOptions",
    "Scene",
    "SymbolOptions",
    "Variant",
    "WrittenImage",
    "encode",
    "image",
    "library_path",
    "scene",
    "svg",
]
