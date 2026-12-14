#!/usr/bin/env python3
"""The Tapirscan barcode MCP server: tools, file roots and a stdio round trip.

Needs ``pip install "mcp>=1.2,<2" pillow`` and the native libraries (``build/native``).
"""

import asyncio
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(
    0, os.environ.get("BARCODE_PYTHON_PACKAGE", str(ROOT / "bindings/python/src"))
)
os.environ.setdefault("TAPIRSCAN_LIBRARY_DIR", str(ROOT / "build/native"))

from tapirscan.mcp_server import build_server


def call(server: Any, name: str, args: dict[str, Any]) -> Any:
    return asyncio.run(server.call_tool(name, args))


def meta(blocks: list[Any]) -> dict[str, Any]:
    return json.loads(blocks[0].text)


def scan(server: Any, **args: Any) -> list[dict[str, Any]]:
    return call(server, "scan_barcode_image", args)[1]["barcodes"]


class McpServerTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.server = build_server([self.root])

    def test_tools_listed(self) -> None:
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

    def test_base64_without_roots(self) -> None:
        bare = build_server()
        blocks = call(
            bare, "generate_barcode", {"format": "EAN13", "data": "400638133393"}
        )
        found = scan(bare, image_base64=blocks[1].data, formats="retail")
        self.assertEqual(found[0]["text"], "4006381333931")

    def test_svg_output(self) -> None:
        blocks = call(
            self.server,
            "generate_barcode",
            {"format": "Code128", "data": "ABC-123", "output": "svg"},
        )
        self.assertTrue(blocks[1].text.startswith("<svg"))

    def test_scene_ground_truth_is_readable(self) -> None:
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

    def test_paths_outside_root_rejected(self) -> None:
        for path in ("../escape.png", "/etc/passwd"):
            with (
                self.subTest(path=path),
                self.assertRaisesRegex(Exception, "outside the allowed"),
            ):
                call(self.server, "scan_barcode_image", {"path": path})

    def test_file_access_off_without_root(self) -> None:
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
        with self.assertRaisesRegex(Exception, "exactly one"):
            call(self.server, "scan_barcode_image", {})


class StdioTest(unittest.TestCase):
    def test_round_trip_over_stdio(self) -> None:
        from mcp import ClientSession, StdioServerParameters
        from mcp.client.stdio import stdio_client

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
                assert result.structuredContent is not None
                return str(result.structuredContent["barcodes"][0]["text"])

        with tempfile.TemporaryDirectory() as root:
            self.assertEqual(asyncio.run(run(root)), "stdio ok")


if __name__ == "__main__":
    unittest.main()
