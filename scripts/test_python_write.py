#!/usr/bin/env python3
"""tapirscan.write against the native writer, read back by the scanner when present.

Build the writer first: ``python3 scripts/build_writer.py --native``.
"""

import os
import sys
import threading
import unittest
from fractions import Fraction
from pathlib import Path
from typing import Any, cast

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(
    0, os.environ.get("BARCODE_PYTHON_PACKAGE", str(ROOT / "bindings/python/src"))
)
os.environ.setdefault("TAPIRSCAN_LIBRARY_DIR", str(ROOT / "build/native"))

import tapirscan
from tapirscan import Format
from tapirscan.write import (
    Code,
    SymbolOptions,
    WrittenImage,
    encode,
    image,
    scene,
    svg,
)

HAS_READER = (
    Path(os.environ["TAPIRSCAN_LIBRARY_DIR"])
    / Path(
        tapirscan._library.library_path(None)  # noqa: SLF001
    ).name
).is_file()


def read(img: WrittenImage, formats: list[Format]) -> list[str]:
    """Scan a written image in Medium mode and return the sorted texts."""
    result = tapirscan.scan(
        img.pixel_image(),
        mode="medium",
        formats=formats,
    )
    return sorted(b.text for b in result.barcodes)


class WriteTest(unittest.TestCase):
    """tapirscan.write through the native writer ABI."""

    def test_encode(self) -> None:
        """Encode returns the module grid and its metadata."""
        ean = encode("EAN13", "400638133393")
        self.assertEqual(ean.text, "4006381333931")
        self.assertEqual(ean.kind, "linear")
        self.assertEqual(len(ean.modules), ean.grid_width * ean.grid_height)
        qr = encode("QRCode", b"\x00\xff", version=3, ecc=2)
        self.assertEqual((qr.grid_width, qr.grid_height), (29, 29))
        self.assertEqual(len(qr.grid()), 29)
        dm = encode("DataMatrix", "rect", shape="rectangular")
        self.assertLess(dm.grid_height, dm.grid_width)
        bad = "(01)09501101530004"
        self.assertTrue(encode("QRCode", bad, gs1=True))
        with self.assertRaisesRegex(Exception, "check digit"):
            encode("QRCode", bad, gs1=True, gs1_strict=True)
        kanji = "日" * 40
        plain = encode("QRCode", kanji.encode("shift_jis"), ecc=0)
        packed = encode("QRCode", kanji.encode("shift_jis"), ecc=0, multibyte=True)
        self.assertEqual((plain.grid_width, packed.grid_width), (37, 33))
        if HAS_READER:
            img = image("QRCode", kanji.encode("shift_jis"), ecc=0, multibyte=True)
            self.assertEqual(read(img, ["QRCode"]), [kanji])
        itf14 = encode("ITF", "1234567890123", variant="ITF14")
        self.assertEqual((itf14.format, itf14.variant), ("ITF", "ITF14"))
        self.assertEqual(itf14.text, "12345678901231")
        self.assertEqual(itf14.kind, "matrix")  # bearer box
        bare = encode("ITF", "1234567890123", variant=cast("Any", "itf14"), bearer=0)
        self.assertEqual((bare.kind, encode("ITF", "12").variant), ("linear", None))
        self.assertEqual(encode("DotCode", "dots").kind, "dots")

    def test_render(self) -> None:
        """Images and SVG come in the requested size and channels."""
        gray = image("Code128", "ABC", module_size=2.5, quiet_zone=4)
        self.assertEqual(gray.channels, 1)
        self.assertEqual(len(gray.data), gray.width * gray.height)
        rgba = image(
            "Aztec", "x", channels=4, foreground="#204080", background="ffffff00"
        )
        self.assertEqual(len(rgba.data), rgba.width * rgba.height * 4)
        fraction = image("Code128", "ABC", module_size=Fraction(5, 2), quiet_zone=4)  # type: ignore[arg-type]  # ty: ignore[invalid-argument-type]
        self.assertEqual(fraction.width, gray.width)
        doc = svg("PDF417", "svg", columns=2, module_size=2)
        self.assertTrue(doc.lstrip().startswith(("<svg", "<?xml")))

    def test_errors(self) -> None:
        """Bad formats, data, colours and options raise."""
        with self.assertRaisesRegex(ValueError, "unknown format"):
            encode("Nope", "x")
        with self.assertRaises(ValueError):
            encode("EAN13", "12ab")
        with self.assertRaisesRegex(ValueError, "colour"):
            image("QRCode", "x", foreground="red")
        with self.assertRaisesRegex(ValueError, "line breaks"):
            encode("EAN13", "1", add_on="1\nx=2")
        with self.assertRaisesRegex(TypeError, "unknown effect"):
            scene(100, 100, [], blurr=1)
        with self.assertRaisesRegex(TypeError, "unknown option 'verison'"):
            encode("QRCode", "x", verison=3)  # type: ignore[call-arg]
        with self.assertRaisesRegex(TypeError, "unknown option 'module_size'"):
            encode("QRCode", "x", module_size=3)  # type: ignore[call-arg]
        with self.assertRaisesRegex(ValueError, "channels must be 1 or 4"):
            image("QRCode", "x", channels=3)  # type: ignore[arg-type]  # ty: ignore[invalid-argument-type]
        with self.assertRaisesRegex(TypeError, "unknown option"):
            scene(100, 100, [Code("QRCode", "x", options={"verison": 3})])  # type: ignore[typeddict-unknown-key]  # ty: ignore[invalid-argument-type, invalid-key]
        with self.assertRaisesRegex(ValueError, "opaque"):
            scene(100, 100, [], background="solid:ffffff80")

    def test_scene_is_deterministic(self) -> None:
        """A seed reproduces a scene, and its codes read back."""
        codes = [
            Code("QRCode", "scene", at=(180, 240), module_px=4, rotate=15),
            Code("EAN13", "400638133393", at=(470, 240), module_px=2, tilt=(10, 0)),
        ]
        a = scene(
            640, 480, codes, seed=11, background="clutter", noise=2, jpeg_quality=80
        )
        b = scene(
            640, 480, codes, seed=11, background="clutter", noise=2, jpeg_quality=80
        )
        self.assertEqual(a.image.data, b.image.data)
        self.assertEqual([c.text for c in a.codes], ["scene", "4006381333931"])
        self.assertEqual(len(a.codes[0].corners), 4)
        tile = WrittenImage(4, 4, 1, bytes([90]) * 16)
        rgb = scene(200, 200, [Code("Aztec", "c")], color=True, background=tile)
        self.assertEqual(len(rgb.image.data), 200 * 200 * 4)
        if HAS_READER:
            self.assertEqual(
                read(a.image, ["QRCode", "EAN13"]), ["4006381333931", "scene"]
            )

    def test_threads(self) -> None:
        """Concurrent calls from threads keep their outputs apart."""
        errors: list[BaseException] = []

        def work(i: int) -> None:
            try:
                for j in range(20):
                    text = f"t{i}-{j}"
                    self.assertEqual(encode("QRCode", text).text, text)
            except BaseException as e:  # noqa: BLE001
                errors.append(e)

        threads = [threading.Thread(target=work, args=(i,)) for i in range(4)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        self.assertEqual(errors, [])

    @unittest.skipUnless(HAS_READER, "scanner library not built")
    def test_round_trip(self) -> None:
        """Rendered symbols read back through the scanner."""
        cases: list[tuple[Format, str, SymbolOptions]] = [
            ("QRCode", "https://example.com/tapir", {}),
            ("DataMatrix", "Tapirscan", {}),
            ("Code128", "ABC-123", {}),
            ("PDF417", "stacked", {"columns": 3}),
        ]
        for fmt, data, options in cases:
            img = image(fmt, data, module_size=3, **options)
            self.assertEqual(read(img, [fmt]), [data], fmt)

    @unittest.skipUnless(HAS_READER, "scanner library not built")
    def test_composite_parts(self) -> None:
        """A GS1 Composite read names its linear part."""
        img = image("EAN13", "331234567890", composite="(99)1234-abcd", module_size=3)
        (barcode,) = tapirscan.scan(
            img.pixel_image(), mode="medium", formats=["GS1Composite"]
        ).barcodes
        self.assertEqual(barcode.format, "GS1Composite")
        self.assertEqual(barcode.text, "0103312345678903991234-abcd")
        self.assertEqual(barcode.composite, tapirscan.Composite("EAN13", 16))
        self.assertEqual(
            barcode.as_dict()["composite"],
            {"linear_format": "EAN13", "linear_length": 16},
        )
        (linear,) = tapirscan.scan(
            img.pixel_image(), mode="medium", formats=["EAN13"]
        ).barcodes
        self.assertIsNone(linear.composite)


if __name__ == "__main__":
    unittest.main()
