#!/usr/bin/env python3
"""tapirscan.write against the native writer, read back by the scanner when present.

Build the writer first: ``python3 scripts/build_writer.py --native``.
"""

import hashlib
import os
import sys
import threading
import unittest
from collections.abc import Callable
from fractions import Fraction
from pathlib import Path
from typing import Any, Literal, cast

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(
    0, os.environ.get("BARCODE_PYTHON_PACKAGE", str(ROOT / "bindings/python/src"))
)
os.environ.setdefault("TAPIRSCAN_LIBRARY_DIR", str(ROOT / "build/native"))

import tapirscan
from tapirscan import Format
from tapirscan.write import (
    Code,
    CodeTruth,
    ImageBackground,
    RandomCode,
    Scene,
    SceneEffects,
    SymbolOptions,
    WriteError,
    WrittenImage,
    encode,
    image,
    random_scene,
    scene,
    svg,
)

HAS_READER = (
    Path(os.environ["TAPIRSCAN_LIBRARY_DIR"])
    / Path(
        tapirscan._library.library_path(None)  # noqa: SLF001
    ).name
).is_file()

# Written formats the reader names the same way.
ReadBack = Literal["QRCode", "DataMatrix", "Code128", "PDF417"]


def read(img: WrittenImage, formats: list[Format]) -> list[str]:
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
        fails(invalid, "unknown format", lambda: enc("Nope", "x"))
        fails("invalid_data", "", lambda: encode("EAN13", "12ab"))
        fails("data_too_long", "", lambda: encode("QRCode", "x" * 8000))
        fails(invalid, "color", lambda: image("QRCode", "x", foreground="red"))
        fails(invalid, "line breaks", lambda: encode("EAN13", "1", add_on="1\nx=2"))
        fails(invalid, "data must be str or bytes", lambda: enc("QRCode", 5))
        fails(invalid, "must be True or False", lambda: enc("QRCode", "x", gs1=1))
        fails(invalid, "finite number", lambda: enc("QRCode", "x", version="3"))
        fails(invalid, "decoys", lambda: scn(100, 100, [], decoys=1.9))
        fails(invalid, "seed", lambda: scn(100, 100, [], seed=1.5))
        fails(invalid, "effect 'blurr'", lambda: scn(1, 1, [], effects={"blurr": 1}))
        fails(invalid, "option 'verison'", lambda: enc("QRCode", "x", verison=3))
        fails(
            invalid, "option 'module_size'", lambda: enc("QRCode", "x", module_size=3)
        )
        fails(
            invalid, "channels must be 1 or 4", lambda: img("QRCode", "x", channels=3)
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
            ({"damage": float("nan")}, "finite number"),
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
            ({"noise": float("nan")}, "finite number"),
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
        # Seeds reach 2**64 - 1 as ints or decimal digits.
        big = 2**64 - 1
        self.assertEqual(
            random_scene(100, 100, [], seed=big).seed,
            random_scene(100, 100, [], seed=str(big)).seed,
        )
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
                    [RandomCode("QRCode", "x", curve="maybe")],  # type: ignore[arg-type]  # ty: ignore[invalid-argument-type]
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
        self.assertEqual(barcode.composite, tapirscan.Composite("EAN13", 16))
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
        mm = image("QRCode", "PARITY", module_mm=0.5, dpi=254)
        self.assertEqual(mm, px)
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


if __name__ == "__main__":
    unittest.main()
