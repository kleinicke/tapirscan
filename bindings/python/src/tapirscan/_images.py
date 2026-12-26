"""Turn what the caller has into 8-bit pixels. Pillow and NumPy load on first use."""

from __future__ import annotations

import os
import sys
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager, suppress
from inspect import iscoroutinefunction
from io import BytesIO, TextIOBase
from math import inf, isfinite
from typing import TYPE_CHECKING, Any, TypeAlias, cast

from ._inputs import ImageError, PixelImage

if TYPE_CHECKING:
    from collections.abc import Iterator

    import numpy as np
    from numpy.typing import NDArray
    from PIL.Image import Image as PillowImage

    from ._inputs import SupportsRead
    from ._results import ColorOrder

ValueRange: TypeAlias = tuple[float, float]

WHITE = 255
CHANNELS = (1, 3, 4)
# Samples that are scaled at once: a few MiB of float64, which stay in the cache.
BLOCK = 1 << 18
# Arrays with at least this many samples are scaled on several threads.
PARALLEL_SAMPLES = 1 << 22
MAX_THREADS = 8


def cpu_count() -> int:
    """Return the number of CPUs that this process may use."""
    if hasattr(os, "process_cpu_count"):
        return os.process_cpu_count() or 1
    if hasattr(os, "sched_getaffinity"):
        return len(os.sched_getaffinity(0))
    return os.cpu_count() or 1


def check_options(color_order: object, value_range: ValueRange | None) -> None:
    """Check the options that describe an array."""
    if color_order not in ("RGB", "BGR"):
        msg = f"color_order must be 'RGB' or 'BGR', not {color_order!r}"
        raise ValueError(msg)
    if value_range is None:
        return
    try:
        low, high = value_range
        valid = -inf < low < high < inf
    except (TypeError, ValueError):
        valid = False
    if not valid:
        msg = f"value_range must be (low, high) with low < high, not {value_range!r}"
        raise ValueError(msg)


def load(
    image: object,
    color_order: ColorOrder,
    value_range: ValueRange | None,
    *,
    alpha: bool = False,
) -> PixelImage:
    """Return the pixels of any `ImageInput`, copied so that nobody can change them.

    Transparent parts of a file or a Pillow image are on white, or kept with `alpha`.
    """
    if hasattr(image, "pixel_image"):  # An image that `tapirscan.write` made.
        image = cast("Any", image).pixel_image()
    if isinstance(image, PixelImage):
        return _raw(image, color_order)
    if (
        isinstance(image, (str, os.PathLike, bytes, bytearray))
        or (isinstance(image, memoryview) and image.ndim == 1)
        or hasattr(image, "read")
    ):
        return _file(cast("Any", image), value_range, alpha=alpha)
    if "PIL.Image" in sys.modules:
        from PIL.Image import Image

        if isinstance(image, Image):
            with _reading("the Pillow image"):
                return _pillow(image, value_range, alpha=alpha)
    if "torch" in sys.modules:
        import torch

        if isinstance(image, torch.Tensor):
            if image.dtype == torch.bfloat16:
                image = image.float()  # NumPy has no bfloat16.
            return _array(image.numpy(force=True), value_range, color_order)
    if (
        isinstance(image, memoryview)
        or hasattr(image, "__array_interface__")
        or hasattr(image, "__array__")
    ):
        import numpy as np

        return _array(np.asarray(image), value_range, color_order)
    raise _not_an_image(image)


def _raw(image: PixelImage, color_order: ColorOrder) -> PixelImage:
    if color_order == "BGR" and image.channels > 1:
        msg = "color_order is for arrays; a PixelImage holds RGB or RGBA"
        raise ValueError(msg)
    return PixelImage(
        bytes(image.data),
        width=image.width,
        height=image.height,
        channels=image.channels,
        stride=image.stride,
    )


def _not_an_image(image: object) -> TypeError:
    if image is None:
        msg = "image is None; cv2.imread() returns None if it can't read a file"
    elif isinstance(image, (list, tuple)):
        msg = f"Expected one image, not a {type(image).__name__}; use scan_many"
    else:
        msg = (
            f"Can't scan a {type(image).__name__}; expected a path, the bytes of an "
            "image file, a binary file, a Pillow image, an array or a tensor"
        )
    return TypeError(msg)


def _file(
    source: str | os.PathLike[str] | bytes | bytearray | memoryview | SupportsRead,
    value_range: ValueRange | None,
    *,
    alpha: bool,
) -> PixelImage:
    """Read an image file and turn it upright, as its EXIF orientation says."""
    from PIL import Image, ImageOps

    name = "the data"
    if isinstance(source, (str, os.PathLike)):
        name = repr(os.fspath(source))
    elif isinstance(source, (bytes, bytearray, memoryview)):
        source = BytesIO(source)
    elif iscoroutinefunction(source.read):
        msg = f"{type(source).__name__}.read() is async; pass `await file.read()`"
        raise TypeError(msg)
    elif isinstance(source, TextIOBase):
        msg = 'The file is open for text; use open(path, "rb")'
        raise TypeError(msg)
    else:
        with suppress(AttributeError, OSError):  # It can't seek.
            cast("Any", source).seek(0)
        source = BytesIO(source.read())
    with _reading(name), Image.open(source) as image:
        image.load()  # Here, as the EXIF step below would hide its errors.
        # Pillow turns 16-bit gray into "I;16", or into "I": always for a PGM, and until
        # version 10 for a PNG.
        deep = image.mode == "I" and image.format in ("PNG", "PPM")
        if value_range is None and (deep or image.mode.startswith("I;16")):
            value_range = (0, 65535)
        upright: Any = image
        with suppress(Exception):  # Damaged EXIF data; the pixels are fine.
            upright = ImageOps.exif_transpose(image)
        return _pillow(upright, value_range, alpha=alpha)


@contextmanager
def _reading(name: str) -> Iterator[None]:
    """Turn the errors that Pillow raises for a bad image into an `ImageError`."""
    from PIL import UnidentifiedImageError

    try:
        yield
    except Exception as error:
        # A missing file or a failing disk has an error number, a bad image has none.
        unrelated = isinstance(error, (ImageError, MemoryError))
        if unrelated or getattr(error, "errno", None):
            raise
        if isinstance(error, UnidentifiedImageError):
            reason = "unknown file type"
        else:
            reason = str(error) or "its file is closed"
        msg = f"Can't read {name} as an image: {reason}"
        raise ImageError(msg) from error


def _pillow(
    image: PillowImage, value_range: ValueRange | None, *, alpha: bool
) -> PixelImage:
    """Convert a Pillow image to gray, RGB or, with `alpha`, RGBA."""
    from PIL.Image import alpha_composite, new

    if image.mode in ("I", "F") or image.mode.startswith("I;16"):
        image = _deep(image, value_range)
    elif image.mode in ("RGBA", "RGBa", "LA", "La", "PA", "P"):
        # Clear pixels are often stored as black, which would hide a black code.
        image = image.convert("RGBA")
        if not alpha and image.getchannel("A").getextrema() != (WHITE, WHITE):
            image = alpha_composite(new("RGBA", image.size, "white"), image)
    mode = "L" if image.mode in ("1", "L") else "RGB"
    if alpha and image.mode == "RGBA":
        mode = "RGBA"
    if image.mode != mode:
        image = image.convert(mode)
    channels = len(mode)
    width, height = image.size
    return PixelImage(image.tobytes(), width=width, height=height, channels=channels)


def _deep(image: PillowImage, value_range: ValueRange | None) -> PillowImage:
    """Scale an image with more than 8 bits per pixel to 8 bits."""
    mode, image = image.mode, image.convert("F")
    smallest, largest = cast("ValueRange", image.getextrema())
    low, high = value_range or (0, 1 if mode == "F" and largest <= 1 else WHITE)
    if value_range is None and not (low <= smallest and largest <= high):
        what = f"The Pillow image of mode {mode}"
        raise _outside(what, smallest, largest, high)
    scale = WHITE / (high - low)
    # The conversion to "L" cuts off decimals, so 0.5 makes it round.
    return image.point(lambda value: value * scale + (0.5 - low * scale)).convert("L")


def _array(
    array: NDArray[Any], value_range: ValueRange | None, color_order: ColorOrder
) -> PixelImage:
    import numpy as np

    if array.dtype.kind not in "buif":
        msg = f"Can't scan an array of {array.dtype}; expected numbers"
        raise ImageError(msg)
    pixels = _channels_last(array)
    if array.dtype != np.uint8 or value_range is not None:
        pixels = _scaled(pixels, value_range)
    height, width, channels = pixels.shape
    if color_order == "BGR" and channels != 1:
        # A copy per channel is several times faster than pixels[:, :, [2, 1, 0]].
        channels = 3
        swapped = np.empty((height, width, channels), np.uint8)
        for channel in range(channels):
            swapped[:, :, channel] = pixels[:, :, 2 - channel]
        pixels = swapped
    data = np.ascontiguousarray(pixels).tobytes()
    return PixelImage(data, width=width, height=height, channels=channels)


def _channels_last(array: NDArray[Any]) -> NDArray[Any]:
    """Return a view of one image as (height, width, channels)."""
    shape = array.shape
    if 0 in shape:
        msg = f"The array of shape {shape} is empty"
        raise ImageError(msg)
    if array.ndim == 4 and shape[0] == 1:  # noqa: PLR2004
        array = array[0]
    if array.ndim == 2:  # noqa: PLR2004
        return array[:, :, None]
    if array.ndim == 3 and array.shape[2] in CHANNELS:  # noqa: PLR2004
        return array
    if array.ndim == 3 and array.shape[0] in CHANNELS:  # noqa: PLR2004
        return array.transpose(1, 2, 0)
    msg = (
        f"Can't scan an array of shape {shape}; expected (height, width), (height, "
        "width, channels) or (channels, height, width) with 1, 3 or 4 channels. "
        "scan_many takes several images"
    )
    raise ImageError(msg)


def _scaled(array: NDArray[Any], value_range: ValueRange | None) -> NDArray[np.uint8]:
    """Map the range to 0 to 255; a given range clips, the default one must hold."""
    import numpy as np

    low, high = value_range or (0, 1 if array.dtype.kind in "bf" else WHITE)
    # float32 holds every 16-bit number, and float16 times 255, exactly.
    exact = np.float32 if array.dtype.itemsize <= 2 else np.float64  # noqa: PLR2004
    pixels = np.empty(array.shape, np.uint8)
    rows = max(1, BLOCK // array[0].size)

    def scale(start: int) -> bool:
        block = array[start : start + rows].astype(exact)
        if not (low <= block.min() and block.max() <= high):  # Also true for NaN.
            if value_range is None or np.isnan(block).any():
                return False
            np.clip(block, low, high, out=block)
        np.subtract(block, low, out=block)
        np.multiply(block, WHITE / (high - low), out=block)
        pixels[start : start + rows] = np.rint(block, out=block)
        return True

    starts = range(0, len(array), rows)
    if array.size < PARALLEL_SAMPLES:
        complete = all(map(scale, starts))
    else:
        with ThreadPoolExecutor(min(MAX_THREADS, cpu_count())) as pool:
            complete = all(pool.map(scale, starts))
    if not complete:
        what = f"The {array.dtype} array"
        raise _outside(what, float(array.min()), float(array.max()), high)
    return pixels


def _outside(what: str, smallest: float, largest: float, white: float) -> ImageError:
    for value in (smallest, largest):
        if not isfinite(value):
            return ImageError(f"{what} contains {value}")
    return ImageError(
        f"{what} holds values from {smallest:.15g} to {largest:.15g}, expected 0 to "
        f"{white}; pass the values of black and white, such as "
        f"value_range=({min(0, smallest):.15g}, {max(white, largest):.15g})"
    )
