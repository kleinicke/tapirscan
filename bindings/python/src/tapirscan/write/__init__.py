"""Make barcodes, and test images that contain them.

`image` and `svg` draw one barcode, `payload` has the texts of Wi-Fi logins, contacts
and payments, and `scenes` draws barcodes as a camera would see them. A rejected payload
or option raises `WriteError`.

Example:
    >>> from tapirscan import write
    >>> login = write.payload.wifi(ssid="Cafe", password="correct horse")
    >>> write.image("QRCode", login, module_size=8).save("wifi.png")

"""

from __future__ import annotations

import math
import os  # noqa: TC003 - typing.get_type_hints() resolves these annotations.
import re
import sys
from dataclasses import KW_ONLY, dataclass, field, replace
from numbers import Integral, Real
from pathlib import Path
from typing import TYPE_CHECKING, Any, Literal, TypedDict, cast

from tapirscan import _images
from tapirscan._format_registry import FORMAT_BITS, BarcodeFormat
from tapirscan._formats import plain_name, suggestion
from tapirscan._inputs import ImageError, ImageInput, PixelImage

from . import payload
from ._native import WriteError, run
from ._registry import WRITE_FORMATS, WriteErrorCode, WriteFormat

if sys.version_info >= (3, 11):
    from typing import Unpack
elif TYPE_CHECKING:
    from typing_extensions import Unpack

if TYPE_CHECKING:
    from collections.abc import Mapping

    import numpy as np
    import PIL.Image
    from numpy.typing import NDArray

    from tapirscan._results import Mode


def _invalid(message: str) -> WriteError:
    """Binding-side checks report the same code as the library's."""
    return WriteError("invalid_option", message)


Payload = str | bytes | bytearray | memoryview
"""The data of a barcode, as text or as bytes."""
ModuleShape = Literal["square", "rounded", "dots"]
"""The shape of the data modules of a QR Code; `"square"` is the plain code."""
EyeShape = Literal["square", "rounded", "circle"]
"""The shape of the finder patterns (eyes) of a QR Code."""
QuietZone = int | tuple[int, int, int, int]
"""The free space around a code in modules.

It is one whole number, or `(left, right, top, bottom)`."""
Padding = int | tuple[int, int, int, int]
"""The space around the finished image in pixels.

It is one whole number, or `(left, right, top, bottom)`."""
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
"""An application of a format, with its own rules for the data.

The symbol keeps its format: ITF for ITF14, Leitcode and Identcode; Code39 for LOGMARS
and VIN; Code128 for UPUS10, DPD, SSCC18 and EAN14; QRCode for UPNQR, SwissQR and EPCQR;
DataMatrix for Mailmark2D; DataBar for Truncated, Stacked and StackedOmni; Aztec for
Rune. HIBC works with Code39, Code128, DataMatrix, QRCode, PDF417, MicroPDF417 and
Aztec."""


class SymbolOptions(TypedDict, total=False):
    """Encoder options.

    Their ranges depend on the format. An option that the format or variant does not use
    raises `WriteError` instead of being ignored.
    """

    ecc: int | Literal["L", "M", "Q", "H"]
    """Error correction: QR `"L"`, `"M"`, `"Q"` or `"H"` (also 0-3), Micro QR L to Q,
    rMQR M or H, PDF417 0-8, Aztec minimum check-word percentage, Han Xin 1-4."""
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
    """Encode as GS1: Code 128, QR, rMQR, Data Matrix, Aztec, DotCode. The data has its
    application identifiers in brackets, as in `"(01)09501101530003(10)AB12"`. Without
    this option, brackets are plain text."""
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
    """Encoder and drawing options.

    Colors are hex, `RRGGBB` or `RRGGBBAA`.
    """

    module_size: float
    """Pixels per module, above 0 (default 4); fractional sizes are anti-aliased."""
    module_mm: float
    """Physical size of a module in millimetres; needs `dpi` and gives a module
    of `module_mm / 25.4 * dpi` pixels. An error together with `module_size`,
    `width` or `height`. The SVG then also gets its physical width and height
    in millimetres (the `viewBox` stays in pixels)."""
    dpi: float
    """Pixels per inch for `module_mm`; an error without it."""
    width: int
    """Exact width in pixels of the final image, after `rotate`. With only one
    of `width` and `height` the other follows the symbol's aspect ratio. With
    both, a linear code at a quarter-turn rotation gets the module size from
    `width` and bars that fill the remaining height (less text and guard bar
    extension); any other symbol or angle is drawn as large as fits with square
    modules and centred, and the rest of the image is `background`. `padding`
    counts towards it. An error together with `module_size`, `module_mm` or
    `bar_height`, and when the module size would be under 1 pixel (turn a
    tall, narrow request with `rotate`)."""
    height: int
    """Exact height in pixels of the final image; see `width`."""
    snap: bool
    """With `width` or `height`: use a whole number of pixels per module
    (rounded down, from 1)."""
    padding: Padding
    """Pixels of background colour around the finished image, one whole number or
    `(left, right, top, bottom)`: outside the quiet zone, which is in modules,
    and after `rotate`, so left is the left of the image. `width` and
    `height` include it."""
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
    """Clockwise degrees; the canvas grows to fit, corners use `background`."""
    foreground: str
    """Color of the dark modules, `RRGGBB` or `RRGGBBAA` (default `000000`)."""
    background: str
    """Color of the light areas, `RRGGBB` or `RRGGBBAA` (default `ffffff`)."""
    module_shape: ModuleShape
    """QR Code only: shape of the data modules (default `"square"`). A style
    other than the default needs a foreground/background contrast of at least
    3:1."""
    eye_shape: EyeShape
    """QR Code only: shape of the finder patterns (default `"square"`).
    `"square"` is the only shape every reader handles. `"rounded"` and
    `"circle"` are read by Tapirscan, zxing-cpp and zbar but not by OpenCV's
    detectors: use them only when you know the readers."""
    swiss_cross: bool
    """Variant `"SwissQR"` only: draw the Swiss cross (7/46 of the code's side) in
    the middle; not with a `logo`."""
    eye_color: str
    """QR Code only: hex color of the finder patterns (default `foreground`);
    at least 3:1 against `background`."""
    logo: Logo | ImageInput
    """QR Code only: a picture in the middle, such as `"logo.png"`, or a `Logo` with
    its size. The code then has error correction level H unless `ecc` is given, and
    the smallest version that the logo fits in unless `version` is given."""


@dataclass(frozen=True)
class Logo:
    """A picture for the middle of a QR Code, and its size.

    A logo that would hide function patterns or too much of the error correction raises
    `WriteError` when the code is drawn.

    Example:
        >>> logo = Logo("logo.png", size=0.25, round=True)
        >>> image("QRCode", "https://example.com", logo=logo).save("code.png")

    """

    image: ImageInput
    """A path, a file, a Pillow image or an array, as for `tapirscan.scan`; its
    transparent parts show the code."""
    _: KW_ONLY
    size: float = 0.2
    """Its longer side as a share of the symbol's side. A square logo fits up to about
    0.3, or 0.2 with `ecc="M"` and 0.15 with `ecc="L"`."""
    margin: float = 1
    """Clear space around the logo in modules."""
    round: bool = False
    """Cut the logo to a circle."""


@dataclass(frozen=True)
class EncodedSymbol:
    """The grid of a symbol's modules, without the quiet zone."""

    format: WriteFormat
    """Format of the symbol."""
    text: str
    """Text a reader returns."""
    printed: str
    """Human-readable text drawn with `human_readable`; empty for symbols without a
    printed line. It can differ from `text`, with GS1 application identifiers in
    parentheses and groups separated by spaces."""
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
    """Quiet zone the format needs, in modules: left, right, top, bottom. Printed text
    is not included."""
    modules: bytes = field(repr=False)
    """One byte per module, row by row; 1 is dark."""
    variant: Variant | None = None
    """Application variant that was set, or None."""

    def grid(self) -> list[bytes]:
        """Split the grid into rows of `grid_width` bytes; 1 is dark."""
        w = self.grid_width
        return [self.modules[y * w : (y + 1) * w] for y in range(self.grid_height)]


@dataclass(frozen=True)
class WrittenImage:
    """A drawn image, gray or RGBA.

    `img.save("code.png")` writes a PNG, `img.to_pil().save("code.webp")` other types,
    and Jupyter shows the image inline. NumPy takes it as an array, and `tapirscan.scan`
    reads it with its transparent parts on white.
    """

    width: int
    """Width in pixels."""
    height: int
    """Height in pixels."""
    channels: Literal[1, 4]
    """1 (gray) or 4 (RGBA)."""
    data: bytes = field(repr=False)
    """Pixel bytes, row by row."""
    dpi: float | None = None
    """The option `dpi`: pixels per inch, which the PNG file states for printing."""

    @property
    def __array_interface__(self) -> dict[str, Any]:
        """The pixels for NumPy: (height, width) or (height, width, 4) bytes."""
        shape = (self.height, self.width)
        return {
            "version": 3,
            "typestr": "|u1",
            "shape": shape if self.channels == 1 else (*shape, self.channels),
            "data": self.data,
        }

    def png(self) -> bytes:
        """Return the bytes of a PNG file."""
        lines = [
            "op=png",
            f"width={self.width}",
            f"height={self.height}",
            f"channels={self.channels}",
        ]
        if self.dpi is not None:
            lines.append(f"dpi={_num(self.dpi, 'dpi')}")
        return run(lines, self.data)[1]

    def save(self, path: str | os.PathLike[str]) -> None:
        """Write a PNG file.

        Use `svg` for an SVG and `flatten().to_pil().convert("RGB").save` for JPEG.

        Raises:
            ValueError: The name doesn't end in `.png`.

        """
        path = Path(path)
        if path.suffix.lower() != ".png":
            msg = (
                "save() writes PNG files; use svg() for SVG, or "
                'flatten().to_pil().convert("RGB").save() for JPEG'
            )
            raise ValueError(msg)
        path.write_bytes(self.png())

    def to_numpy(self) -> NDArray[np.uint8]:
        """Return a `uint8` array of shape (height, width) or (height, width, 4)."""
        import numpy as np  # noqa: PLC0415

        return np.asarray(self, np.uint8)

    def to_pil(self) -> PIL.Image.Image:
        """Return a Pillow image in mode `L` or `RGBA`."""
        from PIL import Image  # noqa: PLC0415

        mode = "L" if self.channels == 1 else "RGBA"
        return Image.frombytes(mode, (self.width, self.height), self.data)

    def _repr_png_(self) -> bytes:
        return self.png()

    def flatten(self, background: str = "ffffff") -> WrittenImage:
        """Lay the image on an opaque `background` (`RRGGBB`).

        Gray and fully opaque images are returned as they are.
        """
        value = _color(background, "background")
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
        return replace(self, data=bytes(out))

    def pixel_image(self) -> PixelImage:
        """Return the pixels as `tapirscan.scan` reads them, on white.

        Use `flatten` first for another color.
        """
        return PixelImage(
            self.flatten().data,
            width=self.width,
            height=self.height,
            channels=self.channels,
        )


def encode(
    format: WriteFormat | BarcodeFormat,  # noqa: A002
    data: Payload,
    **options: Unpack[SymbolOptions],
) -> EncodedSymbol:
    """Encode text or bytes into the grid of a symbol's modules.

    `image` and `svg` draw it.

    Args:
        format: A name in `WRITE_FORMATS`, such as `"QRCode"`.
        data: What to encode; `payload` builds the texts of logins and contacts.
        options: The `SymbolOptions`, such as `ecc="Q"` for more error correction.

    Raises:
        WriteError: The format can't encode the data, or an option is unknown, out of
            range or not one of the format. It is a `ValueError`.

    Example:
        >>> symbol = encode("QRCode", "https://example.com", ecc="Q")
        >>> symbol.grid_width, symbol.quiet_zone
        (25, (4, 4, 4, 4))

    """
    _known(options, SymbolOptions.__optional_keys__)
    meta, out = run(["op=encode", *_symbol(format, data, options)])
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
    channels: Literal[1, 4] | None = None,
    **options: Unpack[RenderOptions],
) -> WrittenImage:
    """Draw a barcode as an image.

    Args:
        format: A name in `WRITE_FORMATS`, such as `"EAN13"`.
        data: What to encode; `payload` builds the texts of logins and contacts.
        channels: 1 for a gray image, which has the brightness of the colors, or 4 for
            RGBA. None takes RGBA if a color isn't gray or is transparent, or if there
            is a `logo`: give a number if the shape of the array must not change.
        options: The `RenderOptions`, such as `module_size=3` pixels per module.

    Raises:
        WriteError: The format can't encode the data, or an option is unknown, out of
            range or not one of the format. It is a `ValueError`.

    Example:
        >>> image("EAN13", "400638133393", module_size=3).save("label.png")

    """
    _known(options, RenderOptions.__optional_keys__)
    if isinstance(channels, bool) or channels not in (None, 1, 4):
        msg = f"`channels` must be 1 or 4, got {channels!r}"
        raise _invalid(msg)
    op = {None: "op=image", 1: "op=gray", 4: "op=rgba"}[channels]
    style, pixels = _style(options)
    meta, out = run(
        [op, *_symbol(format, data, options), *_render(options), *style], pixels
    )
    return replace(_image(meta, out), dpi=options.get("dpi"))


def svg(
    format: WriteFormat | BarcodeFormat,  # noqa: A002
    data: Payload,
    **options: Unpack[RenderOptions],
) -> str:
    """Draw a barcode as an SVG document.

    Args:
        format: A name in `WRITE_FORMATS`, such as `"QRCode"`.
        data: What to encode; `payload` builds the texts of logins and contacts.
        options: The `RenderOptions`; pixels are the user units of the SVG.

    Raises:
        WriteError: The format can't encode the data, or an option is unknown, out of
            range or not one of the format. It is a `ValueError`.

    Example:
        >>> page = svg("QRCode", "https://example.com", module_shape="rounded")
        >>> page.startswith("<svg")
        True

    """
    _known(options, RenderOptions.__optional_keys__)
    style, pixels = _style(options)
    _, out = run(
        ["op=svg", *_symbol(format, data, options), *_render(options), *style], pixels
    )
    return out.decode()


class VerifyFailure(TypedDict):
    """One render the scanner did not read back as the encoded text."""

    module_size: float
    """Module size in pixels of the failed render."""
    rotate: float
    """Rotation in degrees of the failed render."""
    blur: bool
    """Whether the failed render was blurred."""
    reason: str
    """`"not decoded"`, or `read '<text>'` when it read something else."""


@dataclass(frozen=True)
class VerifyContrast:
    """WCAG contrast ratios (1 to 21), transparent colors taken over white."""

    foreground: float
    """Contrast ratio of the foreground against the background."""
    eye: float
    """Contrast ratio of the finder-pattern color against the background."""


@dataclass(frozen=True)
class VerifyResult:
    """What `verify` found. It is true if every try was read."""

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
    readers do not read (`verify` only tries the Tapirscan scanner)."""

    def __bool__(self) -> bool:
        """Return `ok`."""
        return self.ok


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
    scanner_mode: Mode = "medium",
    **options: Unpack[RenderOptions],
) -> VerifyResult:
    """Draw a barcode small, tilted and blurred, and check that Tapirscan reads it.

    There are 12 tries: 2.5, 3 and 4 pixels per module, upright and turned by 15
    degrees, sharp and blurred. This checks the artwork. It does not replace a test of
    the printed or displayed code with the phones and scanners that it is meant for.

    Args:
        format: As in `image`.
        data: As in `image`. The scanner has to return the same text, or the same bytes
            if this is bytes.
        scanner_mode: The effort of the scans.
        options: As in `image`, without those that set the scale: `module_size`,
            `module_mm`, `dpi`, `width`, `height`, `snap` and `rotate`.

    Raises:
        WriteError: As in `image`, for an option that sets the scale, and for
            `DXFilmEdge`, which Tapirscan doesn't read.

    Example:
        >>> result = verify("QRCode", "https://example.com/menu", module_shape="dots")
        >>> if not result:
        ...     print(result.failures)

    """
    _known(options, RenderOptions.__optional_keys__)
    for key in _FIXED_BY_VERIFY:
        if key in options:
            msg = f"`{key}` is set by verify"
            raise _invalid(msg)
    symbol = {k: v for k, v in options.items() if k in SymbolOptions.__optional_keys__}
    code = encode(format, data, **cast("SymbolOptions", symbol))
    if code.format not in FORMAT_BITS:
        msg = f"Tapirscan doesn't read {code.format}"
        raise WriteError(code="unsupported", message=msg)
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
    from tapirscan import Scanner  # noqa: PLC0415

    scanner = Scanner(mode=scanner_mode, formats=cast("Any", code.format))
    failures: list[VerifyFailure] = []
    for (size, rotate, blur), pixels in zip(tries, drawn, strict=True):
        found = scanner.scan(pixels)
        if code.text in found.values or (
            not isinstance(data, str)
            and bytes(data) in [barcode.payload_bytes for barcode in found]
        ):
            continue
        texts = found.values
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
    if code.format == "QRCode" and options.get("eye_shape", "square") != "square":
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
    """Composite a hex color over `base` (RGB 0-255)."""
    raw = bytes.fromhex(_color(color, "color").ljust(8, "f"))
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


def _num(value: object, name: str) -> str:
    # NumPy scalars and fractions are Real too; bools and strings are not numbers.
    if (
        isinstance(value, bool)
        or not isinstance(value, Real)
        or not math.isfinite(value)
    ):
        msg = f"`{name}` must be a number, got {value!r}"
        raise _invalid(msg)
    # Integral as an integer, else a float the library rejects where it wants one.
    return str(int(value)) if isinstance(value, Integral) else repr(float(value))


def _numbers(options: Mapping[str, object], *names: str) -> list[str]:
    """Lines of the numbers among the options."""
    return [f"{n}={_num(v, n)}" for n in names if (v := options.get(n)) is not None]


def _flag(value: object, name: str) -> bool:
    if value is not None and not isinstance(value, bool):
        msg = f"`{name}` must be True or False, got {value!r}"
        raise _invalid(msg)
    return value is True


def _text(value: object, name: str) -> str:
    if not isinstance(value, str):
        msg = f"`{name}` must be a string, got {value!r}"
        raise _invalid(msg)
    if "\n" in value or "\r" in value:
        msg = f"`{name}` cannot contain line breaks"
        raise _invalid(msg)
    return value


_COLOR = re.compile(r"#?[0-9a-fA-F]{6}([0-9a-fA-F]{2})?")


def _color(value: object, name: str) -> str:
    if not isinstance(value, str) or not _COLOR.fullmatch(value):
        msg = f"`{name}` must be a color as RRGGBB or RRGGBBAA, got {value!r}"
        raise _invalid(msg)
    return value.lstrip("#")


def _picture(image: object, option: str, *, alpha: bool = False) -> PixelImage:
    """Open the picture of an option, on white or with its `alpha`."""
    if alpha and isinstance(image, WrittenImage):
        return PixelImage(
            image.data, width=image.width, height=image.height, channels=image.channels
        )
    try:
        return _images.load(image, "RGB", None, alpha=alpha)
    except (TypeError, ImageError) as error:
        msg = f"`{option}`: {error}"
        raise _invalid(msg) from error


_LEVELS = ("L", "M", "Q", "H")
_SYMBOL_NUMBERS = (
    "version",
    "layers",
    "rows",
    "columns",
    "mask",
    "check_digits",
    "eci",
    "mode",
    "composite_type",
    "bearer",
)
_SYMBOL_FLAGS = ("gs1", "gs1_strict", "dmre", "reader_init", "multibyte")
_SYMBOL_TEXTS = ("shape", "add_on", "primary", "composite", "variant")


def _symbol(format: str, data: Payload, o: SymbolOptions) -> list[str]:  # noqa: A002
    if isinstance(data, str):
        raw = data.encode()
    elif isinstance(data, (bytes, bytearray, memoryview)):
        raw = bytes(data)
    else:  # bytes(5) would be five NUL bytes
        msg = f"data must be str or bytes, got {type(data).__name__}"
        raise _invalid(msg)
    if plain_name(_text(format, "format")) not in map(plain_name, WRITE_FORMATS):
        msg = f"unknown format {format!r}.{suggestion(format, WRITE_FORMATS)}"
        raise _invalid(msg)
    lines = [f"format={format}", f"data={raw.hex()}"]
    if isinstance(data, str):  # text, not bytes: ECI 26 (Code 128: Latin-1) as needed
        lines.append("text=1")
    if (ecc := o.get("ecc")) is not None:
        level = isinstance(ecc, str)
        lines.append(
            f"ecc={_choice(ecc, 'ecc', _LEVELS) if level else _num(ecc, 'ecc')}"
        )
    lines += _numbers(o, *_SYMBOL_NUMBERS)
    lines += [f"{k}=1" for k in _SYMBOL_FLAGS if _flag(o.get(k), k)]
    if (compact := o.get("compact")) is not None:
        lines.append(f"compact={int(_flag(compact, 'compact'))}")
    lines += [
        f"{k}={_text(v, k)}" for k in _SYMBOL_TEXTS if (v := o.get(k)) is not None
    ]
    if (sa := o.get("structured_append")) is not None:
        if not isinstance(sa, (tuple, list)):
            msg = f"`structured_append` must be (index, count, id), got {sa!r}"
            raise _invalid(msg)
        lines.append("structured_append=" + _sides(sa, "structured_append"))
    return lines


def _sides(value: object, name: str) -> str:
    """Join one number or several."""
    values = value if isinstance(value, (tuple, list)) else (value,)
    return ",".join(_num(v, name) for v in values)


def _render(o: RenderOptions) -> list[str]:
    lines = _numbers(
        o, "module_size", "module_mm", "dpi", "width", "height", "bar_height", "rotate"
    )
    if _flag(o.get("snap"), "snap"):
        lines.append("snap=1")
    for key in ("padding", "quiet_zone"):
        if (sides := o.get(key)) is not None:
            lines.append(f"{key}={_sides(sides, key)}")
    lines += _print(o.get("human_readable"), o.get("guard_bars"), o.get("asterisks"))
    colors = ("foreground", "background")
    lines += [f"{k}={_color(v, k)}" for k in colors if (v := o.get(k)) is not None]
    return lines


_MODULE_SHAPES = ("square", "rounded", "dots")
_EYE_SHAPES = ("square", "rounded", "circle")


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
        lines.append(f"eye_color={_color(eye_color, 'eye_color')}")
    if _flag(o.get("swiss_cross"), "swiss_cross"):
        lines.append("swiss_cross=1")
    if (logo := o.get("logo")) is None:
        return lines, b""
    more, raw = _logo(logo)
    return lines + more, raw


def _logo(logo: Logo | ImageInput) -> tuple[list[str], bytes]:
    """Logo request lines and its RGBA bytes."""
    from PIL import Image  # noqa: PLC0415

    if not isinstance(logo, Logo):
        logo = Logo(logo)
    picture = _picture(logo.image, "logo", alpha=True)
    size = (picture.width, picture.height)
    mode = {1: "L", 3: "RGB", 4: "RGBA"}[picture.channels]
    layout = ("raw", mode, picture.stride or 0)
    pixels = Image.frombytes(mode, size, picture.data, *layout).convert("RGBA")
    lines = [
        f"logo_width={picture.width}",
        f"logo_height={picture.height}",
        f"logo_size={_num(logo.size, 'size')}",
        f"logo_margin={_num(logo.margin, 'margin')}",
    ]
    if _flag(logo.round, "round"):
        lines.append("logo_round=1")
    return lines, pixels.tobytes()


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


def _known(
    options: Mapping[str, object], allowed: frozenset[str], what: str = "option"
) -> None:
    """Reject misspelt options, which would otherwise be ignored."""
    for key in options:
        if key not in allowed:
            names = ", ".join(sorted(allowed))
            hint = suggestion(str(key), allowed)
            msg = f"unknown {what} {key!r}.{hint} The names are {names}."
            raise _invalid(msg)


def _image(meta: dict[str, Any], data: bytes) -> WrittenImage:
    return WrittenImage(meta["width"], meta["height"], meta["channels"], data)


__all__ = [
    "WRITE_FORMATS",
    "EncodedSymbol",
    "EyeShape",
    "Logo",
    "ModuleShape",
    "Padding",
    "Payload",
    "QuietZone",
    "RenderOptions",
    "SymbolOptions",
    "Variant",
    "VerifyContrast",
    "VerifyFailure",
    "VerifyResult",
    "WriteError",
    "WriteErrorCode",
    "WriteFormat",
    "WrittenImage",
    "encode",
    "image",
    "payload",
    "scenes",
    "svg",
    "verify",
]

from . import scenes  # noqa: E402 - It needs the names above.
