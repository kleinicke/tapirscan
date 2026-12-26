#!/usr/bin/env python3
"""tapirscan.write against the native writer, read back by the scanner when present.

Build the writer first: ``python3 scripts/build_writer.py --native``.
"""

import hashlib
import io
import os
import subprocess
import sys
import tempfile
import threading
import unittest
from collections.abc import Callable
from datetime import date, datetime, timedelta, timezone
from decimal import Decimal
from fractions import Fraction
from pathlib import Path
from typing import Any, Literal, cast, get_args

from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(
    0, os.environ.get("BARCODE_PYTHON_PACKAGE", str(ROOT / "bindings/python/src"))
)
import tapirscan
from tapirscan import FormatName, ImageInput, PixelImage, _library
from tapirscan.write import (
    Logo,
    SymbolOptions,
    WriteError,
    WrittenImage,
    encode,
    image,
    payload,
    svg,
    verify,
)
from tapirscan.write.scenes import (
    Code,
    CodeTruth,
    ImageBackground,
    RandomCode,
    Scene,
    SceneEffects,
    random_scene,
    scene,
)

HAS_READER = any(_library.directory.glob("*tapirscan.*"))

# Written formats the reader names the same way.
ReadBack = Literal["QRCode", "DataMatrix", "Code128", "PDF417"]


def read(img: WrittenImage, formats: list[FormatName]) -> list[str]:
    """Scan a written image in Medium mode and return the sorted texts."""
    result = tapirscan.scan(
        img.pixel_image(),
        mode="medium",
        formats=formats,
    )
    return sorted(b.text for b in result.barcodes)


def parity_cases() -> dict[str, bytes]:
    """Render what the JS tests repeat option for option; both pin the digests."""
    solid = cast("Any", {"type": "solid", "color": "14783c80"})
    return {
        "rgba_padded": image(
            "QRCode",
            "PARITY",
            module_size=4,
            channels=4,
            padding=(2, 3, 4, 5),
            foreground="c8141480",
            background="0a0ac8",
        ).data,
        "physical": image("QRCode", "PARITY", module_mm=0.25, dpi=300).data,
        "svg": svg("QRCode", "PARITY", module_mm=0.5, dpi=254, padding=5).encode(),
        "scene_rgba": scene(
            120,
            120,
            [
                Code(
                    "QRCode",
                    "PARITY",
                    at=(60, 60),
                    module_size=3,
                    foreground="c8141480",
                    background="f0f078c8",
                )
            ],
            seed=3,
            channels=4,
            background=solid,
        ).image.data,
    }


PARITY_DIGESTS: dict[str, str] = {
    "rgba_padded": "999f4f0b45f02cf6",
    "physical": "0fe9c780d1949b37",
    "svg": "a833310d082f929c",
    "scene_rgba": "83d7fed8dc8edb7b",
}


class WriteTest(unittest.TestCase):
    """tapirscan.write through the native writer ABI."""

    def test_encode(self) -> None:
        """Encode returns the module grid and its metadata."""
        ean = encode("EAN13", "400638133393")
        self.assertEqual(ean.text, "4006381333931")
        self.assertEqual(ean.kind, "linear")
        self.assertEqual(len(ean.modules), ean.grid_width * ean.grid_height)
        qr = encode("QRCode", b"\x00\xff", version=3, ecc="Q")
        self.assertEqual((qr.grid_width, qr.grid_height), (29, 29))
        self.assertEqual(len(qr.grid()), 29)
        dm = encode("DataMatrix", "rect", shape="rectangular")
        self.assertLess(dm.grid_height, dm.grid_width)
        elements = "(01)09501101530003(10)AB12(21)7"
        gs1 = encode("Code128", elements, gs1=True)
        self.assertEqual(gs1.text, "010950110153000310AB12\x1d217")
        self.assertEqual(gs1.printed, elements)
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

    @unittest.skipUnless(HAS_READER, "needs the native reader")
    def test_format_enum(self) -> None:
        """Enum members select the same formats as their names."""
        qr = tapirscan.BarcodeFormat.QR_CODE
        self.assertEqual(str(qr), "QRCode")
        self.assertEqual(f"{qr}", "QRCode")
        self.assertEqual(
            {str(name) for name in tapirscan.BarcodeFormat},
            set(get_args(FormatName)),
        )
        img = image("QRCode", "enum").pixel_image()
        selections: list[tapirscan.FormatSelection] = [qr, [qr], (qr, "QRCode")]
        for formats in selections:
            with tapirscan.Scanner(formats=formats) as scanner:
                (found,) = scanner.scan(img).barcodes
            self.assertEqual(found.format, qr)
            self.assertIs(found.format, qr)
            self.assertEqual(found.as_dict()["format"], "QRCode")
        self.assertEqual(encode(qr, "enum").modules, encode("QRCode", "enum").modules)

    def test_non_ascii_text(self) -> None:
        """Text gets ECI 26 (Code 128: Latin-1); bytes are written as given."""
        for fmt in ("QRCode", "DataMatrix", "PDF417", "Aztec"):
            text = encode(fmt, "café")
            marked = encode(fmt, "café".encode(), eci=26)
            self.assertEqual(text.modules, marked.modules, fmt)
            self.assertNotEqual(text.modules, encode(fmt, "café".encode()).modules, fmt)
            ascii_text = encode(fmt, "cafe")
            self.assertEqual(ascii_text.modules, encode(fmt, b"cafe").modules, fmt)
        latin = encode("Code128", "café")
        self.assertEqual(latin.modules, encode("Code128", b"caf\xe9").modules)
        self.assertEqual(latin.text, "café")
        with self.assertRaisesRegex(WriteError, "ISO 8859-1") as caught:
            encode("Code128", "5 €")
        self.assertEqual(caught.exception.code, "invalid_data")
        if HAS_READER:
            for fmt in ("QRCode", "DataMatrix", "PDF417", "Aztec"):
                drawn = image(fmt, "Zoë €5 日本")
                self.assertEqual(read(drawn, [fmt]), ["Zoë €5 日本"], fmt)
            self.assertEqual(read(image("Code128", "café ñ"), ["Code128"]), ["café ñ"])

    def test_render(self) -> None:
        """Images and SVG come in the requested size and channels."""
        gray = image("Code128", "ABC", module_size=2.5, quiet_zone=4)
        self.assertEqual(gray.channels, 1)
        self.assertEqual(len(gray.data), gray.width * gray.height)
        rgba = image("Aztec", "x", foreground="#204080", background="ffffff00")
        self.assertEqual(len(rgba.data), rgba.width * rgba.height * 4)
        fixed = image("Aztec", "x", channels=1, foreground="#204080")
        self.assertEqual(fixed.channels, 1)
        fraction = image("Code128", "ABC", module_size=Fraction(5, 2), quiet_zone=4)  # type: ignore[arg-type]
        self.assertEqual(fraction.width, gray.width)
        doc = svg("PDF417", "svg", columns=2, module_size=2)
        self.assertTrue(doc.lstrip().startswith(("<svg", "<?xml")))

    def test_exact_size(self) -> None:
        """`width` and `height` give the final image size."""
        ean = "400638133393"
        wide = image("EAN13", ean, width=1000, height=100)
        self.assertEqual((wide.width, wide.height), (1000, 100))
        self.assertEqual(image("EAN13", ean, width=400).width, 400)
        self.assertEqual(image("EAN13", ean, height=100).height, 100)
        qr = image("QRCode", "hello", width=100, height=1000)
        self.assertEqual((qr.width, qr.height), (100, 1000))
        data = "ABCDEFGHIJKL"
        with self.assertRaisesRegex(WriteError, "module") as caught:
            image("Code128", data, width=100, height=1000)
        self.assertEqual(caught.exception.code, "invalid_option")
        turned = image("Code128", data, width=100, height=1000, rotate=90)
        self.assertEqual((turned.width, turned.height), (100, 1000))
        with self.assertRaisesRegex(WriteError, "module_size"):
            image("EAN13", ean, width=400, module_size=2)
        with self.assertRaisesRegex(WriteError, "snap"):
            image("EAN13", ean, snap=True)
        with self.assertRaisesRegex(WriteError, "module_size"):
            image("EAN13", ean, module_size=0)
        doc = svg("QRCode", "hello", width=300, height=300)
        self.assertIn('width="300"', doc)

    def test_errors(self) -> None:
        """Bad formats, data, colors and options raise WriteError with a code."""

        def fails(code: str, pattern: str, call: Callable[[], object]) -> None:
            with self.assertRaisesRegex(WriteError, pattern) as caught:
                call()
            self.assertEqual(caught.exception.code, code)

        # Untyped handles: these calls are wrong on purpose.
        enc: Any = encode
        img: Any = image
        scn: Any = scene
        code: Any = Code
        invalid = "invalid_option"
        fails(invalid, "unknown format 'Nope'.$", lambda: enc("Nope", "x"))
        fails(invalid, "Did you mean 'QRCode'", lambda: enc("QR", "x"))
        fails("invalid_data", "", lambda: encode("EAN13", "12ab"))
        fails("data_too_long", "", lambda: encode("QRCode", "x" * 8000))
        fails(invalid, "L, M, Q, H: 'h'", lambda: enc("QRCode", "x", ecc="h"))
        fails(invalid, "for QR Code", lambda: encode("PDF417", "x", ecc="H"))
        fails(invalid, "`foreground`", lambda: image("QRCode", "x", foreground="red"))
        fails(invalid, "line breaks", lambda: encode("EAN13", "1", add_on="1\nx=2"))
        fails(invalid, "data must be str or bytes", lambda: enc("QRCode", 5))
        fails(invalid, "must be True or False", lambda: enc("QRCode", "x", gs1=1))
        fails(
            invalid,
            "`version` must be a number",
            lambda: enc("QRCode", "x", version="3"),
        )
        fails(invalid, "decoys", lambda: scn(100, 100, [], decoys=1.9))
        fails(invalid, "seed", lambda: scn(100, 100, [], seed=1.5))
        fails(invalid, "effect 'blurr'", lambda: scn(1, 1, [], effects={"blurr": 1}))
        fails(
            invalid,
            "option 'verison'. Did you mean 'version'. The names are add_on, bearer",
            lambda: enc("QRCode", "x", verison=3),
        )
        fails(invalid, "mean 'module_size'", lambda: img("QRCode", "x", moduleSize=3))
        fails(
            invalid, "option 'module_size'", lambda: enc("QRCode", "x", module_size=3)
        )
        fails(
            invalid, "`channels` must be 1 or 4", lambda: img("QRCode", "x", channels=3)
        )
        typo = code("QRCode", "x", options={"verison": 3})
        fails(invalid, "unknown option", lambda: scene(100, 100, [typo]))
        solid = {"type": "solid", "color": "ffffff80"}
        fails(invalid, "channels", lambda: scn(100, 100, [], background=solid))
        fails(
            invalid, "unknown background", lambda: scn(1, 1, [], background="clutter")
        )
        colour = {"type": "solid", "colour": "ffffff"}
        fails(invalid, "option 'colour'", lambda: scn(1, 1, [], background=colour))
        self.assertTrue(issubclass(WriteError, ValueError))

    def test_scene_is_deterministic(self) -> None:
        """A seed reproduces a scene, and its codes read back."""
        codes = [
            Code("QRCode", "scene", at=(180, 240), module_size=4, rotate=15),
            Code("EAN13", "400638133393", at=(470, 240), module_size=2, tilt=(10, 0)),
        ]
        options: dict[str, Any] = {
            "seed": 11,
            "background": {"type": "clutter"},
            "effects": {"noise": 2, "jpeg_quality": 80},
        }
        a = scene(640, 480, codes, **options)
        b = scene(640, 480, codes, **options)
        self.assertEqual(a.image.data, b.image.data)
        self.assertEqual([c.text for c in a.codes], ["scene", "4006381333931"])
        self.assertEqual(len(a.codes[0].corners), 4)
        tile = WrittenImage(4, 4, 1, bytes([90]) * 16)
        photo: ImageBackground = {"type": "image", "image": tile}
        rgb = scene(
            200, 200, [Code("Aztec", "c", at=(100, 100))], channels=4, background=photo
        )
        self.assertEqual(len(rgb.image.data), 200 * 200 * 4)
        if HAS_READER:
            self.assertEqual(
                read(a.image, ["QRCode", "EAN13"]), ["4006381333931", "scene"]
            )
        clear = scene(
            200,
            200,
            [Code("Aztec", "c", at=(100, 100))],
            channels=4,
            background={"type": "transparent"},
        )
        self.assertEqual(clear.image.channels, 4)
        self.assertEqual(set(clear.image.data[3::4]) >= {0, 255}, True)
        flat = clear.image.flatten()
        self.assertEqual(set(flat.data[3::4]), {255})
        self.assertEqual(clear.image.pixel_image().data, flat.data)

    def test_flatten(self) -> None:
        """Flatten composites over an opaque color and leaves opaque images."""
        data = bytes([0, 0, 0, 0, 10, 20, 30, 255, 0, 100, 200, 128])
        rgba = WrittenImage(3, 1, 4, data)
        self.assertEqual(
            list(rgba.flatten().data),
            [255, 255, 255, 255, 10, 20, 30, 255, 127, 177, 227, 255],
        )
        self.assertEqual(list(rgba.flatten("#102030").data[:4]), [16, 32, 48, 255])
        gray = image("QRCode", "x")
        self.assertIs(gray.flatten(), gray)
        with self.assertRaisesRegex(WriteError, "opaque"):
            rgba.flatten("ffffff80")

    def test_scene_options(self) -> None:
        """Distortion, damage and effect options reach the writer."""

        def render(
            change: dict[str, Any] | None = None, effects: SceneEffects | None = None
        ) -> Scene:
            return scene(
                400,
                300,
                [
                    Code(
                        "QRCode", "worn", at=(200, 150), module_size=5, **(change or {})
                    )
                ],
                seed=7,
                channels=4,
                background={"type": "solid", "color": "808080"},
                effects=effects,
            )

        plain = render().image.data
        changes: list[dict[str, Any]] = [
            {"crumple": 1.5},
            {"screen": 0.4},
            {"damage": 0.1},
            {"damage": 0.1, "damage_kind": "dropout"},
            {"occluders": [{"kind": "dirt", "at": (0.4, 0.4)}]},
            {"occluders": [{"kind": "sticker", "at": (0.5, 0.5)}]},
            {"occluders": [{"kind": "sticker", "at": (0.5, 0.5), "size": 2}]},
            {"specular": {"strength": 0.6, "position": 0.3, "width": 0.3}, "curve": 30},
            {"side_shade": 0.8, "curve": 40},
            {"bottle": {"color": "285a32", "cap": "ff0000", "top": 1}, "curve": 40},
            {"halftone": 0.5, "halftone_angles": (20, 70, 5, 40)},
            {"damage": 0.1, "damage_mix": (1, 0, 0, 0, 0, 0)},
            {"samples": 1},
            {"seed": 99, "damage": 0.1},
            {"grain": 0.6},
            {"rough_edges": 0.6},
            {"fade": 0.6},
            {"halftone": 0.5},
        ]
        for change in changes:
            self.assertNotEqual(render(change).image.data, plain, change)
        self.assertNotEqual(
            render({"curve": 40, "bottle": "#285a32"}).image.data,
            render({"curve": 40}).image.data,
        )
        self.assertNotEqual(render(effects={"chromatic": 3}).image.data, plain)
        self.assertNotEqual(render(effects={"warmth": 0.8}).image.data, plain)
        self.assertNotEqual(render(effects={"tint": -0.6}).image.data, plain)
        self.assertEqual(render().codes[0].visible, 1)
        cut = scene(
            200,
            200,
            [Code("QRCode", "cut", at=(10, 100), module_size=5)],
        )
        self.assertTrue(0 < cut.codes[0].visible < 1)
        bad: list[tuple[dict[str, Any], str]] = [
            ({"damage_kind": "scratch"}, "unknown damage_kind: scratch"),
            (
                {"occluders": [{"kind": "thumb", "at": (0.5, 0.5)}]},
                "unknown occluder: thumb",
            ),
            ({"bottle": "285a3280"}, "opaque"),
        ]
        for change, message in bad:
            with self.assertRaisesRegex(WriteError, message):
                render(change)

    def test_scene_ranges(self) -> None:
        """Values outside an option's range are errors; explicit ones win."""

        def render(change: dict[str, Any] | None = None, **options: Any) -> Scene:  # noqa: ANN401
            code = Code("QRCode", "range", at=(200, 200), **(change or {}))
            return scene(400, 400, [code], **options)

        bad_code: list[tuple[dict[str, Any], str]] = [
            ({"damage": 5}, "`damage` must be between 0 and 1, got 5"),
            ({"damage": -1}, "`damage`"),
            ({"damage": float("nan")}, "`damage` must be a number"),
            ({"curve": 170}, "`curve` must be between 0 and 80"),
            ({"warp": -2}, "`warp`"),
            ({"distance": -1}, "`distance`"),
            ({"module_size": 0}, "`module_size`"),
            ({"print_growth": 3}, "`print_growth`"),
            ({"tilt": (90, 0)}, "`tilt`"),
            ({"occluders": 2}, "`occluders` must be a list"),
            ({"occluders": [{"kind": "sticker", "at": (9, 0)}]}, "`occluder at`"),
            (
                {"specular": {"strength": 2, "position": 0, "width": 0.3}},
                "`specular strength`",
            ),
            ({"specular": {"strength": 0.5}}, "`specular` needs"),
            ({"side_shade": 2}, "`side_shade`"),
            ({"samples": 0}, "`samples`"),
            ({"damage_mix": (0, 0, 0, 0, 0, 0)}, "`damage_mix`"),
            ({"halftone_angles": (1, 2, 3)}, "`halftone_angles`"),
            ({"grain": 2}, "`grain`"),
            ({"grain": 0.5, "background": "transparent"}, "`grain`"),
            ({"rough_edges": -0.1}, "`rough_edges`"),
            ({"fade": 2}, "`fade`"),
            ({"bottle": "285a32"}, "`bottle`"),
            ({"bar_height": 0}, "`bar_height`"),
        ]
        for change, message in bad_code:
            with self.assertRaisesRegex(WriteError, message):
                render(change)
        bad_effects: list[tuple[Any, str]] = [
            ({"noise": float("nan")}, "`noise` must be a number"),
            ({"blur": -3}, "`blur`"),
            ({"salt_pepper": 5}, "`salt_pepper`"),
            ({"jpeg_quality": 200}, "`jpeg_quality` must be between 0 and 100"),
            ({"downsample": 0.5}, "`downsample`"),
        ]
        for effects, message in bad_effects:
            with self.assertRaisesRegex(WriteError, message):
                render(effects=effects)
        with self.assertRaisesRegex(WriteError, "`decoys` must be between 0 and 255"):
            render(decoys=256)
        compressed = render(effects={"jpeg_quality": 100}).image.data
        self.assertNotEqual(compressed, render().image.data)

    def test_random_scene(self) -> None:
        """The random layer draws open options from the seed into an exact scene."""
        spec = [
            RandomCode("QRCode", "drawn", module_size=4),
            RandomCode("EAN13", "400638133393", module_size=1, curve=(20, 30)),
        ]
        a = random_scene(700, 600, spec, seed=21, random=1)
        b = random_scene(700, 600, spec, seed=21, random=1)
        self.assertEqual(a, b)
        self.assertNotEqual(a, random_scene(700, 600, spec, seed=22, random=1))
        self.assertTrue(all(c.at is not None and c.seed is not None for c in a.codes))
        self.assertTrue(20 <= (a.codes[1].curve or 0) <= 30)  # noqa: PLR2004
        self.assertEqual([c.module_size for c in a.codes], [4, 1])
        shown = a.render()
        self.assertEqual(shown.image.data, a.render().image.data)
        exact = scene(
            700, 600, a.codes, seed=a.seed, effects=a.effects, channels=a.channels
        )
        self.assertEqual(exact.image.data, shown.image.data)
        # Adding a code leaves the others alone.
        more = random_scene(
            700, 600, [*spec, RandomCode("Aztec", "z")], seed=21, random=1
        )
        self.assertEqual(more.codes[1].tilt, a.codes[1].tilt)
        self.assertEqual(more.codes[1].seed, a.codes[1].seed)
        # Pinned values win; strength 0 draws nothing.
        pinned = random_scene(
            300,
            300,
            [RandomCode("QRCode", "p", at=(150, 150), tilt=(10, 0), damage=0.05)],
            seed=3,
            random=1,
        )
        self.assertEqual(pinned.codes[0].tilt, (10, 0))
        self.assertEqual(pinned.codes[0].damage, 0.05)
        quiet = random_scene(
            300, 300, [RandomCode("QRCode", "q", at=(150, 150))], seed=3, random=0
        )
        self.assertEqual(quiet.codes[0].tilt, (0, 0))
        self.assertEqual(quiet.codes[0].curve, 0)
        self.assertEqual(quiet.codes[0].occluders, [])
        drawn = random_scene(
            400,
            400,
            [
                RandomCode(
                    "QRCode",
                    "o",
                    at=(200, 200),
                    occluders=(2, 2),
                    occluder_kind="sticker",
                    curve=30,
                    bottle="285a32",
                )
            ],
            seed=9,
        )
        self.assertEqual(len(drawn.codes[0].occluders or []), 2)
        self.assertIsNotNone(drawn.codes[0].bottle)
        self.assertEqual(random_scene(100, 100, [], seed=2**64 - 1).seed, 2**64 - 1)
        fails: list[tuple[Callable[[], object], str]] = [
            (lambda: random_scene(100, 100, [], seed=2**64), "seed"),
            (lambda: random_scene(100, 100, [], seed=-1), "seed"),
            (lambda: random_scene(100, 100, [], random_effects=2), "`random_effects`"),
            (
                lambda: random_scene(
                    100, 100, [RandomCode("QRCode", "x", occluder_size=0)]
                ),
                "`occluder_size`",
            ),
            (
                lambda: random_scene(
                    100,
                    100,
                    [RandomCode("QRCode", "x", curve="maybe")],  # type: ignore[arg-type]
                ),
                "auto",
            ),
            (
                lambda: scene(100, 100, [RandomCode("QRCode", "x", at=(1, 1))]),
                "random_scene",
            ),
            (lambda: scene(100, 100, [Code("QRCode", "x")]), "needs `at`"),
            (
                lambda: scene(
                    100,
                    100,
                    [Code("QRCode", "x", at=(50, 50), background="transparent")],
                    background={"type": "transparent"},
                ),
                "channels",
            ),
        ]
        for call, message in fails:
            with self.assertRaisesRegex(WriteError, message):
                call()

    def test_outline_and_covered(self) -> None:
        """The truth follows curved labels and reports occlusion of linear codes."""

        def truth(**change: Any) -> CodeTruth:  # noqa: ANN401
            code = Code(
                "EAN13",
                "400638133393",
                at=(250, 150),
                module_size=3,
                bar_height=60,
                **change,
            )
            return scene(500, 300, [code], seed=5).codes[0]

        clean = truth(curve=60)
        self.assertEqual(clean.covered, 0)
        self.assertEqual(len(clean.outline), 64)
        self.assertEqual(clean.outline[::16], clean.corners)
        straight = (clean.corners[0][1] + clean.corners[1][1]) / 2
        self.assertGreater(abs(clean.outline[8][1] - straight), 2)
        finger = truth(
            occluders=[{"kind": "finger", "at": (0.5, 0.5), "size": 2}],
        )
        self.assertGreater(finger.covered, 0.02)

    def test_glare_is_one_spot(self) -> None:
        """Glare is an object with its position; a bare number is an error."""
        glare = {"strength": 1, "x": 0.9, "y": 0.1, "radius": 0.1}
        image_ = scene(
            200,
            200,
            [Code("QRCode", "spot", at=(100, 100), module_size=4)],
            seed=4,
            background={"type": "solid", "color": "808080"},
            effects=cast("SceneEffects", {"glare": glare}),
        ).image
        px = image_.data[(20 * 200 + 180) * image_.channels]
        self.assertGreater(px, 240)
        self.assertLess(image_.data[(180 * 200 + 20) * image_.channels], 200)
        with self.assertRaises(WriteError):
            scene(200, 200, [], effects=cast("SceneEffects", {"glare": 0.5}))

    def test_human_readable(self) -> None:
        """Text and guard bars widen the margins; truth carries the printed line."""
        self.assertEqual(encode("EAN13", "400638133393").printed, "4 006381 333931")
        self.assertEqual(encode("QRCode", "x").printed, "")
        data = "400638133393"
        plain = image("EAN13", data, module_size=2, guard_bars=False)
        text = image("EAN13", data, module_size=2, human_readable=True)
        guards = image("EAN13", data, module_size=2)
        self.assertEqual((plain.width, plain.height), (226, 138))
        self.assertEqual((text.width, text.height), (226, 158))
        self.assertEqual((guards.width, guards.height), (226, 148))
        # False is not the same as unset (on): text without longer guards.
        flat = image("EAN13", data, human_readable=True, guard_bars=False)
        long = image("EAN13", data, human_readable=True)
        self.assertNotEqual(flat.data, long.data)
        stars = svg("Code39", "AB", human_readable=True, asterisks=True)
        self.assertGreater(len(stars), len(svg("Code39", "AB", human_readable=True)))
        with self.assertRaisesRegex(WriteError, "human_readable"):
            svg("EAN13", data, human_readable=cast("Any", 1))
        made = scene(
            500, 300, [Code("EAN13", data, at=(250, 150), human_readable=True)]
        )
        self.assertEqual(made.codes[0].printed, "4 006381 333931")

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
        cases: list[tuple[ReadBack, str, SymbolOptions]] = [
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
        self.assertEqual(
            barcode.composite, tapirscan.Composite(tapirscan.BarcodeFormat.EAN13, 16)
        )
        self.assertEqual(
            barcode.as_dict()["composite"],
            {"linear_format": "EAN13", "linear_length": 16},
        )
        (linear,) = tapirscan.scan(
            img.pixel_image(), mode="medium", formats=["EAN13"]
        ).barcodes
        self.assertIsNone(linear.composite)

    def test_physical_size_padding_and_rgba(self) -> None:
        """moduleMm/dpi, padding and RGBA colors; the JS tests pin the same digests."""
        px = image("QRCode", "PARITY", module_size=5)
        mm = image("QRCode", "PARITY", module_mm=0.5, dpi=cast("Any", Fraction(254)))
        self.assertEqual((mm.data, mm.dpi, px.dpi), (px.data, 254, None))
        with Image.open(io.BytesIO(mm.png())) as opened:
            self.assertAlmostEqual(opened.info["dpi"][0], 254, delta=0.01)
        self.assertNotIn(b"pHYs", px.png())
        padded = image("QRCode", "PARITY", module_size=5, padding=(3, 5, 7, 11))
        self.assertEqual((padded.width, padded.height), (px.width + 8, px.height + 18))
        self.assertEqual(
            image("QRCode", "PARITY", module_size=5, padding=4).width, px.width + 8
        )
        fitted = image("QRCode", "PARITY", width=300, height=200, padding=10)
        self.assertEqual((fitted.width, fitted.height), (300, 200))
        for bad in (
            {"module_mm": 0.5},
            {"dpi": 300},
            {"module_mm": 0.5, "dpi": 300, "module_size": 2},
            {"module_mm": 0.5, "dpi": 300, "width": 100},
        ):
            with self.assertRaises(WriteError, msg=str(bad)):
                image("QRCode", "PARITY", **cast("Any", bad))
        with self.assertRaises(WriteError):
            image("QRCode", "PARITY", padding=cast("Any", (1, 2, 3)))
        with self.assertRaises(WriteError):
            image("QRCode", "PARITY", width=20, padding=10)
        doc = svg("QRCode", "PARITY", module_mm=0.5, dpi=254, padding=5)
        self.assertIn('width="', doc)
        self.assertIn("mm", doc)
        self.assertIn("translate(5 5)", doc)

        # Translucent ink composites over the background; the middle of a
        # finder pattern module is the ink over blue at half strength.
        inked = image(
            "QRCode",
            "PARITY",
            module_size=4,
            channels=4,
            foreground="c8000080",
            background="0000c8",
        )
        colors = {inked.data[i : i + 4] for i in range(0, len(inked.data), 4)}
        self.assertIn(bytes([0, 0, 200, 255]), colors)
        self.assertIn(bytes([100, 0, 100, 255]), colors)
        with self.assertRaisesRegex(WriteError, "channels"):
            scene(
                64,
                64,
                [Code("QRCode", "x", at=(32, 32))],
                background={"type": "solid", "color": "14783c80"},
            )
        translucent = scene(
            64,
            64,
            [Code("QRCode", "x", at=(32, 32), module_size=2)],
            channels=4,
            background={"type": "solid", "color": "14783c80"},
        )
        self.assertEqual(translucent.image.data[3], 0x80)

        digests = {
            name: hashlib.sha256(value).hexdigest()[:16]
            for name, value in parity_cases().items()
        }
        self.assertEqual(digests, PARITY_DIGESTS)


LONG_URL = "https://example.com/tapirscan/styled/qr/codes?with=a-long-payload"


def blue_logo(**options: Any) -> Logo:  # noqa: ANN401
    """Build a solid blue RGBA square."""
    return Logo(Image.new("RGBA", (16, 16), (20, 120, 190)), size=0.15, **options)


class StyledQrTest(unittest.TestCase):
    """Styled QR Codes and verify through the native writer."""

    def test_shapes_and_logo(self) -> None:
        """Shapes change the SVG; a logo is an image element and implies ecc H."""
        plain = svg("QRCode", "styled")
        self.assertNotIn("<image", plain)
        self.assertIn("A0.5 0.5", svg("QRCode", "styled", module_shape="rounded"))
        self.assertIn("A0.45 0.45", svg("QRCode", "styled", module_shape="dots"))
        eyes = svg("QRCode", "styled", eye_shape="circle", eye_color="#aa0000")
        self.assertIn("aa0000", eyes)
        self.assertIn("A3.5 3.5", eyes)
        self.assertNotEqual(svg("QRCode", "styled", eye_shape="rounded"), plain)
        square = svg("QRCode", "styled", module_shape="square", eye_shape="square")
        self.assertEqual(square, plain)
        for shape in ("square", "rounded", "dots"):
            for eye in ("square", "rounded", "circle"):
                img = image("QRCode", "styled", module_shape=shape, eye_shape=eye)
                base = image("QRCode", "styled")
                self.assertEqual((img.width, img.height), (base.width, base.height))
                self.assertEqual(len(img.data), img.width * img.height)
        logo = blue_logo()
        self.assertIn("<image ", svg("QRCode", LONG_URL, version=20, logo=logo))
        a = image("QRCode", LONG_URL, version=20, logo=logo)
        self.assertEqual(a.channels, 4)
        self.assertEqual(a, image("QRCode", LONG_URL, version=20, logo=logo, ecc="H"))
        with self.assertRaisesRegex(WriteError, "logo"):
            image("QRCode", LONG_URL, version=20, logo=logo, ecc=0)
        link = image("QRCode", "https://example.com", logo=Logo(logo.image))
        self.assertEqual(link.width, 4 * (4 + 41 + 4))  # Version 6 instead of 3.
        ellipse = Logo(image("QRCode", "x"), size=0.15, round=True, margin=2)
        self.assertIn("<image ", svg("QRCode", LONG_URL, version=20, logo=ellipse))

    def test_pictures(self) -> None:
        """A logo and a scene's background are given like an image to scan."""
        picture = Image.new("RGBA", (6, 4), (200, 30, 30))
        picture.putpixel((0, 0), (0, 0, 0, 0))
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "logo.png"
            picture.save(path)
            rows = [picture.crop((0, y, 6, y + 1)).tobytes() for y in range(4)]
            padded = (b"-" * 8).join(rows)
            pixels = PixelImage(padded, width=6, height=4, channels=4, stride=32)
            kinds: list[ImageInput] = [str(path), path, path.read_bytes(), pixels]
            kinds.append(picture)
            options = {"version": 10, "module_size": 2}
            logos = [image("QRCode", "x", logo=kind, **options) for kind in kinds]  # type: ignore[arg-type]
            wrapped = image(
                "QRCode", "x", logo=Logo(picture), version=10, module_size=2
            )
            for kind in kinds:
                drawn = scene(6, 4, [], background={"type": "image", "image": kind})
                self.assertEqual(drawn.image.data[1], 81)  # The luma of the red.
                if kind is not pixels:  # Clear parts are white.
                    self.assertEqual(drawn.image.data[0], 255)
        self.assertTrue(all(logo == wrapped for logo in logos))
        with self.assertRaises(FileNotFoundError):
            image("QRCode", "x", logo="missing.png")
        for channels in (2, 3):  # No such pixels, and too few bytes.
            wrong = PixelImage(b"1234", width=2, height=1, channels=channels)
            with self.assertRaisesRegex(WriteError, "`logo`"):
                image("QRCode", "x", logo=wrong)
        with self.assertRaisesRegex(WriteError, "needs 'image'"):
            scene(6, 4, [], background=cast("Any", {"type": "image"}))

    def test_invalid_options(self) -> None:
        """Bad values and styles on other formats are invalid_option."""
        good = blue_logo()
        cases: list[dict[str, Any]] = [
            {"module_shape": "hexagon"},
            {"module_shape": 3},
            {"eye_shape": "star"},
            {"eye_color": "red"},
            {"eye_color": "#aaaaaa"},
            {"module_shape": "dots", "foreground": "777777", "background": "808080"},
            {"logo": {"image": good.image}},
            {"logo": b"no picture"},
            {"logo": blue_logo(round=1)},
            {"logo": Logo(good.image, size=2.0)},
            {"logo": good, "version": 1},  # too big for this code
        ]
        for case in cases:
            with self.subTest(case=case), self.assertRaises(WriteError) as caught:
                svg("QRCode", "x", **case)
            self.assertEqual(caught.exception.code, "invalid_option")
        for style in (
            {"module_shape": "dots"},
            {"eye_shape": "circle"},
            {"eye_color": "cc0000"},
            {"logo": good},
        ):
            for fmt, data in (("EAN13", "400638133393"), ("DataMatrix", "1")):
                with self.subTest(style=style, fmt=fmt):
                    with self.assertRaises(WriteError) as caught:
                        svg(fmt, data, **style)  # type: ignore[arg-type]
                    self.assertEqual(caught.exception.code, "invalid_option")
        with self.assertRaisesRegex(WriteError, "unknown option"):
            encode("QRCode", "x", module_shape="dots")  # type: ignore[call-arg]

    def test_transparent_background(self) -> None:
        """An alpha background stays transparent in pixels and SVG."""
        for background, alpha in (("ffffff00", 0), ("#ffffff80", 0x80)):
            img = image("QRCode", "alpha", background=background, channels=4)
            self.assertEqual(img.data[3], alpha)
            self.assertRegex(
                svg("QRCode", "alpha", background=background), "fill-opacity"
            )
        styled = image(
            "QRCode", "alpha", module_shape="dots", background="ffffff00", channels=4
        )
        self.assertEqual(styled.data[3], 0)
        self.assertIn(255, styled.data[3::4])
        with self.assertRaisesRegex(WriteError, "contrast"):
            image("QRCode", "alpha", module_shape="dots", background="000000")
        # A transparent background is checked over white, whatever its color.
        image("QRCode", "alpha", module_shape="dots", background="00000000")
        if HAS_READER:
            self.assertEqual(read(styled, ["QRCode"]), ["alpha"])

    @unittest.skipUnless(HAS_READER, "scanner library not built")
    def test_verify(self) -> None:
        """Verify reads a styled code back, and fails on an unreadable one."""
        result = verify(
            "QRCode",
            LONG_URL,
            module_shape="rounded",
            eye_shape="circle",
            eye_color="#aa0000",
            version=20,
            logo=blue_logo(),
        )
        self.assertTrue(result.ok, result.failures)
        self.assertEqual((result.passed, result.tried, result.failures), (12, 12, []))
        self.assertEqual(result.contrast.foreground, 21)
        self.assertAlmostEqual(result.contrast.eye, 6.5, delta=1.5)
        self.assertEqual(len(result.warnings), 1)
        self.assertIn("OpenCV", result.warnings[0])
        self.assertTrue(verify("DataMatrix", "(01)09501101530003", gs1=True).ok)
        plain = verify("QRCode", "plain", scanner_mode="high")
        self.assertTrue(plain.ok)
        self.assertEqual(plain.warnings, [])
        # Ink with alpha is composited over the background, which is over white.
        half = verify("QRCode", "a", foreground="#00000080")
        self.assertEqual(half.contrast.foreground, 4.0)
        self.assertEqual(
            verify("QRCode", "a", foreground="#767676").contrast.foreground, 4.54
        )
        self.assertTrue(verify("QRCode", "t", background="#ffffff00").ok)
        blank = verify("QRCode", "x", foreground="808080", background="808080")
        self.assertFalse(blank.ok)
        self.assertEqual((blank.passed, blank.contrast.foreground), (0, 1))
        self.assertEqual(blank.failures[0]["reason"], "not decoded")
        self.assertEqual({f["module_size"] for f in blank.failures}, {2.5, 3, 4})
        for style in (
            {"module_shape": "dots", "foreground": "777777", "background": "808080"},
            {"module_size": 3},
            {"rotate": 15},
            {"width": 200},
        ):
            with self.subTest(style=style), self.assertRaises(WriteError) as caught:
                verify("QRCode", "x", **style)  # type: ignore[arg-type]
            self.assertEqual(caught.exception.code, "invalid_option")
        self.assertTrue(verify("qrcode", "any case"))
        self.assertTrue(verify("QRCode", bytes(range(128, 200))))  # Not text.
        self.assertFalse(blank)
        with self.assertRaisesRegex(WriteError, "doesn't read DXFilmEdge"):
            verify("DXFilmEdge", "115-10/11A")
        with self.assertRaisesRegex(WriteError, "`module_size` is set by verify"):
            verify("QRCode", "x", module_size=3)
        with self.assertRaisesRegex(WriteError, "unknown option"):
            verify("QRCode", "x", eye_shpae="circle")  # type: ignore[call-arg]
        with self.assertRaises(WriteError):
            verify("EAN13", "400638133393", module_shape="dots")  # type: ignore[call-arg]

    def test_payload_builders(self) -> None:
        """Builders write the formats; payment variants and the cross read back."""
        self.assertEqual(
            payload.wifi(ssid="Cafe;1", password="correct horse", hidden=True),  # noqa: S106
            "WIFI:T:WPA;S:Cafe\\;1;P:correct horse;H:true;;",
        )
        self.assertEqual(payload.wifi(ssid="Open"), "WIFI:T:nopass;S:Open;;")
        self.assertEqual(
            payload.url("https://example.com/a?b=1"), "https://example.com/a?b=1"
        )
        self.assertEqual(payload.tel("+41446681800"), "tel:+41446681800")
        self.assertTrue(
            payload.geo(latitude=47.37, longitude=8.54).startswith("geo:47.37,8.54")
        )
        card = payload.vcard(
            first_name="Ada",
            last_name="Lovelace",
            phones=[{"value": "+441234", "type": ["WORK", "CELL"]}, "+4455"],
            emails=["ada@example.com"],
            address={"city": "London", "country": "UK", "type": "HOME"},
        )
        self.assertTrue(card.startswith("BEGIN:VCARD\r\nVERSION:3.0\r\n"))
        self.assertIn("TEL;TYPE=WORK,CELL:+441234", card)
        self.assertIn("ADR;TYPE=HOME:", card)
        self.assertIn("MECARD:", payload.mecard(last_name="Ada", phones=["+4455"]))
        self.assertTrue(
            payload.mailto(
                to=["a@example.com", "b@example.com"], body="x\ny"
            ).startswith("mailto:")
        )
        self.assertTrue(payload.matmsg(to="a@example.com").startswith("MATMSG:"))
        self.assertTrue(
            payload.sms(number="+4455", message="hi").upper().startswith("SMSTO:")
        )
        ev = payload.event(
            summary="Party", start="2026-12-24T18:00:00Z", duration="PT2H"
        )
        self.assertIn("BEGIN:VEVENT", ev)
        berlin = timezone(timedelta(hours=1))
        start = datetime(2026, 12, 24, 19, 0, 0, 999, tzinfo=berlin)
        for length, text in (
            (timedelta(hours=2), "PT2H0M0S"),
            (timedelta(days=1, minutes=5), "P1DT0H5M0S"),
            (timedelta(days=2), "P2D"),
        ):
            same = {"summary": "Party", "timestamp": start}
            self.assertEqual(
                payload.event(start=start, duration=length, **same),
                payload.event(
                    start="2026-12-24T18:00:00Z",
                    duration=text,
                    summary="Party",
                    timestamp="2026-12-24T18:00:00Z",
                ),
            )
        day = date(2026, 12, 24)
        whole = payload.event(summary="x", start=day, end=date(2026, 12, 25))
        self.assertIn("DTSTART;VALUE=DATE:20261224", whole)
        local = payload.event(summary="x", start=start.replace(tzinfo=None))
        self.assertIn("DTSTART:20261224T190000\r\n", local)
        for build in (payload.vcard, payload.mecard):
            self.assertEqual(
                build(last_name="Ada", birthday=day),
                build(last_name="Ada", birthday="2026-12-24"),
            )
        for wrong, reason in ((start, "without a time"), (timedelta(1), "wrong type")):
            with self.assertRaisesRegex(WriteError, reason):
                payload.mecard(last_name="Ada", birthday=cast("Any", wrong))
        epc = payload.epc(
            name="Red Cross of Belgium",
            iban="BE68 5390 0754 7034",
            bic="BPOTBEB1",
            amount="123.45",
            purpose="CHAR",
            text="Urgency fund",
        )
        self.assertEqual(
            epc,
            "BCD\n002\n1\nSCT\nBPOTBEB1\nRed Cross of Belgium\n"
            "BE68539007547034\nEUR123.45\nCHAR\n\nUrgency fund",
        )
        bill = payload.swiss_qr(
            iban="CH4431999123000889012",
            currency="CHF",
            amount=2500.25,
            reference="21 00000 00003 13947 14300 09017",
            message="Instruction of 03.04.2019",
            creditor={
                "name": "Robert Schneider AG",
                "street": "Rue du Lac",
                "building_number": "1268",
                "postal_code": "2501",
                "town": "Biel",
                "country": "CH",
            },
            debtor={
                "name": "Pia-Maria Rutschmann-Schnyder",
                "line1": "Grosse Marktgasse 28",
                "line2": "9400 Rorschach",
                "country": "CH",
            },
        )
        self.assertTrue(bill.startswith("SPC\n0200\n1\nCH4431999123000889012\nS\n"))
        self.assertIn("\nQRR\n210000000003139471430009017\n", bill)
        upn = payload.upn_qr(
            payer_name="Janez Novak",
            amount="123.45",
            iban="SI56 1910 0000 0123 438",
            reference="SI121234-5-67890",
            creditor_name="Podjetje d.o.o.",
            creditor_town="2000 Maribor",
            due_date=day,
        )
        self.assertEqual(upn.split("\n")[0], "UPNQR")
        self.assertIn("\n24.12.2026\n", upn)
        self.assertNotEqual(
            svg("QRCode", bill, variant="SwissQR", swiss_cross=True),
            svg("QRCode", bill, variant="SwissQR"),
        )
        if HAS_READER:
            for data, options in (
                (card, {}),
                (epc, {"variant": "EPCQR"}),
                (bill, {"variant": "SwissQR", "swiss_cross": True}),
                (upn, {"variant": "UPNQR"}),
            ):
                img = image("QRCode", data, module_size=5, **options)  # type: ignore[arg-type]
                self.assertEqual(read(img, ["QRCode"]), [data], options)

    def test_payload_rejects_what_formats_cannot_carry(self) -> None:
        """Invalid input raises the shared error codes instead of being repaired."""

        def code(call: Callable[[], object]) -> str:
            with self.assertRaises(WriteError) as caught:
                call()
            return caught.exception.code

        self.assertEqual(
            code(lambda: payload.wifi(ssid="x", password="short")),  # noqa: S106
            "invalid_data",
        )
        self.assertEqual(
            code(lambda: payload.wifi(ssid="x", security="WPA3")), "invalid_option"
        )  # type: ignore[arg-type]
        self.assertEqual(code(lambda: payload.wifi(ssid=5)), "invalid_option")  # type: ignore[arg-type]
        with self.assertRaises(TypeError):  # unknown keywords are Python's own error
            payload.wifi(ssid="x", colour="red")  # type: ignore[call-arg]
        self.assertEqual(
            code(lambda: payload.geo(latitude=95, longitude=1)), "invalid_data"
        )
        self.assertEqual(code(lambda: payload.tel("call me")), "invalid_data")
        self.assertEqual(code(lambda: payload.url("example.com")), "invalid_data")
        self.assertEqual(
            code(lambda: payload.epc(name="A", iban="BE68539007547035", amount=1)),
            "invalid_data",
        )
        self.assertEqual(
            code(lambda: payload.vcard(address={"street": "x", "colour": "y"})),  # type: ignore[typeddict-unknown-key]
            "invalid_option",
        )
        self.assertEqual(
            code(
                lambda: payload.swiss_qr(
                    iban="CH4431999123000889012", currency="CHF", creditor={}
                )
            ),
            "invalid_data",
        )
        self.assertEqual(
            code(lambda: svg("QRCode", "hello", variant="SwissQR")), "invalid_data"
        )
        self.assertEqual(
            code(lambda: svg("QRCode", "hello", swiss_cross=True)), "invalid_option"
        )
        self.assertEqual(
            code(lambda: svg("QRCode", "hello", swiss_cross="yes")),  # type: ignore[arg-type]
            "invalid_option",
        )

    def test_payload_rejects_shapes_and_text_it_would_alter(self) -> None:
        """A bare string is no list, a lone surrogate is no text, odd numbers fail."""

        def code(call: Callable[[], object]) -> str:
            with self.assertRaises(WriteError) as caught:
                call()
            return caught.exception.code

        # A bare string where a list is expected would be read letter by letter.
        for call in (
            lambda: payload.mecard(first_name="A", phones="+441234567"),  # type: ignore[arg-type]
            lambda: payload.mecard(first_name="A", emails="a@example.org"),  # type: ignore[arg-type]
            lambda: payload.mecard(first_name="A", urls="https://example.org"),  # type: ignore[arg-type]
            lambda: payload.vcard(first_name="A", phones="+441234567"),  # type: ignore[arg-type]
            lambda: payload.vcard(first_name="A", emails="a@example.org"),  # type: ignore[arg-type]
            lambda: payload.vcard(first_name="A", urls="https://example.org"),  # type: ignore[arg-type]
            lambda: payload.mailto(to={"a@example.org"}),  # type: ignore[arg-type]
            lambda: payload.wifi(ssid=["a", "b"]),  # type: ignore[arg-type]
            lambda: payload.vcard(first_name="A", address="1 Mill Lane"),  # type: ignore[arg-type]
        ):
            self.assertEqual(code(call), "invalid_option")
        # A lone surrogate raises the shared error, not UnicodeEncodeError.
        self.assertEqual(code(lambda: payload.wifi(ssid="a\ud800b")), "invalid_data")
        self.assertEqual(
            payload.wifi(ssid="a\U0001f600b"), "WIFI:T:nopass;S:a\U0001f600b;;"
        )
        # Numbers: Fraction and odd Decimals are errors of the shared kind, never
        # decimal.InvalidOperation; exponents are written out.
        self.assertEqual(
            code(lambda: payload.geo(latitude=Fraction(1, 3), longitude=1)),  # type: ignore[arg-type]
            "invalid_option",
        )
        self.assertEqual(
            code(lambda: payload.geo(latitude=Decimal("sNaN"), longitude=1)),
            "invalid_option",
        )
        self.assertEqual(
            code(lambda: payload.geo(latitude=float("nan"), longitude=1)),
            "invalid_option",
        )
        self.assertEqual(
            payload.geo(latitude=Decimal("1E+1"), longitude=Fraction(2, 1)),
            "geo:10,2",
        )
        # The builder checks the character set and times itself.
        self.assertEqual(
            code(
                lambda: payload.upn_qr(
                    iban="SI56191000000123438",
                    creditor_name="Janez \u4e2d",
                    creditor_town="Maribor",
                )
            ),
            "invalid_data",
        )
        self.assertEqual(
            code(lambda: payload.event(summary="x", start="2026-12-24T12:345Z")),
            "invalid_data",
        )
        self.assertEqual(
            payload.matmsg(to="a@example.org", subject="S", body="x\ry"),
            "MATMSG:TO:a@example.org;SUB:S;BODY:x\ny;;",
        )
        self.assertEqual(payload.wifi(ssid="CAFE"), 'WIFI:T:nopass;S:"CAFE";;')

    def test_numbers_are_plain_decimal_like_javascript(self) -> None:
        """Same inputs and text as NUMBER_TEXT in the JavaScript write test."""
        small = [
            (0, "0"),
            (-0.0, "0"),
            (1, "1"),
            (1.0, "1"),
            (-1.5, "-1.5"),
            (47.37, "47.37"),
            (1e-7, "0.0000001"),
            (-1e-7, "-0.0000001"),
            (1.5e-10, "0.00000000015"),
            (123456.789e-12, "0.000000123456789"),
        ]
        large = [
            (1e21, "1000000000000000000000"),
            (1.5e22, "15000000000000000000000"),
            (1.2345e25, "12345000000000000000000000"),
        ]
        for n, text in small:
            self.assertEqual(payload.geo(latitude=n, longitude=0), f"geo:{text},0", n)
        for n, text in large:
            self.assertEqual(
                payload.geo(latitude=0, longitude=0, altitude=n), f"geo:0,0,{text}", n
            )
        # A Decimal keeps its digits (amounts keep trailing zeros); -0 loses its sign.
        self.assertEqual(
            payload.geo(latitude=Decimal("1.50"), longitude=Decimal("-0.0")),
            "geo:1.50,0.0",
        )

        def code(call: Callable[[], object]) -> str:
            with self.assertRaises(WriteError) as caught:
                call()
            return caught.exception.code

        for n in (float("inf"), float("-inf"), float("nan")):
            self.assertEqual(
                code(lambda n=n: payload.geo(latitude=n, longitude=0)), "invalid_option"
            )

    def test_typed_entries_types_and_k_addresses_like_javascript(self) -> None:
        """Mirror of the JavaScript test of the same shape rules."""

        def code(call: Callable[[], object]) -> str:
            with self.assertRaises(WriteError) as caught:
                call()
            return caught.exception.code

        for call in (
            lambda: payload.vcard(phones=[{"type": "WORK"}]),  # type: ignore[list-item]
            lambda: payload.vcard(phones=[{"value": None}]),  # type: ignore[typeddict-item]
            lambda: payload.vcard(phones=[{"value": "1", "extra": "x"}]),  # type: ignore[typeddict-unknown-key]
            lambda: payload.vcard(phones=[{"value": "1", "type": [1]}]),  # type: ignore[list-item]
            lambda: payload.vcard(phones=[{"value": "1", "type": 5}]),  # type: ignore[typeddict-item]
            lambda: payload.vcard(address={"street": "x", "type": [1]}),  # type: ignore[list-item]
        ):
            self.assertEqual(code(call), "invalid_option")
        party: payload.SwissParty = {
            "name": "N",
            "street": "S",
            "building_number": "1",
            "postal_code": "2501",
            "town": "Biel",
            "country": "CH",
        }
        # None means absent: line1=None leaves an S address.
        bill = payload.swiss_qr(
            iban="CH9300762011623852957",
            currency="CHF",
            creditor={**party, "line1": None, "line2": None},  # type: ignore[typeddict-item]
        )
        self.assertIn("\nS\nN\nS\n1\n2501\nBiel\nCH\n", bill)

    def test_payload_builders_follow_the_specifications(self) -> None:
        """Findings of the specification review: each rule rejects and accepts."""

        def code(call: Callable[[], object]) -> str:
            with self.assertRaises(WriteError) as caught:
                call()
            return caught.exception.code

        upn = {
            "iban": "SI56191000000123438",
            "creditor_name": "X",
            "creditor_town": "Y",
        }
        self.assertEqual(
            code(lambda: payload.upn_qr(**upn, reference="SI12 1234-5-67890")),
            "invalid_data",
        )
        self.assertEqual(
            code(lambda: payload.upn_qr(**{**upn, "creditor_name": " X"})),
            "invalid_data",
        )
        party: payload.SwissParty = {
            "name": "N",
            "street": "S",
            "building_number": "1",
            "postal_code": "2501",
            "town": "Biel",
            "country": "CH",
        }
        self.assertEqual(
            code(
                lambda: payload.swiss_qr(
                    iban="CH4431999123000889012",
                    currency="EUR",
                    creditor=party,
                    reference="210000000003139471430009017",
                )
            ),
            "invalid_data",
        )
        self.assertEqual(
            code(
                lambda: payload.swiss_qr(
                    iban="CH9300762011623852957",
                    currency="CHF",
                    creditor=party,
                    amount="007.5",
                )
            ),
            "invalid_data",
        )
        self.assertEqual(code(lambda: payload.url("localhost:3000/x")), "invalid_data")
        self.assertEqual(code(lambda: payload.url("example.com:8080")), "invalid_data")
        self.assertEqual(payload.tel("*31#123"), "tel:*31%23123")
        self.assertEqual(
            payload.wifi(ssid="x", password="p\u00e4ssw\u00f6rd"),  # noqa: S106
            "WIFI:T:WPA;S:x;P:p\u00e4ssw\u00f6rd;;",
        )
        self.assertEqual(
            payload.wifi(ssid="x", password="z", security="SAE"),  # noqa: S106
            "WIFI:T:SAE;S:x;P:z;;",
        )
        self.assertEqual(
            code(lambda: payload.wifi(ssid="x", password="z", security="WPA")),  # noqa: S106
            "invalid_data",
        )

    def test_writer_works_without_scanner_library(self) -> None:
        """Writing never loads the scanner."""
        code = (
            "import tapirscan, tapirscan._library\n"
            "tapirscan._library.scanner_library = None\n"
            "tapirscan.write.svg('QRCode', 'x', module_shape='dots')\n"
            "tapirscan.write.image('QRCode', 'x')"
        )
        subprocess.run(
            [sys.executable, "-c", code],
            check=True,
            env={**os.environ, "PYTHONPATH": str(Path(tapirscan.__path__[0]).parent)},
        )

    def test_save(self) -> None:
        """`save` writes PNG files only, so that a name never lies about the type."""
        code = image("QRCode", "x")
        with tempfile.TemporaryDirectory() as folder:
            for name in ("x.png", "x.PNG"):
                code.save(Path(folder) / name)
                self.assertEqual((Path(folder) / name).read_bytes(), code.png())
            for name in ("x.jpg", "x"):
                with self.assertRaisesRegex(ValueError, r"svg\(\).*flatten\(\)"):
                    code.save(Path(folder) / name)
                self.assertFalse((Path(folder) / name).exists())

    @unittest.skipUnless(HAS_READER, "build the scanner to check round trips")
    def test_rows_of_modules_are_no_itf(self) -> None:
        """Two rows of this QR Code look like an ITF code of two digits."""
        link = "https://fastforks.dev/a?id=100000"
        code = image("QRCode", link, ecc="L", module_size=4, quiet_zone=9)
        for mode in ("low", "medium", "high"):
            for formats, values in (("ITF", []), ("1D", []), ("common", [link])):
                with self.subTest(mode=mode, formats=formats):
                    result = tapirscan.scan(code, mode=mode, formats=formats)
                    self.assertEqual(result.values, values)

    @unittest.skipUnless(HAS_READER, "build the scanner to check round trips")
    def test_scan_without_conversion(self) -> None:
        """A written image is something that `scan` takes, in gray and in color."""
        for channels in (1, 4):
            code = image("QRCode", "direct", channels=channels)
            self.assertEqual(tapirscan.scan(code).values, ["direct"])


if __name__ == "__main__":
    unittest.main()
