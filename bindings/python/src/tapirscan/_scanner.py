"""Scanning: the `Scanner` class and the functions that use one."""

from __future__ import annotations

import ctypes as c
import os
from collections import deque
from concurrent.futures import Future, ThreadPoolExecutor
from contextlib import contextmanager, suppress
from functools import partial
from typing import TYPE_CHECKING, Any, Literal, TypeVar, get_args, overload

from . import _images
from . import _library as native
from ._formats import format_mask, resolve_formats
from ._inputs import ImageError
from ._reader import read_barcodes, read_inspection
from ._results import EanAddOnPolicy, ImageSize, Mode, ScanResult

if TYPE_CHECKING:
    from collections.abc import Callable, Iterable, Iterator

    from typing_extensions import Self

    from ._format_registry import BarcodeFormat
    from ._formats import FormatSelection
    from ._inputs import ImageInput
    from ._results import Barcode, ColorOrder, InspectionResult

# The position of a value is its native number.
_MODES = get_args(Mode)
_POLICIES = get_args(EanAddOnPolicy)
_INVALID_ARGUMENT = 1

_Image = TypeVar("_Image", bound="ImageInput")


class Scanner:
    """Options for many scans, checked once.

    Threads can share a scanner; their scans run at the same time. It can be copied and
    pickled, which copies the options. Closing it is optional: it frees the memory of
    the native scanners at once, not when the object goes.

    Args:
        mode: The effort: `"low"` is the fastest, `"high"` is the slowest and reads some
            codes that the others miss.
        formats: What to look for, as in `tapirscan.scan`.
        ean_add_on_policy: Whether to `"ignore"`, `"read"` or `"require"` the small
            code of 2 or 5 digits beside an EAN or UPC.
        parallel: Whether one scan may use several threads. The results are the same.

    Raises:
        ValueError: An option has an unknown value.
        ImportError: The native library is missing or damaged.

    Example:
        >>> scanner = tapirscan.Scanner(formats=["retail", "QRCode"])
        >>> for frame in frames:
        ...     print(scanner.scan(frame, color_order="BGR").values)

    """

    def __init__(
        self,
        mode: Mode = "medium",
        *,
        formats: FormatSelection | None = None,
        ean_add_on_policy: EanAddOnPolicy = "ignore",
        parallel: bool = True,
    ) -> None:
        """Check the options and create a native scanner."""
        self._closed = False
        # A native scanner runs one scan at a time. These are the ones not in use;
        # list.pop and list.append are atomic.
        self._idle: list[int] = []
        self._mode = mode
        self._formats = resolve_formats(formats)
        self._ean_add_on_policy = ean_add_on_policy
        self._parallel = parallel
        _check("mode", mode, _MODES)
        _check("ean_add_on_policy", ean_add_on_policy, _POLICIES)
        _check("parallel", parallel, (False, True))
        self._library = native.scanner_library()
        self._idle.append(self._create())

    @property
    def mode(self) -> Mode:
        """The effort."""
        return self._mode

    @property
    def formats(self) -> tuple[BarcodeFormat, ...]:
        """The formats that `scan` looks for, with groups expanded."""
        return self._formats

    @property
    def ean_add_on_policy(self) -> EanAddOnPolicy:
        """What to do with the add-on symbol of an EAN or UPC."""
        return self._ean_add_on_policy

    @property
    def parallel(self) -> bool:
        """Whether one scan may use several threads."""
        return self._parallel

    def scan(
        self,
        image: ImageInput,
        *,
        formats: FormatSelection | None = None,
        color_order: ColorOrder = "RGB",
        value_range: tuple[float, float] | None = None,
    ) -> ScanResult:
        """Read the barcodes of one image.

        Args:
            image: As in `tapirscan.scan`.
            formats: What to look for in this image instead of the scanner's formats.
            color_order: As in `tapirscan.scan`.
            value_range: As in `tapirscan.scan`.

        Raises:
            ImageError: The image can't be scanned.
            RuntimeError: The scanner is closed.

        """
        with self._scanned(image, formats, color_order, value_range) as (result, size):
            return ScanResult(read_barcodes(self._library, result), size)

    def scan_first(
        self,
        image: ImageInput,
        *,
        formats: FormatSelection | None = None,
        color_order: ColorOrder = "RGB",
        value_range: tuple[float, float] | None = None,
    ) -> Barcode | None:
        """Return one barcode, the first one that is read, or None.

        Which one it is does not depend on its place in the image. The arguments and
        errors are those of `scan`.
        """
        scanned = self._scanned(
            image, formats, color_order, value_range, stop_after_first=True
        )
        with scanned as (result, _):
            return next(iter(read_barcodes(self._library, result)), None)

    def inspect(
        self,
        image: ImageInput,
        *,
        formats: FormatSelection | None = None,
        color_order: ColorOrder = "RGB",
        value_range: tuple[float, float] | None = None,
    ) -> InspectionResult:
        """Scan like `scan` and also report the time and the places that were not read.

        The arguments and errors are those of `scan`.
        """
        scanned = self._scanned(image, formats, color_order, value_range, inspect=True)
        with scanned as (result, size):
            return read_inspection(self._library, result, size)

    @contextmanager
    def _scanned(
        self,
        image: ImageInput,
        formats: FormatSelection | None,
        color_order: ColorOrder,
        value_range: tuple[float, float] | None,
        *,
        stop_after_first: bool = False,
        inspect: bool = False,
    ) -> Iterator[tuple[int, ImageSize]]:
        """Scan an image and lend its native result."""
        if self._closed:
            msg = "Scanner is closed"
            raise RuntimeError(msg)
        chosen = self._formats if formats is None else resolve_formats(formats)
        _images.check_options(color_order, value_range)
        pixels = _images.load(image, color_order, value_range)
        info = native.Image(
            channels=pixels.channels,
            length=len(pixels.data),
            width=pixels.width,
            height=pixels.height,
            stride=pixels.stride or 0,
            data=pixels.data,
        )
        options = native.ScanOptions(
            formats=format_mask(chosen), stop_after_first=stop_after_first
        )
        library = self._library
        run = library.tapirscan_inspect if inspect else library.tapirscan_scan
        result = c.c_uint64()
        error = c.create_string_buffer(native.ERROR_SIZE)
        try:
            scanner = self._idle.pop()
        except IndexError:
            scanner = self._create()
        try:
            run(scanner, c.byref(info), c.byref(options), c.byref(result), error)
        except native.ScannerError as failure:
            if failure.status != _INVALID_ARGUMENT:
                raise
            size = f"{pixels.width}x{pixels.height}"
            msg = f"Can't scan an image of {size} pixels: {failure.message}"
            raise ImageError(msg) from None
        finally:
            self._idle.append(scanner)
            if self._closed:  # By another thread, during the scan.
                self.close()
        try:
            yield result.value, ImageSize(pixels.width, pixels.height)
        finally:
            library.tapirscan_result_destroy(result)

    def _create(self) -> int:
        options = native.ScannerOptions(
            mode=_MODES.index(self._mode),
            formats=format_mask(self._formats),
            ean_add_on_policy=_POLICIES.index(self._ean_add_on_policy),
            parallel=2 if self._parallel else 1,
        )
        scanner = c.c_uint64()
        error = c.create_string_buffer(native.ERROR_SIZE)
        self._library.tapirscan_scanner_create(
            c.byref(options), c.byref(scanner), error
        )
        return scanner.value

    def close(self) -> None:
        """Free the native scanners. Scans that are running finish first."""
        self._closed = True
        with suppress(IndexError):
            while True:
                self._library.tapirscan_scanner_destroy(self._idle.pop())

    def __enter__(self) -> Self:
        """Return the scanner."""
        return self

    def __exit__(self, *_: object) -> None:
        """Close the scanner."""
        self.close()

    def __del__(self) -> None:
        """Close the scanner, also while Python shuts down."""
        with suppress(Exception):
            self.close()

    def __reduce__(self) -> tuple[Any, ...]:
        """Pickle and copy the options."""
        create = partial(
            type(self),
            self._mode,
            formats=self._formats,
            ean_add_on_policy=self._ean_add_on_policy,
            parallel=self._parallel,
        )
        return create, ()

    def __repr__(self) -> str:
        """Return the options."""
        return (
            f"Scanner({self._mode!r}, formats={[str(name) for name in self._formats]}, "
            f"ean_add_on_policy={self._ean_add_on_policy!r}, parallel={self._parallel})"
        )


def _check(name: str, value: object, allowed: tuple[object, ...]) -> None:
    if value not in allowed:
        hint = "; 'high' replaces it" if value == "very-high" else ""
        msg = f"{name} must be one of {allowed}, not {value!r}{hint}"
        raise ValueError(msg)


def scan(
    image: ImageInput,
    *,
    formats: FormatSelection | None = None,
    mode: Mode = "medium",
    ean_add_on_policy: EanAddOnPolicy = "ignore",
    color_order: ColorOrder = "RGB",
    value_range: tuple[float, float] | None = None,
    parallel: bool = True,
) -> ScanResult:
    """Read the barcodes of one image.

    Use a `Scanner` or `scan_many` for many images.

    Args:
        image: A path, the bytes of an image file, an open binary file, a Pillow image,
            an array (NumPy, OpenCV) or PyTorch tensor of shape (height, width),
            (height, width, channels) or (channels, height, width), or a `PixelImage`.
            It has 3 to 65,535 pixels per side and at most 256 megapixels. A file is
            turned upright as its EXIF orientation says, a Pillow image is not. Of
            several pages or frames in a file, the first is read. Transparent parts are
            laid on white, but the alpha channel of an array is ignored.
        formats: What to look for: names such as `"QRCode"`, groups (see
            `FORMAT_GROUPS`) or a mix of them in any iterable. Fewer formats are
            faster. None means `"common"`: EAN, UPC, Code 128, Code 39, ITF, QR Code
            and Data Matrix.
        mode: The effort: `"low"` is the fastest, `"high"` is the slowest and reads some
            codes that the others miss.
        ean_add_on_policy: Whether to `"ignore"`, `"read"` or `"require"` the small
            code of 2 or 5 digits beside an EAN or UPC.
        color_order: `"BGR"` for arrays from OpenCV. Other images know their order.
        value_range: The values of black and white in an array, a tensor or an image of
            more than 8 bits, such as `(0, 4095)` for 12 bits; what lies outside is cut
            off. None means 0 to 1 for floats, 0 to 65535 for 16-bit files and 0 to 255
            for other integers, and values outside are an error. A Pillow image or file
            of floats may also hold 0 to 255.
        parallel: Whether the scan may use several threads. The results are the same.

    Returns:
        A sequence of `Barcode`, empty if none was read.

    Raises:
        ImageError: The image can't be scanned: no known file type, damaged, empty, too
            large, or with values outside the expected range. It is a `ValueError`.
        OSError: The file can't be opened, such as a `FileNotFoundError`.
        ValueError: An option has an unknown value.
        ImportError: The native library is missing or damaged.

    Example:
        >>> for barcode in tapirscan.scan("label.jpg"):
        ...     print(barcode.format, barcode.text)

    """
    with Scanner(
        mode, formats=formats, ean_add_on_policy=ean_add_on_policy, parallel=parallel
    ) as scanner:
        return scanner.scan(image, color_order=color_order, value_range=value_range)


def scan_first(
    image: ImageInput,
    *,
    formats: FormatSelection | None = None,
    mode: Mode = "medium",
    ean_add_on_policy: EanAddOnPolicy = "ignore",
    color_order: ColorOrder = "RGB",
    value_range: tuple[float, float] | None = None,
    parallel: bool = True,
) -> Barcode | None:
    """Return one barcode, the first one that is read, or None.

    Which one it is does not depend on its place in the image. The arguments and errors
    are those of `scan`.

    Example:
        >>> barcode = tapirscan.scan_first("ticket.png", formats="QRCode")
        >>> print(barcode.text if barcode else "no code")

    """
    with Scanner(
        mode, formats=formats, ean_add_on_policy=ean_add_on_policy, parallel=parallel
    ) as scanner:
        return scanner.scan_first(
            image, color_order=color_order, value_range=value_range
        )


@overload
def scan_many(
    images: Iterable[_Image],
    *,
    formats: FormatSelection | None = ...,
    mode: Mode = ...,
    ean_add_on_policy: EanAddOnPolicy = ...,
    color_order: ColorOrder = ...,
    value_range: tuple[float, float] | None = ...,
    workers: int | None = ...,
    return_exceptions: Literal[False] = ...,
) -> Iterator[tuple[_Image, ScanResult]]: ...
@overload
def scan_many(
    images: Iterable[_Image],
    *,
    formats: FormatSelection | None = ...,
    mode: Mode = ...,
    ean_add_on_policy: EanAddOnPolicy = ...,
    color_order: ColorOrder = ...,
    value_range: tuple[float, float] | None = ...,
    workers: int | None = ...,
    return_exceptions: bool,
) -> Iterator[tuple[_Image, ScanResult | Exception]]: ...
def scan_many(
    images: Iterable[_Image],
    *,
    formats: FormatSelection | None = None,
    mode: Mode = "medium",
    ean_add_on_policy: EanAddOnPolicy = "ignore",
    color_order: ColorOrder = "RGB",
    value_range: tuple[float, float] | None = None,
    workers: int | None = None,
    return_exceptions: bool = False,
) -> Iterator[tuple[_Image, ScanResult | Exception]]:
    """Scan many images on several threads and yield each with its result, in order.

    The iterable is read ahead by at most two images per worker, so a generator needs
    little memory. An array must not change until its result is there. To stop early,
    just leave the loop. For a live camera use a `Scanner`: here a result can wait until
    the next image arrives.

    Args:
        images: Any iterable of what `scan` accepts, such as paths or video frames.
        formats: As in `scan`.
        mode: As in `scan`.
        ean_add_on_policy: As in `scan`.
        color_order: As in `scan`.
        value_range: As in `scan`.
        workers: Number of threads. None means one for each CPU that this process may
            use.
        return_exceptions: Yield the exception of an image that can't be scanned instead
            of raising it, which ends the scan. Without it, every result is a
            `ScanResult`.

    Raises:
        ImageError: As in `scan`, when the result of the image is due.
        ValueError: An option has an unknown value; raised by the call itself.
        ImportError: The native library is missing or damaged.

    Example:
        >>> for path, result in tapirscan.scan_many(Path("labels").glob("*.jpg")):
        ...     print(path.name, result.values)
        >>> with Image.open("pages.tiff") as file:  # Every page.
        ...     pages = (page.copy() for page in ImageSequence.Iterator(file))
        ...     results = [result for _, result in tapirscan.scan_many(pages)]

    """
    if isinstance(images, (str, bytes, os.PathLike)):
        msg = f"images must be an iterable of images, not a {type(images).__name__}"
        raise TypeError(msg)
    if workers is None:
        workers = _images.cpu_count()
    if not isinstance(workers, int) or workers < 1:
        msg = f"workers must be a positive integer or None, not {workers!r}"
        raise ValueError(msg)
    _images.check_options(color_order, value_range)
    # The workers keep every CPU busy, so each scan uses one thread.
    scanner = Scanner(
        mode, formats=formats, ean_add_on_policy=ean_add_on_policy, parallel=False
    )
    scan_one = partial(scanner.scan, color_order=color_order, value_range=value_range)
    return _in_order(scan_one, iter(images), workers, return_exceptions)


def _in_order(
    scan_one: Callable[[Any], ScanResult],
    images: Iterator[_Image],
    workers: int,
    return_exceptions: bool,  # noqa: FBT001
) -> Iterator[tuple[_Image, ScanResult | Exception]]:
    pool = ThreadPoolExecutor(workers, thread_name_prefix="tapirscan")
    waiting: deque[tuple[_Image, Future[ScanResult]]] = deque()
    failure: Exception | None = None

    def submitted() -> Iterator[tuple[_Image, Future[ScanResult]]]:
        nonlocal failure
        try:
            for image in images:
                yield image, pool.submit(scan_one, image)
        except Exception as error:  # noqa: BLE001 - raised below, after the results.
            failure = error

    def due() -> tuple[_Image, ScanResult | Exception]:
        image, future = waiting.popleft()
        return image, _outcome(future, return_exceptions)

    try:
        for pair in submitted():
            waiting.append(pair)
            while waiting and (len(waiting) == 2 * workers or waiting[0][1].done()):
                yield due()
        while waiting:
            yield due()
        if failure:
            raise failure
    finally:  # Also when the caller leaves the loop.
        pool.shutdown(cancel_futures=True)


def _outcome(
    future: Future[ScanResult],
    return_exceptions: bool,  # noqa: FBT001
) -> ScanResult | Exception:
    error = future.exception() if return_exceptions else None
    if not isinstance(error, Exception):
        return future.result()
    link: BaseException | None = error
    while link:  # The tracebacks hold the image.
        link.__traceback__ = None
        link = link.__cause__ or link.__context__
    return error
