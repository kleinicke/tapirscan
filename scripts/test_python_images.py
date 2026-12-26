#!/usr/bin/env python3
"""Everything that Python can scan: files, Pillow images, arrays, tensors, pixels."""

import os
import re
import sys
import tempfile
import unittest
import warnings
from io import BytesIO, StringIO
from pathlib import Path
from typing import Any
from unittest.mock import patch

import numpy as np
import torch
from fixture_data import TEXT, fixtures
from numpy.typing import NDArray
from PIL import Image, ImageOps, PngImagePlugin

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(
    0, os.environ.get("BARCODE_PYTHON_PACKAGE", str(ROOT / "bindings/python/src"))
)
import tapirscan
from tapirscan import ImageError, PixelImage
from tapirscan._images import load
from tapirscan.write import WrittenImage

_, RAW, WIDTH, HEIGHT, *_ = next(fixtures())
GRAY = np.frombuffer(RAW, np.uint8).reshape(HEIGHT, WIDTH)
SCANNER = tapirscan.Scanner(formats="EAN13")


def pixels(
    image: object,
    color_order: tapirscan.ColorOrder = "RGB",
    value_range: tuple[float, float] | None = None,
) -> PixelImage:
    """Convert an image as a scan does."""
    return load(image, color_order, value_range)


def saved(image: Image.Image, file_type: str, **options: Any) -> bytes:  # noqa: ANN401
    """Return an image file."""
    file = BytesIO()
    image.save(file, file_type, **options)
    return file.getvalue()


class Files(unittest.TestCase):
    """Paths, bytes and open files."""

    def test_sources(self) -> None:
        """A path, a string, bytes, a view and a file read the same."""
        data = saved(Image.fromarray(GRAY), "PNG")
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "label.png"
            path.write_bytes(data)
            with path.open("rb") as file:
                sources = (path, str(path), data, bytearray(data), memoryview(data))
                for source in (*sources, file, BytesIO(data)):
                    with self.subTest(type=type(source).__name__):
                        result = SCANNER.scan(source)
                        self.assertEqual(result.values, [TEXT])
                        self.assertEqual(result.image_size, (WIDTH, HEIGHT))
                self.assertFalse(file.closed)

    def test_orientation(self) -> None:
        """A file is turned upright as its EXIF data says, a given image is not."""
        for orientation in range(1, 9):
            exif = Image.Exif()
            exif[0x0112] = orientation
            data = saved(Image.fromarray(GRAY), "JPEG", exif=exif, quality=95)
            upright = ImageOps.exif_transpose(Image.open(BytesIO(data)))
            with self.subTest(orientation=orientation):
                result = SCANNER.scan(data)
                self.assertEqual(result.values, [TEXT])
                self.assertEqual(result.image_size, upright.size)
                self.assertEqual(result, SCANNER.scan(upright))
                given = SCANNER.scan(Image.open(BytesIO(data)))
                self.assertEqual(given.image_size, (WIDTH, HEIGHT))
        exif = Image.Exif()
        exif[0x0112] = 6
        for file_type in ("PNG", "WEBP", "TIFF"):
            data = saved(Image.fromarray(GRAY), file_type, exif=exif)
            with self.subTest(file_type=file_type):
                self.assertEqual(SCANNER.scan(data).image_size, (HEIGHT, WIDTH))

    def test_damaged_exif_data(self) -> None:
        """Damaged EXIF data doesn't make a good photo unreadable."""
        for exif in (b"Exif\0\0nonsense", b"Exif\0\0II*\0\xff\xff\xff\xff"):
            for file_type in ("JPEG", "PNG", "WEBP"):
                data = saved(Image.fromarray(GRAY), file_type, exif=exif)
                with self.subTest(file_type), warnings.catch_warnings():
                    warnings.simplefilter("ignore")
                    self.assertEqual(SCANNER.scan(data).values, [TEXT])

    def test_unreadable_data(self) -> None:
        """What is no image raises ImageError, a ValueError, with the reason."""
        photo = saved(Image.fromarray(GRAY), "PNG")
        other = saved(Image.fromarray(GRAY), "JPEG2000")
        for data, reason in (
            (b"", "unknown file type"),
            (b"not an image", "unknown file type"),
            (photo[: len(photo) // 2], "truncated"),
            (other[: len(other) // 2], "broken data stream"),
        ):
            with (
                self.subTest(reason=reason),
                self.assertRaisesRegex(ImageError, f"Can't read the data .*{reason}"),
            ):
                SCANNER.scan(data)
        self.assertTrue(issubclass(ImageError, ValueError))
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "notes.txt"
            path.write_text("no image")
            with self.assertRaisesRegex(
                ImageError, f"read {re.escape(repr(str(path)))}"
            ):
                SCANNER.scan(path)

    def test_unopened_files(self) -> None:
        """A file that can't be opened raises the error of the system."""
        with tempfile.TemporaryDirectory() as folder:
            with self.assertRaises(FileNotFoundError):
                SCANNER.scan(Path(folder) / "missing.png")
            with self.assertRaises(OSError) as raised:
                SCANNER.scan(folder)
            self.assertNotIsInstance(raised.exception, ImageError)

    def test_failing_stream(self) -> None:
        """An error of the caller's own stream is no error of the image."""

        class Stream:
            def __init__(self, error: Exception) -> None:
                self.error = error

            def read(self) -> bytes:
                raise self.error

        for error in (TimeoutError(), KeyError("part"), OSError("no connection")):
            with self.assertRaises(type(error)) as raised:
                SCANNER.scan(Stream(error))
            self.assertIs(raised.exception, error)

    def test_decompression_bomb(self) -> None:
        """Pillow's limit against files that expand too far is an ImageError."""
        data = saved(Image.fromarray(GRAY), "PNG")
        with (
            patch.object(Image, "MAX_IMAGE_PIXELS", GRAY.size // 3),
            self.assertRaisesRegex(ImageError, "decompression bomb"),
        ):
            SCANNER.scan(data)

    def test_deep_files(self) -> None:
        """A 16-bit file spans 0 to 65535 without being asked."""
        deep = Image.fromarray(GRAY.astype(np.uint16) * 257)
        for file_type in ("PNG", "TIFF", "PPM"):
            data = saved(deep, file_type)
            with self.subTest(file_type=file_type):
                self.assertEqual(pixels(data).data, RAW)
                dark = pixels(data, value_range=(0, 2 * 65535)).data
                self.assertEqual(max(dark), 128)
        modes = PngImagePlugin._MODES  # noqa: SLF001
        with patch.dict(modes, {(16, 0): ("I", "I;16B")}):  # As in Pillow 9.
            self.assertEqual(pixels(saved(deep, "PNG")).data, RAW)

    def test_float_files(self) -> None:
        """A file of floats spans 0 to 1 or 0 to 255."""
        for white in (1, 255):
            image = Image.fromarray(GRAY.astype(np.float32) / 255 * white)
            for source in (image, saved(image, "TIFF")):
                with self.subTest(white=white, type=type(source).__name__):
                    self.assertEqual(pixels(source).data, RAW)

    def test_async_file(self) -> None:
        """An upload whose read() is async is named as the problem."""

        class Upload:
            async def read(self) -> bytes:
                return b""

        with self.assertRaisesRegex(TypeError, r"await file\.read\(\)"):
            SCANNER.scan(Upload())  # ty: ignore[invalid-argument-type]


class PillowImages(unittest.TestCase):
    """Pillow images of every mode."""

    def test_unreadable_images(self) -> None:
        """An image that Pillow can't load any more is an ImageError."""
        data = saved(Image.fromarray(GRAY), "PNG")
        with self.assertRaisesRegex(ImageError, "the Pillow image .*truncated"):
            SCANNER.scan(Image.open(BytesIO(data[: len(data) // 2])))
        with Image.open(BytesIO(data)) as image:
            pass
        with self.assertRaisesRegex(ImageError, "the Pillow image .*closed"):
            SCANNER.scan(image)
        with (
            patch("tapirscan._images._pillow", side_effect=MemoryError),
            self.assertRaises(MemoryError),
        ):
            SCANNER.scan(data)

    def test_modes(self) -> None:
        """The usual modes are read."""
        for mode in ("L", "1", "RGB", "RGBA", "P", "CMYK", "YCbCr", "I", "F"):
            with self.subTest(mode=mode):
                image = Image.fromarray(GRAY).convert(mode)
                self.assertEqual(SCANNER.scan(image).values, [TEXT])

    def test_16_bit_modes(self) -> None:
        """The variants of I;16 hold the same values."""
        for mode, dtype in (("I;16", "<u2"), ("I;16L", "<u2"), ("I;16B", ">u2")):
            image = Image.frombytes(mode, (WIDTH, HEIGHT), GRAY.astype(dtype).tobytes())
            with self.subTest(mode=mode):
                self.assertEqual(pixels(image).data, RAW)

    def test_transparent_parts_are_white(self) -> None:
        """Clear pixels, stored as black, are the white ground of a black code."""
        clear = np.zeros((HEIGHT, WIDTH, 4), np.uint8)
        clear[:, :, 3] = 255 - GRAY
        image = Image.fromarray(clear)
        self.assertEqual(pixels(image).data, np.repeat(GRAY, 3).tobytes())
        palette = Image.fromarray(np.zeros_like(GRAY)).convert("P")
        palette.paste(1, mask=Image.fromarray(GRAY))
        palette.info["transparency"] = 1
        for transparent in (
            image,
            image.convert("RGBa"),
            image.convert("LA"),
            palette,
            image.quantize(4),
        ):
            with self.subTest(mode=transparent.mode):
                self.assertEqual(SCANNER.scan(transparent).values, [TEXT])

    def test_converted_images_keep_their_ink(self) -> None:
        """Pillow keeps the clear color of a GIF, here black, in a converted copy."""
        sheet = Image.new("RGBA", (WIDTH + 40, HEIGHT + 40))
        sheet.paste(Image.fromarray(GRAY).convert("RGBA"), (20, 20))
        data = saved(sheet, "GIF")
        for mode in ("P", "RGB", "L"):
            with self.subTest(mode=mode):
                image = Image.open(BytesIO(data)).convert(mode)
                self.assertEqual(SCANNER.scan(image).values, [TEXT])

    def test_values_outside_the_range(self) -> None:
        """Deep images must fit in 0 to 255 or come with a range."""
        for dtype in (np.uint16, np.int32, np.float32):
            deep = GRAY.astype(dtype)
            self.assertEqual(pixels(Image.fromarray(deep)).data, RAW)
            deep[0, 0] = 256
            image = Image.fromarray(deep)
            with self.assertRaisesRegex(ImageError, r"value_range=\(0, 256\)"):
                pixels(image)
            self.assertEqual(pixels(image, value_range=(0, 255)).data[1:], RAW[1:])
        for value in (-1.0, float("inf"), float("nan")):
            strange = GRAY.astype(np.float32)
            strange[0, 0] = value
            with self.subTest(value=value), self.assertRaises(ImageError):
                pixels(Image.fromarray(strange))


class Arrays(unittest.TestCase):
    """NumPy arrays, what looks like one, and PyTorch tensors."""

    def check(self, array: NDArray[Any], expected: NDArray[np.uint8]) -> None:
        """Compare the pixels of an array and of the same tensor."""
        height, width = expected.shape[:2]
        channels = 1 if expected.ndim == 2 else expected.shape[2]  # noqa: PLR2004
        image = PixelImage(
            expected.tobytes(), width=width, height=height, channels=channels
        )
        self.assertEqual(pixels(array), image)
        self.assertEqual(pixels(torch.from_numpy(np.ascontiguousarray(array))), image)

    def test_layouts(self) -> None:
        """Channels come last or first; a batch of one image is an image."""
        color = np.random.default_rng(0).integers(0, 256, (20, 30, 3), np.uint8)
        gray = color[:, :, 0]
        with_alpha = np.dstack((color, gray))
        for array, expected in (
            (gray, gray),
            (gray[:, :, None], gray),
            (gray[None], gray),
            (gray[None, None], gray),
            (color, color),
            (color.transpose(2, 0, 1), color),
            (color[None], color),
            (color.transpose(2, 0, 1)[None], color),
            (with_alpha, with_alpha),
            (with_alpha.transpose(2, 0, 1), with_alpha),
            (color[::-1, ::2], color[::-1, ::2]),
            (np.asfortranarray(color), color),
            (color[:3, :10], color[:3, :10]),  # Channels last wins if both fit.
        ):
            with self.subTest(shape=array.shape):
                self.check(array, expected)

    def test_color_order(self) -> None:
        """BGR is turned into RGB in every layout, and the array stays as it is."""
        rgb = np.random.default_rng(0).integers(0, 256, (20, 30, 3), np.uint8)
        bgr = rgb[:, :, ::-1].copy()
        bgra = np.dstack((bgr, rgb[:, :, 0]))
        before = bgr.copy()
        for array in (bgr, bgra, bgr.transpose(2, 0, 1), torch.from_numpy(bgr)):
            self.assertEqual(pixels(array, "BGR"), pixels(rgb))
        self.assertTrue(np.array_equal(bgr, before))
        self.assertEqual(pixels(GRAY, "BGR").data, RAW)

    def test_number_types(self) -> None:
        """Floats span 0 to 1, integers 0 to 255, truth values black and white."""
        for dtype in (np.float16, np.float32, np.float64):
            values = (GRAY / 255).astype(dtype)
            with self.subTest(dtype=dtype):
                self.check(
                    values, np.rint(values.astype(np.float64) * 255).astype("u1")
                )
        for dtype in (np.uint16, np.int16, np.int32, np.int64):
            with self.subTest(dtype=dtype):
                self.check(GRAY.astype(dtype), GRAY)
        self.check(GRAY > 0, np.where(GRAY > 0, 255, 0).astype(np.uint8))

    def test_value_range(self) -> None:
        """A range maps black and white, and cuts off what lies outside."""
        for array, value_range, expected in (
            ([[0, 2048, 4095, 5000]], (0, 4095), [0, 128, 255, 255]),
            ([[-3.0, -1.0, 0.0, 1.0]], (-1, 1), [0, 0, 128, 255]),
            ([[100, 110, 151, 200]], (100, 200), [0, 26, 130, 255]),
        ):
            values = np.array(array)
            for image in (values, torch.from_numpy(values)):
                scaled = pixels(image, value_range=value_range)
                with self.subTest(value_range=value_range, type=type(image).__name__):
                    self.assertEqual(list(scaled.data), expected)
        bright = np.array([[0, 1]], np.uint8)
        self.assertEqual(pixels(bright, value_range=(0, 1)).data, b"\x00\xff")
        endless = (0, float("inf"))
        ranges: list[Any] = [(1, 0), (5, 5), (float("nan"), 1), endless, 5, "0_255"]
        for wrong in ranges:
            with self.assertRaisesRegex(ValueError, r"\(low, high\) with low < high"):
                SCANNER.scan(GRAY, value_range=wrong)

    def test_values_outside_the_range(self) -> None:
        """Without a range, one stray value is an error that names the way out."""
        for array, message in (
            (np.full((5, 6), 4095, np.uint16), r"uint16 .* value_range=\(0, 4095\)"),
            (np.full((5, 6), 1.01), r"float64 .* expected 0 to 1;"),
            (np.full((5, 6), -1), "from -1 to -1, expected 0 to 255;"),
            (np.full((5, 6), np.nan), "contains nan"),
            (np.array([[0, np.inf]]), "contains inf"),
        ):
            for image in (array, torch.from_numpy(array)):
                with self.assertRaisesRegex(ImageError, message):
                    pixels(image)
        with self.assertRaisesRegex(ImageError, "contains nan"):
            pixels(np.array([[0, np.nan]]), value_range=(0, 1))

    def test_suggested_range(self) -> None:
        """The range that the error names is one that works."""
        for value in (1.0000001, 1e9, -1.0, -0.25):
            array = np.full((5, 6), value)
            with self.subTest(value=value):
                with self.assertRaises(ImageError) as raised:
                    pixels(array)
                found = re.search(r"value_range=\((.+), (.+)\)", str(raised.exception))
                low, high = map(float, found.groups() if found else ())
                self.assertTrue(low <= value <= high)
                pixels(array, value_range=(low, high))

    def test_large_arrays(self) -> None:
        """Blocks on several threads give the numbers of one calculation."""
        large = np.random.default_rng(1).random((1500, 1000, 3), np.float32)
        expected = np.rint(large.astype(np.float64) * 255).astype(np.uint8)
        self.check(large, expected)
        large[-1, -1, -1] = np.nan
        with self.assertRaisesRegex(ImageError, "contains nan"):
            pixels(large)

    def test_wrong_arrays(self) -> None:
        """Shapes and types that are no image are errors."""
        for image, message in (
            (np.zeros((2, 10, 10, 3)), "scan_many"),
            (np.zeros((5, 10, 7)), "shape"),
            (np.zeros(10), "shape"),
            (np.zeros((0, 10)), "empty"),
            (np.zeros((5, 6), np.complex64), "complex64"),
            (np.array([["a", "b"]]), "numbers"),
            (np.zeros((2, 2), np.uint8), "3 to 65,535"),
        ):
            with self.subTest(message), self.assertRaisesRegex(ImageError, message):
                SCANNER.scan(image)

    def test_other_array_types(self) -> None:
        """Written images, views and foreign arrays need no conversion."""

        class Foreign:
            def __init__(self) -> None:
                self.__array_interface__ = GRAY.__array_interface__

        written = WrittenImage(WIDTH, HEIGHT, 1, RAW)
        # Black everywhere; the alpha channel has the code.
        clear = np.zeros((HEIGHT, WIDTH, 4), np.uint8)
        clear[:, :, 3] = 255 - GRAY
        on_white = WrittenImage(WIDTH, HEIGHT, 4, clear.tobytes())
        for image in (Foreign(), written, on_white, GRAY.data):
            with self.subTest(type=type(image).__name__):
                self.assertEqual(SCANNER.scan(image).values, [TEXT])

    def test_tensors(self) -> None:
        """Gradients stay, and types that NumPy lacks are read."""
        leaf = torch.from_numpy(GRAY.copy()).float().requires_grad_()
        image = leaf / 255
        self.assertEqual(SCANNER.scan(image).values, [TEXT])
        self.assertTrue(image.requires_grad)
        image.sum().backward()
        self.assertEqual(SCANNER.scan(image.detach().bfloat16()).values, [TEXT])

    @unittest.skipUnless(torch.backends.mps.is_available(), "needs MPS")
    def test_mps(self) -> None:
        """A tensor on the GPU of a Mac is read."""
        try:
            image = torch.from_numpy(GRAY.copy()).to("mps").float() / 255
        except RuntimeError as reason:
            self.skipTest(f"no MPS memory on this host: {reason}")
        self.assertEqual(SCANNER.scan(image).values, [TEXT])


class Pixels(unittest.TestCase):
    """`PixelImage` and what is no image."""

    def test_storage(self) -> None:
        """Rows may be padded, and the buffer may belong to someone else."""
        padded = np.full((HEIGHT, WIDTH + 5), 99, np.uint8)
        padded[:, :WIDTH] = GRAY
        buffers = ((RAW, None), (bytearray(RAW), WIDTH), (padded.data, WIDTH + 5))
        for data, stride in buffers:
            image = PixelImage(data, width=WIDTH, height=HEIGHT, stride=stride)
            self.assertEqual(SCANNER.scan(image).values, [TEXT])

    def test_wrong_storage(self) -> None:
        """What doesn't fit is an ImageError that names the size and the reason."""
        for options, message in (
            ({"height": HEIGHT + 1}, "buffer is too short"),
            ({"stride": WIDTH - 1}, "stride is smaller"),
            ({"channels": 2}, "channels must be 1, 3 or 4"),
            ({"width": 65_536, "height": 3}, "65,535 pixels"),
            ({"width": 16_385, "height": 16_384}, "256 megapixels"),
            ({"width": -1}, "3 to 65,535"),
        ):
            image = PixelImage(RAW, **{"width": WIDTH, "height": HEIGHT, **options})
            size = re.escape(f"{image.width}x{image.height}")
            with self.assertRaisesRegex(ImageError, f"{size} pixels: .*{message}"):
                SCANNER.scan(image)

    def test_color_order(self) -> None:
        """Raw pixels are RGB, so an order for them is an error and not ignored."""
        image = PixelImage(RAW * 3, width=WIDTH, height=HEIGHT, channels=3)
        SCANNER.scan(image)
        with self.assertRaisesRegex(ValueError, "color_order is for arrays"):
            SCANNER.scan(image, color_order="BGR")

    def test_repr(self) -> None:
        """The pixels aren't printed."""
        self.assertLess(len(repr(PixelImage(RAW, width=WIDTH, height=HEIGHT))), 100)

    def test_no_image(self) -> None:
        """The usual mistakes get an answer that helps."""
        for image, message in (
            (None, r"cv2\.imread"),
            ([GRAY], "scan_many"),
            ((RAW, WIDTH, HEIGHT), "scan_many"),
            (5, "Can't scan a int"),
            (StringIO("text"), r'open\(path, "rb"\)'),
        ):
            with self.assertRaisesRegex(TypeError, message):
                SCANNER.scan(image)  # ty: ignore[invalid-argument-type]


if __name__ == "__main__":
    unittest.main()
