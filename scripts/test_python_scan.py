#!/usr/bin/env python3
"""The Python API around a scan: results, options, threads, content, the command."""

import copy
import ctypes
import gc
import inspect
import json
import os
import pickle
import re
import subprocess
import sys
import tempfile
import threading
import time
import typing
import unittest
import weakref
from collections import Counter
from collections.abc import Callable, Iterator
from concurrent.futures import ThreadPoolExecutor
from contextlib import redirect_stderr, redirect_stdout
from dataclasses import FrozenInstanceError
from io import BytesIO, StringIO
from pathlib import Path
from typing import Any
from unittest.mock import patch

from fixture_data import CODABAR_SYMBOLS, TEXT, codabar, fixtures
from PIL import Image, ImageFilter
from typing_extensions import override

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = os.environ.get("BARCODE_PYTHON_PACKAGE", str(ROOT / "bindings/python/src"))
sys.path.insert(0, PACKAGE)
import tapirscan
from tapirscan import (
    Barcode,
    BarcodeFormat,
    ImageError,
    PixelImage,
    Point,
    Scanner,
    ScannerError,
    ScanResult,
    StructuredAppend,
    _library,
    write,
)
from tapirscan.__main__ import main
from tapirscan._content_registry import CONTENT_KINDS
from tapirscan._format_registry import FORMAT_BITS
from tapirscan._reader import _barcode
from tapirscan.write._native import writer

PIXELS = {
    name: PixelImage(data, width=width, height=height, channels=channels, stride=stride)
    for name, data, width, height, channels, stride, _ in fixtures()
}
IMAGE = PIXELS["gray"]
PAIR = PIXELS["same-value-pair"]
BLANK = PixelImage(b"\xff" * 10_000, width=100, height=100)
WRONG = PixelImage(b"", width=100, height=100)
SQUARE = (Point(0, 0), Point(10, 0), Point(10, 10), Point(0, 10))


def pickled(value: Any) -> Any:  # noqa: ANN401
    """Return what arrives in another process."""
    return pickle.loads(pickle.dumps(value))  # noqa: S301


class Results(unittest.TestCase):
    """What a scan returns."""

    def test_sequence(self) -> None:
        """A result is a sequence of its barcodes."""
        result = tapirscan.scan(PAIR)
        first, second = result
        self.assertEqual(result.barcodes, (first, second))
        self.assertEqual((result[0], result[-1], result[:1]), (first, second, (first,)))
        self.assertEqual(list(reversed(result)), [second, first])
        self.assertEqual(result.index(second), 1)
        self.assertIn(first, result)
        self.assertEqual(result.values, [TEXT, TEXT])
        self.assertEqual(result.image_size, (PAIR.width, PAIR.height))
        self.assertEqual(result, tapirscan.scan(PAIR))
        self.assertEqual(len({result, tapirscan.scan(PAIR)}), 1)
        blank = tapirscan.scan(BLANK)
        self.assertFalse(blank)
        self.assertEqual((len(blank), blank.values), (0, []))
        with self.assertRaises(FrozenInstanceError):
            first.text = "changed"  # ty: ignore[invalid-assignment]

    def test_order(self) -> None:
        """The barcode with the most support comes first."""
        for mode in ("low", "medium", "high"):
            support = [barcode.support for barcode in tapirscan.scan(PAIR, mode=mode)]
            self.assertEqual(support, sorted(support, reverse=True))
            self.assertGreater(support[-1], 0)

    def test_barcode(self) -> None:
        """Text and format are enough to make one, and the format is a string."""
        barcode = Barcode(TEXT, BarcodeFormat.EAN13, polygon=SQUARE)
        self.assertEqual(barcode.format, "EAN13")
        self.assertEqual(f"{barcode.format}", "EAN13")
        self.assertFalse(hasattr(barcode, "__dict__"))
        match barcode:
            case Barcode(text, "EAN13"):
                self.assertEqual(text, TEXT)
            case _:
                self.fail("A barcode matches its text and format")

    def test_repr(self) -> None:
        """A barcode is one short line, whatever it holds."""
        text = "https://example.com/" + "x" * 1000
        content = tapirscan.parse_content(text)
        barcode = Barcode(
            text,
            BarcodeFormat.QR_CODE,
            polygon=SQUARE,
            payload_bytes=text.encode(),
            content=content,
        )
        self.assertRegex(
            repr(barcode),
            r"^Barcode\('https://.{52}…', QRCode, rect=\(0, 0, 10, 10\), content=URL\)",
        )
        result = tapirscan.scan(PAIR)
        self.assertEqual(repr(result).count("\n  Barcode("), 2)
        self.assertEqual(repr(tapirscan.scan(BLANK)), "ScanResult([])")
        self.assertLess(len(repr(Scanner().inspect(IMAGE))), 200)

    def test_rect(self) -> None:
        """The rectangle is in whole pixels and never starts before the image."""
        corners = (Point(-2.5, -0.1), Point(7.2, 1), Point(8, 5.5), Point(-1, 6))
        barcode = Barcode("", BarcodeFormat.QR_CODE, polygon=corners)
        self.assertEqual(barcode.rect, (0, 0, 8, 6))
        self.assertEqual(barcode.rect.box, (0, 0, 8, 6))
        moved = tuple(Point(x + 10, y + 20) for x, y in corners)
        rect = Barcode(
            "",
            BarcodeFormat.QR_CODE,
            polygon=typing.cast("tuple[Point, Point, Point, Point]", moved),
        ).rect
        self.assertEqual(rect, (7, 19, 11, 7))
        self.assertEqual((rect.right, rect.bottom), (18, 26))
        self.assertEqual(rect.box, (7, 19, 18, 26))
        square = Barcode("", BarcodeFormat.QR_CODE, polygon=SQUARE)
        self.assertEqual(square.center, Point(5, 5))
        outside = tuple(Point(x - 20, y - 20) for x, y in corners)
        rect = Barcode(
            "",
            BarcodeFormat.QR_CODE,
            polygon=typing.cast("tuple[Point, Point, Point, Point]", outside),
        ).rect
        self.assertEqual(rect, (0, 0, 0, 0))

    def test_plain_corners(self) -> None:
        """A barcode made from plain pairs works like one from points."""
        corners: Any = ((0, 0), (10, 0), (10, 10), (0, 10))
        plain = Barcode("", BarcodeFormat.QR_CODE, polygon=corners)
        points = Barcode("", BarcodeFormat.QR_CODE, polygon=SQUARE)
        for value in ("rect", "center"):
            self.assertEqual(getattr(plain, value), getattr(points, value))
        self.assertEqual(
            (repr(plain), plain.as_dict()), (repr(points), points.as_dict())
        )

    def test_as_dict(self) -> None:
        """Every field is there in values that JSON knows."""
        result = Scanner().inspect(IMAGE)
        exported = result.as_dict()
        self.assertEqual(json.loads(json.dumps(exported)), exported)
        self.assertNotIn("diagnostics", exported)
        self.assertEqual(exported["image_size"], {"width": 480, "height": 180})
        self.assertEqual(exported["values"], result.values)
        self.assertEqual(exported["barcodes"], [result[0].as_dict()])
        self.assertEqual(exported["barcodes"][0]["rect"], result[0].rect._asdict())
        text = "WIFI:S:Cafe;T:WPA;;"
        barcode = Barcode(
            text,
            BarcodeFormat.QR_CODE,
            polygon=SQUARE,
            payload_bytes=b"\x00\xff",
            content=tapirscan.parse_content(text),
            structured_append=StructuredAppend(1, 2, "id"),
        ).as_dict()
        self.assertEqual(json.loads(json.dumps(barcode)), barcode)
        self.assertEqual(barcode["payload_bytes"], [0, 255])
        self.assertEqual(barcode["structured_append"]["index"], 1)
        self.assertEqual(
            barcode["content"],
            {
                "kind": "WiFi",
                "fields": [
                    {"name": "ssid", "value": "Cafe"},
                    {"name": "security", "value": "WPA"},
                ],
            },
        )

    def test_pickle(self) -> None:
        """Results and errors reach other processes."""
        for value in (tapirscan.scan(PAIR), Scanner().inspect(IMAGE)):
            self.assertEqual(pickled(value), value)
            self.assertEqual(copy.deepcopy(value), value)
        for error in (
            ImageError("no image"),
            ScannerError(4, "broken"),
            write.WriteError("data_too_long", "too long"),
        ):
            other = pickled(error)
            self.assertIs(type(other), type(error))
            self.assertEqual(str(other), str(error))
            self.assertEqual(vars(other), vars(error))
            self.assertIn(type(error).__module__, ("tapirscan", "tapirscan.write"))

    def test_type_hints(self) -> None:
        """The types of the fields resolve at runtime, as Pydantic needs."""
        for module in (tapirscan, write, write.scenes):
            for name in module.__all__:
                value = getattr(module, name)
                if not isinstance(value, type):
                    continue
                if sys.version_info < (3, 11) and "NotRequired" in str(
                    inspect.get_annotations(value)
                ):
                    continue  # The name is in typing_extensions only.
                with self.subTest(name=name):
                    hints = typing.get_type_hints(value)
                    fields = getattr(value, "__dataclass_fields__", ())
                    self.assertLessEqual(set(fields), set(hints))
        self.assertIn("path", typing.get_type_hints(write.WrittenImage.save))

    def test_absent_fields(self) -> None:
        """Absent and empty fields stay distinct; embedded NUL bytes survive."""
        # text, payload, add-on, append ID; gs1, initialization, parity
        for fields, flags in (
            ((b"a\x00b", None, b"", None), (0, 1, -1)),
            ((b"", b"\x00\xff", None, b"group"), (1, 0, 7)),
        ):
            library = typing.cast("ctypes.CDLL", _OneBarcode(fields, flags))
            barcode = _barcode(library, 1, 0)
            text, payload, add_on, append_id = fields
            gs1, initialization, parity = flags
            with self.subTest(text=text):
                self.assertEqual(barcode.text, (text or b"").decode())
                self.assertEqual(barcode.payload_bytes, payload)
                self.assertEqual(barcode.ean_add_on, None if add_on is None else "")
                self.assertIs(barcode.gs1, bool(gs1))
                self.assertIsNone(barcode.symbology_identifier)
                self.assertIs(barcode.reader_initialization, bool(initialization))
                self.assertEqual(
                    barcode.structured_append,
                    StructuredAppend(
                        2,
                        3,
                        None if append_id is None else "group",
                        None if parity < 0 else parity,
                    ),
                )

    def test_codabar_start_stop(self) -> None:
        """Codabar's start and stop characters are not in the text."""
        pixels = codabar()
        image = PixelImage(pixels, width=480, height=len(pixels) // 480)
        result = tapirscan.scan(image, formats="Codabar")
        self.assertEqual(
            Counter((read.text, read.codabar_start_stop) for read in result),
            Counter((data, start + stop) for start, data, stop in CODABAR_SYMBOLS),
        )
        self.assertIsNone(tapirscan.scan(IMAGE)[0].codabar_start_stop)
        self.assertEqual(result[0].symbology_identifier, "]F0")
        self.assertEqual(result[0].as_dict()["symbology_identifier"], "]F0")


class _OneBarcode:
    """A native library with one hand-made barcode."""

    def __init__(
        self, fields: tuple[bytes | None, ...], flags: tuple[int, int, int]
    ) -> None:
        self.fields, self.flags = fields, flags

    def tapirscan_result_barcode(self, _result: int, _index: int, out: Any) -> None:  # noqa: ANN401
        found = out._obj  # noqa: SLF001
        found.format = FORMAT_BITS["QRCode"]
        found.gs1, found.reader_initialization, found.structured_append_parity = (
            self.flags
        )
        found.structured_append_index, found.structured_append_count = 2, 3
        (
            found.text_length,
            found.payload_bytes_length,
            found.ean_add_on_length,
            found.structured_append_id_length,
        ) = (2**64 - 1 if field is None else len(field) for field in self.fields)

    def tapirscan_result_copy(
        self,
        _result: int,
        _index: int,
        field: int,
        out: Any,  # noqa: ANN401
        size: int,
    ) -> None:
        if field >= len(self.fields):
            raise ScannerError(1, "no such field")
        data = (self.fields[field] or b"") + b"\0"
        ctypes.memmove(out, data, min(size, len(data)))

    def tapirscan_parse_barcode_content(self, *_: object) -> None:
        """Find no content."""


class Scanners(unittest.TestCase):
    """The options of a scan and the life of a `Scanner`."""

    def test_scan_first(self) -> None:
        """One barcode of two, or None."""
        first = tapirscan.scan_first(PAIR)
        self.assertEqual(first.text if first else None, TEXT)
        self.assertIsNone(tapirscan.scan_first(BLANK))
        scanner = Scanner()
        self.assertEqual(scanner.scan_first(PAIR), first)
        self.assertIsNone(scanner.scan_first(PAIR, formats="QRCode"))
        self.assertEqual(len(scanner.scan(PAIR)), 2)

    def test_scan_first_stops(self) -> None:
        """The native scanner is asked to stop, and only by `scan_first`."""
        scanner = Scanner()
        library = scanner._library  # noqa: SLF001
        asked = []

        def scan(*arguments: Any) -> None:  # noqa: ANN401
            asked.append(arguments[2]._obj.stop_after_first)  # noqa: SLF001
            library.tapirscan_scan(*arguments)

        with _replaced(scanner, scan):
            scanner.scan_first(PAIR)
            scanner.scan(PAIR)
        self.assertEqual(asked, [1, 0])

    def test_inspect(self) -> None:
        """An inspection adds to the scan, and its report agrees with the fields."""
        scanner = Scanner("high", formats="all")
        report = scanner.inspect(IMAGE)
        self.assertEqual(report.barcodes, scanner.scan(IMAGE).barcodes)
        self.assertEqual((report.mode, report.image_size), ("high", (480, 180)))
        self.assertGreater(report.elapsed_ms, 0)
        engine = report.diagnostics["scan"]["barcodes"]
        self.assertEqual(report.values, [found["text"] for found in engine])
        self.assertEqual(
            [barcode.polygon for barcode in report],
            [tuple(map(tuple, found["polygon"])) for found in engine],
        )
        gray = bytearray(IMAGE.data)
        for start in range(30 * 480, 150 * 480, 480):
            gray[start + 100 : start + 300] = b"\xff" * 200
        report = scanner.inspect(PixelImage(gray, width=480, height=180))
        self.assertFalse(report)
        self.assertIn(None, [region.format for region in report.undecoded])
        for region, plain in zip(
            report.undecoded, report.as_dict()["undecoded"], strict=True
        ):
            left, top, right, bottom = region.rect.box
            self.assertTrue(left < region.center.x < right)
            self.assertTrue(top < region.center.y < bottom)
            self.assertEqual(plain["rect"], region.rect._asdict())
        self.assertEqual(
            [region.polygon for region in report.undecoded],
            [
                tuple(map(tuple, region["polygon"]))
                for region in report.diagnostics["scan"]["regions"]
            ],
        )

    def test_scan_fetches_no_report(self) -> None:
        """The engine's report costs time, so only `inspect` asks for it."""
        scanner = Scanner()
        library = scanner._library  # noqa: SLF001
        with patch.object(library, "tapirscan_result_copy_json") as report:
            self.assertEqual(scanner.scan(IMAGE).values, [TEXT])
        report.assert_not_called()

    def test_reduced_image(self) -> None:
        """Above 32 MP the engine shrinks the image, but not the places."""
        scale = 20
        rows = (
            IMAGE.data[start : start + IMAGE.width]
            for start in range(0, len(IMAGE.data), IMAGE.width)
        )
        data = b"".join(
            bytes(value for value in row for _ in range(scale)) * scale for row in rows
        )
        large = PixelImage(data, width=480 * scale, height=180 * scale)
        report = Scanner().inspect(large)
        self.assertEqual(report.values, [TEXT])
        self.assertLess(report.diagnostics["scannedImageSize"][0], large.width)
        small = tapirscan.scan(IMAGE)[0].center
        self.assertAlmostEqual(report[0].center.x / scale, small.x, delta=2)
        self.assertAlmostEqual(report[0].center.y / scale, small.y, delta=20)

    def test_options(self) -> None:
        """Options are checked, kept and can't change."""
        scanner = Scanner()
        self.assertEqual(
            (scanner.mode, scanner.ean_add_on_policy, scanner.parallel),
            ("medium", "ignore", True),
        )
        self.assertEqual(scanner.formats, tapirscan.FORMAT_GROUPS["common"])
        with self.assertRaises(AttributeError):
            scanner.mode = "low"  # ty: ignore[invalid-assignment]
        wrong: dict[str, Any] = {
            "mode": "fast",
            "ean_add_on_policy": "Read",
            "parallel": "yes",
            "color_order": "rgb",
        }
        for name, value in wrong.items():
            with (
                self.subTest(name=name),
                self.assertRaisesRegex(ValueError, f"{name} must be .*{value!r}"),
            ):
                tapirscan.scan(IMAGE, **{name: value})

    def test_ean_add_on_policy(self) -> None:
        """An EAN without an add-on isn't read where one is required."""
        self.assertFalse(tapirscan.scan(IMAGE, ean_add_on_policy="require"))
        self.assertTrue(tapirscan.scan(IMAGE, ean_add_on_policy="read"))

    def test_parallel(self) -> None:
        """Threads never change the result."""
        one, several = (
            tapirscan.scan(PAIR, mode="high", formats="all", parallel=parallel)
            for parallel in (False, True)
        )
        self.assertEqual(one, several)

    def test_best_barcode_is_first(self) -> None:
        """The faint, blurred code that High reads on a copy is the better supported."""
        easy = write.image("EAN8", "1234567", module_size=2).to_pil().convert("L")
        hard = write.image("Code39", "TAPIR6711", module_size=3).to_pil().convert("L")
        hard = hard.rotate(25.6, Image.Resampling.BICUBIC, expand=True, fillcolor=255)
        hard = hard.filter(ImageFilter.GaussianBlur(2.01))
        scene = Image.new("L", (900, 420), 255)
        scene.paste(easy, (20, 40))
        scene.paste(hard.point([round(163 + 0.363 * v) for v in range(256)]), (380, 10))
        result = tapirscan.scan(scene, mode="high")
        self.assertEqual(result.values, ["TAPIR6711", "12345670"])
        self.assertGreater(result[0].support, result[1].support)

    def test_native_numbers(self) -> None:
        """The numbers of the options are those of the C header."""
        header = (ROOT / "bindings/c/include/tapirscan.h").read_text()
        asked = []

        def create(options: Any, *_: object) -> None:  # noqa: ANN401
            asked.append(options._obj)  # noqa: SLF001

        library = _library.scanner_library()
        with patch.object(library, "tapirscan_scanner_create", create):
            for mode in typing.get_args(tapirscan.Mode):
                Scanner(mode)
            for policy in typing.get_args(tapirscan.EanAddOnPolicy):
                Scanner(ean_add_on_policy=policy)
            for parallel in (False, True):
                Scanner(parallel=parallel)
        numbers = dict(re.findall(r"TAPIRSCAN_(\w+) = (\d+)", header))
        for field, names, created in (
            ("mode", ("MODE_LOW", "MODE_MEDIUM", "MODE_HIGH"), asked[:3]),
            (
                "ean_add_on_policy",
                ("EAN_ADD_ON_IGNORE", "EAN_ADD_ON_READ", "EAN_ADD_ON_REQUIRE"),
                asked[3:6],
            ),
            # The default is that of the environment, which Python never asks for.
            ("parallel", ("PARALLEL_OFF", "PARALLEL_ON"), asked[6:]),
        ):
            self.assertEqual(
                [int(numbers[name]) for name in names],
                [getattr(options, field) for options in created],
            )

    def test_close(self) -> None:
        """Closing is optional, can be repeated and ends the scanner."""
        with Scanner() as scanner:
            self.assertTrue(scanner.scan(IMAGE))
        scanner.close()
        with self.assertRaisesRegex(RuntimeError, "closed"):
            scanner.scan(IMAGE)

    def test_copies(self) -> None:
        """A copied or pickled scanner has the options, and works."""
        scanner = Scanner(
            "low", formats=["EAN13", "2D"], ean_add_on_policy="read", parallel=False
        )
        scanner.scan(IMAGE)
        for other in (pickled(scanner), copy.copy(scanner), copy.deepcopy(scanner)):
            self.assertEqual(repr(other), repr(scanner))
            scanner_idle, idle = scanner._idle, other._idle  # noqa: SLF001
            self.assertFalse(set(scanner_idle) & set(idle))
            self.assertEqual(other.scan(IMAGE).values, [TEXT])

    def test_threads_scan_at_once(self) -> None:
        """Scans of one scanner overlap, each in a native scanner of its own."""
        scanner = Scanner()
        library = scanner._library  # noqa: SLF001
        together = threading.Barrier(4, timeout=30)
        running: list[int] = []

        def scan(handle: int, *arguments: Any) -> None:  # noqa: ANN401
            running.append(handle)
            together.wait()  # Breaks if a scan has to wait for another.
            library.tapirscan_scan(handle, *arguments)

        with _replaced(scanner, scan), ThreadPoolExecutor(4) as pool:
            results = list(pool.map(scanner.scan, [IMAGE, PAIR, BLANK, IMAGE]))
        self.assertEqual([len(result) for result in results], [1, 2, 0, 1])
        self.assertEqual(len(set(running)), 4)
        self.assertEqual(sorted(scanner._idle), sorted(running))  # noqa: SLF001
        scanner.scan(IMAGE)
        self.assertEqual(len(scanner._idle), 4)  # noqa: SLF001

    def test_close_during_a_scan(self) -> None:
        """A running scan ends well, and its native scanner is freed."""
        scanner = Scanner()
        library = scanner._library  # noqa: SLF001

        def scan(*arguments: object) -> None:
            scanner.close()
            library.tapirscan_scan(*arguments)

        with _replaced(scanner, scan):
            self.assertEqual(scanner.scan(IMAGE).values, [TEXT])
        self.assertEqual(scanner._idle, [])  # noqa: SLF001

    def test_failed_scan(self) -> None:
        """The scanner stays usable, and an engine error is no `ImageError`."""
        scanner = Scanner()
        with self.assertRaises(ImageError):
            scanner.scan(WRONG)
        library = scanner._library  # noqa: SLF001

        def scan(_: int, *arguments: object) -> None:
            library.tapirscan_scan(2**60, *arguments)

        with _replaced(scanner, scan), self.assertRaises(ScannerError) as raised:
            scanner.scan(IMAGE)
        self.assertEqual(raised.exception.status, 2)
        self.assertRegex(str(raised.exception), r"handle.* \(status 2\)")
        self.assertEqual(scanner.scan(IMAGE).values, [TEXT])


class _replaced:  # noqa: N801
    """Let a scanner call another function in place of `tapirscan_scan`."""

    def __init__(self, scanner: Scanner, scan: Callable[..., None]) -> None:
        library = scanner._library  # noqa: SLF001

        class Library:
            tapirscan_scan = staticmethod(scan)

            def __getattr__(self, name: str) -> object:
                return getattr(library, name)

        self.patch = patch.object(scanner, "_library", Library())

    def __enter__(self) -> None:
        self.patch.start()

    def __exit__(self, *_: object) -> None:
        self.patch.stop()


class FormerNames(unittest.TestCase):
    """What 1.8.1 had under another name."""

    def test_errors_name_the_new_way(self) -> None:
        """The message holds what to write now, and it works."""
        former = {
            (tapirscan, "inspect"): "tapirscan.Scanner().inspect(image)",
            (tapirscan, "linear_formats"): 'tapirscan.FORMAT_GROUPS["1D"]',
            (tapirscan, "Format"): "tapirscan.BarcodeFormat",
            (tapirscan.scan(IMAGE), "best"): "result[0] if result else None",
            (tapirscan.scan(IMAGE), "image"): "result.image_size",
        }
        for (owner, name), now in former.items():
            with self.subTest(name=name):
                with self.assertRaisesRegex(AttributeError, re.escape(f"`{now}`")):
                    getattr(owner, name)
                self.assertFalse(hasattr(owner, name))
        with self.assertRaisesRegex(AttributeError, "'scann'$"):
            _ = typing.cast("Any", tapirscan).scann


class ManyImages(unittest.TestCase):
    """`scan_many`."""

    def test_input_order(self) -> None:
        """Slow images don't let the others pass."""
        images = [PAIR, BLANK, IMAGE, PIXELS["rotated"], BLANK] * 6
        expected = [tapirscan.scan(image) for image in images]
        for workers in (1, 3, None):
            with self.subTest(workers=workers):
                pairs = list(tapirscan.scan_many(iter(images), workers=workers))
                self.assertEqual([result for _, result in pairs], expected)
                for (scanned, _), image in zip(pairs, images, strict=True):
                    self.assertIs(scanned, image)
        self.assertEqual(list(tapirscan.scan_many([])), [])

    def test_early_stop(self) -> None:
        """A generator is read a little ahead only, and closed after the loop."""
        taken = []

        def frames() -> Iterator[PixelImage]:
            for number in range(1000):
                taken.append(number)
                yield IMAGE

        results = tapirscan.scan_many(frames(), workers=2)
        self.assertEqual(taken, [])
        self.assertEqual(next(results)[1].values, [TEXT])
        self.assertLessEqual(len(taken), 5)
        typing.cast("Any", results).close()
        self.assertLessEqual(len(taken), 5)
        self.assertFalse(
            [t for t in threading.enumerate() if t.name.startswith("tapirscan")]
        )

    def test_cancelled_scans(self) -> None:
        """What waits when the loop is left is not scanned."""
        started = []
        first, others = threading.Event(), threading.Event()
        shutdown = ThreadPoolExecutor.shutdown

        def frames() -> Iterator[PixelImage]:
            yield BLANK
            for number in range(1, 100):
                if number == 5:  # noqa: PLR2004 - the queue of 3 workers is full.
                    first.set()
                yield IMAGE

        def scan(_: Scanner, image: object, **_options: object) -> ScanResult:
            started.append(image)
            (first if image is BLANK else others).wait(30)
            return ScanResult((), tapirscan.ImageSize(1, 1))

        def stop(pool: ThreadPoolExecutor, **options: bool) -> None:
            shutdown(pool, wait=False, **options)
            others.set()
            shutdown(pool)

        with (
            patch.object(Scanner, "scan", scan),
            patch.object(ThreadPoolExecutor, "shutdown", stop),
        ):
            results = tapirscan.scan_many(frames(), workers=3)
            next(results)
            typing.cast("Any", results).close()
        self.assertLessEqual(len(started), 4)  # Without cancelling, 6.

    def test_slow_source(self) -> None:
        """A finished result doesn't wait until the queue is full."""
        taken = []

        def frames() -> Iterator[PixelImage]:
            for number in range(16):
                taken.append(number)
                yield BLANK
                time.sleep(0.05)

        next(tapirscan.scan_many(frames(), workers=8))
        self.assertLess(len(taken), 8)

    def test_failures(self) -> None:
        """A bad image ends the scan in its turn, or is a result of its own."""
        images = [IMAGE, WRONG, IMAGE]
        results = tapirscan.scan_many(images)
        self.assertEqual(next(results)[1].values, [TEXT])
        with self.assertRaisesRegex(ImageError, "100x100"):
            next(results)
        pairs = list(tapirscan.scan_many(images, return_exceptions=True))
        self.assertIs(pairs[1][0], WRONG)
        first, error, last = [result for _, result in pairs]
        self.assertEqual(first, last)
        self.assertIsInstance(error, ImageError)

    def test_failing_source(self) -> None:
        """The generator's own error is raised, also with `return_exceptions`."""

        def frames() -> Iterator[PixelImage]:
            yield from [IMAGE] * 5
            msg = "camera is gone"
            raise ConnectionError(msg)

        for return_exceptions in (False, True):
            results = tapirscan.scan_many(
                frames(), workers=8, return_exceptions=return_exceptions
            )
            read: list[object] = []
            with self.assertRaisesRegex(ConnectionError, "camera"):
                read.extend(results)
            self.assertEqual(len(read), 5)  # What came before is not lost.

    def test_kept_errors(self) -> None:
        """A program that keeps the exceptions doesn't keep the images."""

        class Upload(BytesIO):
            pass

        class Pixels(PixelImage):
            pass

        kept = []

        def images() -> Iterator[Any]:
            for image in (Upload(b"no image"), Pixels(b"", width=100, height=100)):
                kept.append(weakref.ref(image))
                yield image

        self.addCleanup(gc.enable)
        gc.disable()
        pairs = tapirscan.scan_many(images(), return_exceptions=True)
        errors = [error for _, error in pairs]
        self.assertEqual([type(error) for error in errors], [ImageError] * 2)
        self.assertEqual([image() for image in kept], [None, None])

    def test_options_at_the_call(self) -> None:
        """A wrong option is an error where it stands, not at the first result."""
        wrong: dict[str, Any] = {
            "formats": "QR",
            "mode": "fast",
            "workers": 0,
            "color_order": "GBR",
            "value_range": (1, 0),
        }
        for name, value in wrong.items():
            with self.subTest(name=name), self.assertRaises(ValueError):
                tapirscan.scan_many([IMAGE], **{name: value})
        for no_iterable in ("label.png", b"data", Path("label.png")):
            with self.assertRaisesRegex(TypeError, "iterable of images"):
                tapirscan.scan_many(no_iterable)  # ty: ignore[invalid-argument-type]

    def test_forwarded_options(self) -> None:
        """Every option reaches the scans."""
        [(_, result)] = tapirscan.scan_many([IMAGE], formats="QRCode")
        self.assertFalse(result)
        [(_, result)] = tapirscan.scan_many([IMAGE], ean_add_on_policy="require")
        self.assertFalse(result)


class Formats(unittest.TestCase):
    """Format selections."""

    def test_mixes(self) -> None:
        """Names, members and groups mix in any iterable, without repeats."""
        retail = tapirscan.FORMAT_GROUPS["retail"]
        self.assertEqual(retail, ("EAN13", "UPCA", "EAN8", "UPCE"))
        cases: list[tuple[Any, tuple[str, ...]]] = [
            (None, tapirscan.FORMAT_GROUPS["common"]),
            ("QRCode", ("QRCode",)),
            (BarcodeFormat.QR_CODE, ("QRCode",)),
            ("retail", retail),
            (["QRCode", "retail", "EAN13", "QRCode"], ("QRCode", *retail)),
            ({"QRCode": 1}, ("QRCode",)),
            ((name for name in ("EAN8", BarcodeFormat.ITF)), ("EAN8", "ITF")),
            (frozenset(["EAN8"]), ("EAN8",)),
        ]
        for selection, expected in cases:
            with self.subTest(selection=selection):
                formats = Scanner(formats=selection).formats
                self.assertEqual(formats, expected)
                self.assertTrue(all(type(name) is BarcodeFormat for name in formats))

    def test_groups(self) -> None:
        """Every group is a selection."""
        self.assertEqual(
            set(tapirscan.FORMAT_GROUPS), set(typing.get_args(tapirscan.FormatGroup))
        )
        for name, formats in tapirscan.FORMAT_GROUPS.items():
            self.assertEqual(Scanner(formats=name).formats, formats)
        self.assertEqual({str(name) for name in BarcodeFormat}, set(FORMAT_BITS))
        self.assertEqual(
            set(typing.get_args(tapirscan.FormatName)), {*map(str, BarcodeFormat)}
        )

    def test_gone_names(self) -> None:
        """The errors for names of 1.8.1 say what replaced them."""
        with self.assertRaisesRegex(ValueError, "'high' replaces it"):
            Scanner(typing.cast("Any", "very-high"))
        with self.assertRaisesRegex(AttributeError, "barcode.format, barcode.text"):
            _ = typing.cast("Any", tapirscan).ScanSession

    def test_messages(self) -> None:
        """A misspelled name gets the right one."""
        cases: list[tuple[Any, str]] = [
            ("QR", r"'QR'\. Did you mean 'QRCode'"),
            ("qr_code", r"'qr_code'\. Did you mean 'QRCode'\?"),
            (["EAN13", "EAN-8"], r"'EAN-8'\. Did you mean 'EAN8'\?"),
            ("Retail", r"Did you mean 'retail'\?"),
            ("Datamatrx", r"Did you mean 'DataMatrix'"),
            (["EAN13", "gs1"], r"""'gs1'\. Use \["extended", "GS1Composite"\]"""),
            ("common1D", r"""'common1D'\. Use \["retail", "Code128", """),
            ("ItalianPharmacode", r"Did you mean 'Code32'\?"),
            ("linear", r"'linear'\. Use '1D'\."),
            ("Pharmacy", r"Use 'PZN' for Germany or 'Code32' for Italy\."),
            ("nonsense", r"Unknown barcode format 'nonsense'\.$"),
            ([None], "Unknown barcode format None"),
            ([], "empty"),
        ]
        for selection, message in cases:
            with (
                self.subTest(selection=selection),
                self.assertRaisesRegex(ValueError, message),
            ):
                Scanner(formats=selection)
        with self.assertRaisesRegex(TypeError, "formats must be"):
            Scanner(formats=5)  # ty: ignore[invalid-argument-type]

    def test_one_scan(self) -> None:
        """Formats of one scan replace those of the scanner once."""
        scanner = Scanner(formats="QRCode")
        self.assertFalse(scanner.scan(IMAGE))
        self.assertTrue(scanner.scan(IMAGE, formats=["Code128", "EAN13"]))
        self.assertFalse(scanner.scan(IMAGE))


class Contents(unittest.TestCase):
    """`Content` and `parse_content`."""

    def parsed(
        self, source: str | Barcode, *, gs1: bool | None = None
    ) -> tapirscan.Content:
        """Parse a source that has content."""
        content = tapirscan.parse_content(source, gs1=gs1)
        if content is None:
            self.fail(f"No content in {source!r}")
        return content

    def test_mapping(self) -> None:
        """A content is a mapping to the first value of every name."""
        card = self.parsed("BEGIN:VCARD\nFN:Zoë\nTEL:1\nTEL:2\nEND:VCARD")
        self.assertEqual(card.kind, "Contact")
        self.assertEqual(card["phone"], "1")
        self.assertEqual(card.get_all("phone"), ["1", "2"])
        self.assertEqual(dict(card), {"name": "Zoë", "phone": "1"})
        self.assertEqual((len(card), "phone" in card), (2, True))
        self.assertEqual(card.fields, (("name", "Zoë"), ("phone", "1"), ("phone", "2")))
        self.assertIsNone(card.get("email"))
        self.assertEqual(card.get_all("email"), [])
        with self.assertRaises(KeyError):
            card["email"]
        with self.assertRaises(FrozenInstanceError):
            card.kind = "URL"  # ty: ignore[invalid-assignment]

    def test_equality(self) -> None:
        """Contents compare by kind and all fields, and with a dict as one."""
        card = self.parsed("BEGIN:VCARD\nFN:Zoë\nTEL:1\nTEL:2\nEND:VCARD")
        self.assertEqual(card, {"name": "Zoë", "phone": "1"})
        self.assertNotEqual(card, {"name": "Zoë"})
        self.assertNotEqual(card, tapirscan.Content(card.kind, card.fields[:2]))
        self.assertNotEqual(card, tapirscan.Content("URL", card.fields))
        self.assertEqual(pickled(card), card)
        self.assertEqual(len({card, pickled(card)}), 1)

    def test_never_empty(self) -> None:
        """A text without any field has no content, so a content is always true."""
        self.assertIsNone(tapirscan.parse_content("WIFI:S:;;"))
        self.assertIsNone(tapirscan.parse_content("plain text"))
        self.assertIsNone(tapirscan.parse_content(""))
        nothing: Any = None
        with self.assertRaisesRegex(TypeError, "a text or a Barcode, not a NoneType"):
            tapirscan.parse_content(nothing)
        self.assertTrue(self.parsed("https://example.com"))

    def test_escapes(self) -> None:
        """Values are without the escapes of their format."""
        wifi = self.parsed("WIFI:S:Cafe;T:WPA;P:se:cret\\;;;")
        self.assertEqual((wifi.kind, wifi["password"]), ("WiFi", "se:cret;"))

    def test_barcodes(self) -> None:
        """A barcode brings its GS1 flag and its format."""
        gs1 = Barcode(
            "0109506000134352", BarcodeFormat.CODE128, polygon=SQUARE, gs1=True
        )
        self.assertEqual(self.parsed(gs1)["01"], "09506000134352")
        self.assertIsNone(tapirscan.parse_content(gs1, gs1=False))
        self.assertIsNone(tapirscan.parse_content(gs1.text))
        self.assertEqual(self.parsed(gs1.text, gs1=True).kind, "GS1")
        # Alone, these digits could be anything.
        leitcode = Barcode("21348075012255", BarcodeFormat.ITF, polygon=SQUARE)
        self.assertIsNone(tapirscan.parse_content(leitcode.text))
        self.assertEqual(self.parsed(leitcode)["postalCode"], "21348")

    def test_kinds(self) -> None:
        """Every kind has the number of the native library."""
        library = _library.scanner_library()
        name = library.tapirscan_content_kind_name
        name.argtypes, name.restype = [ctypes.c_uint32], ctypes.c_char_p
        kinds = {code: kind.encode() for code, kind in CONTENT_KINDS.items()}
        last = len(kinds) + 1
        self.assertEqual(
            {code: name(code) for code in range(last + 1)},
            {0: None, **kinds, last: None},
        )
        self.assertEqual(
            set(CONTENT_KINDS.values()), set(typing.get_args(tapirscan.ContentKind))
        )


class CommandLine(unittest.TestCase):
    """The command `tapirscan`."""

    @classmethod
    @override
    def setUpClass(cls) -> None:
        """Write a label, a blank page and a file that is no image."""
        folder = tempfile.TemporaryDirectory()
        cls.addClassCleanup(folder.cleanup)
        cls.folder = Path(folder.name)
        for name, image in (("label.png", IMAGE), ("blank.png", BLANK)):
            size = (image.width, image.height)
            Image.frombytes("L", size, bytes(image.data)).save(cls.folder / name)
        (cls.folder / "notes.txt").write_text("no image")

    def run_command(self, *arguments: str) -> tuple[int, str, str]:
        """Return the exit status, the output and the errors."""
        output, errors = StringIO(), StringIO()
        files = [str(self.folder / name) if "." in name else name for name in arguments]
        with redirect_stdout(output), redirect_stderr(errors):
            try:
                status = main(files)
            except SystemExit as stop:
                status = typing.cast("int", stop.code)
        return status, output.getvalue(), errors.getvalue()

    def test_exit_status(self) -> None:
        """0 is a barcode, 1 is none, 2 is an error, also beside a barcode."""
        self.assertEqual(self.run_command("label.png"), (0, f"EAN13\t{TEXT}\n", ""))
        self.assertEqual(self.run_command("blank.png"), (1, "", ""))
        status, output, errors = self.run_command(
            "notes.txt", "label.png", "missing.png"
        )
        self.assertEqual(status, 2)
        self.assertEqual(output, f"{self.folder / 'label.png'}\tEAN13\t{TEXT}\n")
        self.assertRegex(errors, r"(?s)notes\.txt.*unknown file type.*missing\.png")
        self.assertNotIn("Traceback", errors)

    def test_options(self) -> None:
        """Formats are names in any spelling; a wrong one is explained."""
        status, output, _ = self.run_command("label.png", "-f", "qr-code,retail")
        self.assertEqual((status, output), (0, f"EAN13\t{TEXT}\n"))
        self.assertEqual(self.run_command("label.png", "-f", "qrcode")[0], 1)
        self.assertEqual(self.run_command("label.png", "--mode", "low")[0], 0)
        status, _, errors = self.run_command("label.png", "-f", "aztek")
        self.assertEqual(status, 2)
        self.assertIn("Did you mean 'Aztec'?", errors)
        status, output, _ = self.run_command("--version")
        self.assertEqual((status, output), (0, f"tapirscan {tapirscan.__version__}\n"))

    def test_json(self) -> None:
        """One JSON object for each file, also for one that can't be read."""
        status, output, errors = self.run_command(
            "--json", "label.png", "notes.txt", "blank.png"
        )
        label, notes, blank = map(json.loads, output.splitlines())
        self.assertEqual(status, 2)
        self.assertEqual(notes["file"], str(self.folder / "notes.txt"))
        self.assertIn(notes["error"], errors)
        expected = tapirscan.scan(self.folder / "label.png").as_dict()
        self.assertEqual(label, {"file": str(self.folder / "label.png"), **expected})
        self.assertEqual(blank["barcodes"], [])

    def test_control_characters(self) -> None:
        """A barcode can't steer the terminal, and other letters stay readable."""
        text = "\x1b[2J\x9b1m\r\n\u202eC:\\new\u3000Zoë"
        barcode = Barcode(text, BarcodeFormat.QR_CODE, polygon=SQUARE)
        result = ScanResult((barcode,), tapirscan.ImageSize(1, 1))
        with patch("tapirscan.__main__.scan_many", return_value=[("-", result)]):
            _, output, _ = self.run_command("label.png")
        self.assertEqual(
            output, "QRCode\t\\x1b[2J\\x9b1m\\r\\n\\u202eC:\\\\new\u3000Zoë\n"
        )

    def test_module(self) -> None:
        """`python -m tapirscan` reads the input and prints in any encoding."""
        image = (self.folder / "label.png").read_bytes()
        done = subprocess.run(
            [sys.executable, "-m", "tapirscan", "-"],
            input=image,
            capture_output=True,
            check=False,
            env={**os.environ, "PYTHONPATH": PACKAGE, "PYTHONIOENCODING": "ascii"},
        )
        self.assertEqual(done.stderr, b"")
        self.assertEqual(done.stdout.split(), [b"EAN13", TEXT.encode()])


class Package(unittest.TestCase):
    """The package and its native libraries."""

    def test_imports(self) -> None:
        """Pillow, NumPy and PyTorch load only when an image needs them."""
        program = (
            "import sys, tapirscan\n"
            "image = tapirscan.PixelImage(b'\\xff' * 100, width=10, height=10)\n"
            "assert not tapirscan.scan(image)\n"
            "print({'PIL', 'numpy', 'torch', 'typing_extensions'} & {*sys.modules})\n"
            "from tapirscan import write\n"
            "assert tapirscan.scan(write.image('QRCode', 'x')).values == ['x']\n"
            "print({'PIL', 'numpy', 'torch', 'typing_extensions'} & {*sys.modules})"
        )
        output = subprocess.check_output(
            [sys.executable, "-c", program], env={**os.environ, "PYTHONPATH": PACKAGE}
        )
        self.assertEqual(output.split(), [b"set()"] * 2)

    def test_public_names(self) -> None:
        """`__all__` is what the package has, without modules and private names."""
        modules = {
            name for name in vars(tapirscan) if f"tapirscan.{name}" in sys.modules
        }
        names = {name for name in vars(tapirscan) if not name.startswith("_")}
        self.assertEqual(names - modules, set(tapirscan.__all__) - {"__version__"})

    def test_missing_and_damaged_libraries(self) -> None:
        """The error names the file and the way out."""
        with (
            tempfile.TemporaryDirectory() as folder,
            patch.object(_library, "directory", Path(folder)),
        ):
            for name, use in (
                ("tapirscan", Scanner),
                ("tapirscan_write", lambda: write.svg("QRCode", "x")),
            ):
                writer.cache_clear()
                self.addCleanup(writer.cache_clear)
                for damaged in (False, True):
                    if damaged:
                        for prefix in ("", "lib"):
                            for suffix in ("dll", "dylib", "so"):
                                file = Path(folder) / f"{prefix}{name}.{suffix}"
                                file.write_bytes(b"no library")
                    with (
                        self.subTest(name=name, damaged=damaged),
                        self.assertRaisesRegex(
                            ImportError,
                            rf"{re.escape(folder)}.*{name}\..* Install a wheel",
                        ),
                    ):
                        use()

    def test_old_library(self) -> None:
        """A library with another interface isn't used."""
        with (
            patch.object(_library, "directory", Path("elsewhere")),
            patch("tapirscan._library.c.CDLL") as library,
        ):
            library.return_value.tapirscan_abi_version.return_value = 4
            with self.assertRaisesRegex(ImportError, "version 4, expected 8"):
                Scanner()
            library.return_value.tapirscan_scanner_create.assert_not_called()


if __name__ == "__main__":
    unittest.main()
