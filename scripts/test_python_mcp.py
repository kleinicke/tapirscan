#!/usr/bin/env python3
"""The Tapirscan barcode MCP server: tools, file roots and a stdio round trip.

Needs ``pip install "mcp>=1.2,<2" pillow`` and the native libraries, which
``scripts/build_native.py`` and ``scripts/build_writer.py --native`` build.
"""

import asyncio
import json
import os
import re
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any

from PIL import Image, ImageOps
from typing_extensions import override

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(
    0, os.environ.get("BARCODE_PYTHON_PACKAGE", str(ROOT / "bindings/python/src"))
)
from tapirscan import FORMAT_GROUPS, write
from tapirscan.mcp_server import build_server


def call(server: Any, name: str, args: dict[str, Any]) -> Any:  # noqa: ANN401
    """Call a tool and return its content blocks."""
    return asyncio.run(server.call_tool(name, args))


def meta(blocks: list[Any]) -> dict[str, Any]:
    """Parse the JSON metadata block of a tool result."""
    return json.loads(blocks[0].text)


def scan(server: Any, **args: Any) -> list[dict[str, Any]]:  # noqa: ANN401
    """Scan with the server and return the decoded barcodes."""
    return call(server, "scan_barcode_image", args)[1]["barcodes"]


class McpServerTest(unittest.TestCase):
    """The tools called in process, with a temporary file root."""

    @override
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.server = build_server([self.root])

    def test_tools_listed(self) -> None:
        """The server lists its four tools."""
        names = {t.name for t in asyncio.run(self.server.list_tools())}
        self.assertEqual(
            names,
            {
                "scan_barcode_image",
                "generate_barcode",
                "render_barcode_scene",
                "list_barcode_formats",
            },
        )

    def test_generate_then_scan(self) -> None:
        """A generated barcode saved under the root scans back."""
        blocks = call(
            self.server,
            "generate_barcode",
            {
                "format": "QRCode",
                "data": "hello",
                "save_to": "q.png",
                "check_readable": True,
            },
        )
        self.assertTrue(meta(blocks)["verification"]["ok"])
        self.assertTrue((self.root / "q.png").exists())
        found = scan(self.server, path="q.png")
        self.assertEqual([b["text"] for b in found], ["hello"])

    def test_documented_options(self) -> None:
        """The options in the description of the tool work, also with a check."""
        tools = asyncio.run(self.server.list_tools())
        text = next(
            tool.description for tool in tools if tool.name == "generate_barcode"
        )
        options = json.loads(re.findall(r"\{.*?\}", text, re.DOTALL)[0])
        self.assertIn("module_size", options)
        width = {key: options[key] for key in options if key != "module_size"}
        for chosen in (options, {**width, "width": 400}):
            for check in (False, True):
                arguments = {"format": "QRCode", "data": "x", "check_readable": check}
                blocks = call(
                    self.server, "generate_barcode", {**arguments, "options": chosen}
                )
                self.assertEqual(meta(blocks)["text"], "x")

    def test_unreadable_image(self) -> None:
        """What is no image is explained without the names of Python objects."""
        with self.assertRaisesRegex(Exception, "the data as an image: unknown file"):
            scan(self.server, image_base64="bm8gaW1hZ2U=")

    def test_incomplete_code(self) -> None:
        """A code of a scene without data gets an error that names what is missing."""
        with self.assertRaisesRegex(Exception, "needs format and data"):
            call(self.server, "render_barcode_scene", {"codes": [{"format": "EAN8"}]})

    def test_base64_without_roots(self) -> None:
        """Images pass as base64 when no file root is set."""
        bare = build_server()
        blocks = call(
            bare, "generate_barcode", {"format": "EAN13", "data": "400638133393"}
        )
        found = scan(bare, image_base64=blocks[1].data, formats="retail")
        self.assertEqual(found[0]["text"], "4006381333931")
        self.assertEqual(found[0]["symbology_identifier"], "]E0")

    def test_clear_pixels_are_white(self) -> None:
        """A black code on a transparent ground reads, though its pixels are black."""
        code = write.image("QRCode", "clear", module_size=4)
        ink = Image.new("RGBA", (code.width, code.height))
        size = (code.width, code.height)
        ink.putalpha(ImageOps.invert(Image.frombytes("L", size, code.data)))
        ink.save(self.root / "clear.png")
        found = scan(self.server, path="clear.png")
        self.assertEqual([b["text"] for b in found], ["clear"])

    def test_photo_is_turned_upright(self) -> None:
        """The size and the places are those of the upright image."""
        code = write.image("EAN13", "400638133393").to_pil()
        exif = Image.Exif()
        exif[0x0112] = 6
        code.save(self.root / "phone.jpg", exif=exif, quality=95)
        result = call(self.server, "scan_barcode_image", {"path": "phone.jpg"})[1]
        size = {"width": code.height, "height": code.width}
        self.assertEqual(result["image"], size)
        self.assertEqual([b["text"] for b in result["barcodes"]], ["4006381333931"])
        rect = result["barcodes"][0]["rect"]
        self.assertGreater(rect["height"], rect["width"])

    def test_formats(self) -> None:
        """Every group is a keyword, and keywords mix with names."""
        listed = call(self.server, "list_barcode_formats", {})[1]
        self.assertEqual(set(listed["scan_keywords"]), set(FORMAT_GROUPS))
        write.image("QRCode", "mix").save(self.root / "mix.png")
        for formats in ("retail, QRCode", ["retail", "QRCode"]):
            found = scan(self.server, path="mix.png", formats=formats)
            self.assertEqual([b["text"] for b in found], ["mix"])
        self.assertEqual(scan(self.server, path="mix.png", formats="retail,1D"), [])
        with self.assertRaisesRegex(Exception, "Did you mean 'QRCode'"):
            scan(self.server, path="mix.png", formats="qrcode")

    def test_svg_output(self) -> None:
        """SVG output is returned as text."""
        blocks = call(
            self.server,
            "generate_barcode",
            {"format": "Code128", "data": "ABC-123", "output": "svg"},
        )
        self.assertTrue(blocks[1].text.startswith("<svg"))

    def test_file_type(self) -> None:
        """The ending of `save_to` decides, and nothing contradicts it."""
        code = {"format": "QRCode", "data": "x"}
        for name, start in (("a.svg", b"<svg"), ("a.PNG", b"\x89PNG")):
            call(self.server, "generate_barcode", {**code, "save_to": name})
            self.assertTrue((self.root / name).read_bytes().startswith(start))
        for wrong in (
            {"save_to": "b.jpg"},
            {"save_to": "b"},
            {"save_to": "b.svg", "output": "png"},
        ):
            with self.assertRaisesRegex(Exception, "save_to must end in"):
                call(self.server, "generate_barcode", {**code, **wrong})
        with self.assertRaisesRegex(Exception, r"must end in \.png"):
            wrong = {"codes": [code], "save_to": "b.svg"}
            call(self.server, "render_barcode_scene", wrong)
        self.assertEqual(len(list(self.root.glob("b*"))), 0)

    def test_check_with_channels(self) -> None:
        """`channels` is an option of the image, not of the check."""
        code = {"format": "QRCode", "data": "x", "check_readable": True}
        blocks = call(
            self.server, "generate_barcode", {**code, "options": {"channels": 4}}
        )
        self.assertTrue(meta(blocks)["verification"]["ok"])

    def test_scene_options(self) -> None:
        """Encoder options and a glare work as described, and typos are explained."""
        code = {"format": "QRCode", "data": "x"}
        glare = {"strength": 0.8, "x": 0.3, "y": 0.4, "radius": 0.2}
        good = {
            "codes": [{**code, "options": {"ecc": "H"}}],
            "effects": {"glare": glare},
        }
        blocks = call(self.server, "render_barcode_scene", good)
        self.assertEqual(meta(blocks)["codes"][0]["text"], "x")
        with self.assertRaisesRegex(Exception, "unknown code option 'angle'.*rotate"):
            wrong = {"codes": [{**code, "angle": 20}]}
            call(self.server, "render_barcode_scene", wrong)

    def test_scene_ground_truth_is_readable(self) -> None:
        """A rendered scene's ground-truth codes scan back."""
        codes = [
            {"format": "QRCode", "data": "one", "rotate": 10},
            {"format": "Code128", "data": "TWO"},
        ]
        blocks = call(
            self.server,
            "render_barcode_scene",
            {"codes": codes, "preset": "mild", "save_to": "s.png"},
        )
        self.assertEqual({c["text"] for c in meta(blocks)["codes"]}, {"one", "TWO"})
        found = scan(self.server, path="s.png", mode="high")
        self.assertEqual({b["text"] for b in found}, {"one", "TWO"})

    def test_logo(self) -> None:
        """A logo is a file inside the allowed root."""
        write.image("QRCode", "logo").save(self.root / "logo.png")
        arguments = {"format": "QRCode", "data": "https://example.com"}
        for name in ("logo.png", str(self.root / "logo.png")):
            options = {"options": {"logo": name}, "check_readable": True}
            blocks = call(self.server, "generate_barcode", {**arguments, **options})
            self.assertTrue(meta(blocks)["verification"]["ok"])
        for wrong in ({"image": "logo.png", "size": 0.3}, ""):
            options = {"options": {"logo": wrong}}
            with self.assertRaisesRegex(Exception, "path of a file"):
                call(self.server, "generate_barcode", {**arguments, **options})
        with tempfile.TemporaryDirectory() as elsewhere:
            outside = str(Path(elsewhere) / "secret.png")
            write.image("QRCode", "secret").save(outside)
            for path in (outside, "../logo.png"):
                options = {"options": {"logo": path}}
                with self.assertRaisesRegex(Exception, "outside the allowed"):
                    call(self.server, "generate_barcode", {**arguments, **options})
            with self.assertRaisesRegex(Exception, "--root"):
                options = {"options": {"logo": outside}}
                call(build_server(), "generate_barcode", {**arguments, **options})

    def test_paths_outside_root_rejected(self) -> None:
        """Paths outside the allowed root are refused."""
        for path in ("../escape.png", "/etc/passwd"):
            with (
                self.subTest(path=path),
                self.assertRaisesRegex(Exception, "outside the allowed"),
            ):
                call(self.server, "scan_barcode_image", {"path": path})

    def test_file_access_off_without_root(self) -> None:
        """File access is off unless a root is given."""
        bare = build_server()
        with self.assertRaisesRegex(Exception, "--root"):
            call(bare, "scan_barcode_image", {"path": "x.png"})
        with self.assertRaisesRegex(Exception, "--root"):
            call(
                bare,
                "generate_barcode",
                {"format": "QRCode", "data": "x", "save_to": "x.png"},
            )

    def test_needs_exactly_one_input(self) -> None:
        """A scan needs exactly one image input."""
        with self.assertRaisesRegex(Exception, "exactly one"):
            call(self.server, "scan_barcode_image", {})


class StdioTest(unittest.TestCase):
    """The server started as a subprocess and called over stdio."""

    def test_round_trip_over_stdio(self) -> None:
        """A barcode generated over stdio scans back."""
        # Imported here so the in-process tests run without the MCP client.
        from mcp import ClientSession, StdioServerParameters  # noqa: PLC0415
        from mcp.client.stdio import stdio_client  # noqa: PLC0415

        async def run(root: str) -> str:
            params = StdioServerParameters(
                command=sys.executable,
                args=["-m", "tapirscan.mcp_server", "--root", root],
                env=dict(os.environ, PYTHONPATH=str(ROOT / "bindings/python/src")),
            )
            async with (
                stdio_client(params) as (read, write),
                ClientSession(read, write) as session,
            ):
                await session.initialize()
                await session.call_tool(
                    "generate_barcode",
                    {"format": "DataMatrix", "data": "stdio ok", "save_to": "dm.png"},
                )
                result = await session.call_tool(
                    "scan_barcode_image", {"path": "dm.png"}
                )
                content = result.structuredContent or {}
                return str(content["barcodes"][0]["text"])

        with tempfile.TemporaryDirectory() as root:
            self.assertEqual(asyncio.run(run(root)), "stdio ok")


if __name__ == "__main__":
    unittest.main()
