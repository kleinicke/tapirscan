"""MCP server that scans and generates barcodes and QR codes.

Install with ``pip install "tapirscan[mcp]"`` and run ``tapirscan-barcode-mcp``.
The ``mcp`` and Pillow packages are imported only when the server is built, so
importing this module never needs them.
"""

from __future__ import annotations

import argparse
import base64
import binascii
import importlib
import io
import json
from pathlib import Path
from typing import TYPE_CHECKING, Any, Literal

import tapirscan
from tapirscan import write
from tapirscan._write_registry import WRITE_FORMATS

if TYPE_CHECKING:
    from PIL.Image import Image as PilImage

MAX_IMAGE_BYTES = 64 * 1024 * 1024
MAX_PIXELS = 64_000_000
MIN_SIDE, MAX_SIDE, MAX_CODES = 16, 8192, 64

# Whole-image effects per preset; see `tapirscan.write.SceneEffects`.
SCENE_PRESETS: dict[str, dict[str, Any]] = {
    "clean": {},
    "mild": {"blur": 0.8, "noise": 4, "gradient": 0.2, "jpeg_quality": 85},
    "phone_photo": {
        "blur": 1.2,
        "noise": 6,
        "vignette": 0.25,
        "shadow": 0.25,
        "gradient": 0.3,
        "jpeg_quality": 70,
    },
    "bad_print": {
        "blur": 1.6,
        "noise": 10,
        "gradient": 0.4,
        "downsample": 2,
        "jpeg_quality": 50,
        "salt_pepper": 0.002,
    },
}

INSTRUCTIONS = (
    "Scan, read, decode and generate barcodes and QR codes in images. Use "
    "scan_barcode_image to read every code in a photo, screenshot or scan "
    "(EAN, UPC, Code 128, QR, Data Matrix, PDF417, Aztec and 40+ more formats). "
    "Use generate_barcode to create a barcode or QR code as SVG or PNG, and "
    "render_barcode_scene to make a realistic, distorted test photo of codes."
)


class Files:
    """Resolves paths inside the allowed roots; no roots means base64 only."""

    def __init__(self, roots: list[Path]) -> None:
        """Remember the resolved allowed folders."""
        self.roots = [r.resolve() for r in roots]

    def resolve(self, path: str) -> Path:
        """Return an absolute path inside a root, or raise ValueError."""
        if not self.roots:
            msg = (
                "File access is off: start the server with --root DIR, "
                "or pass image_base64."
            )
            raise ValueError(msg)
        p = Path(path).expanduser()
        for candidate in [p] if p.is_absolute() else [r / p for r in self.roots]:
            resolved = candidate.resolve()
            if any(resolved.is_relative_to(r) for r in self.roots):
                return resolved
        msg = f"Path is outside the allowed folders: {[str(r) for r in self.roots]}"
        raise ValueError(msg)


def _load_image(files: Files, path: str | None, image_base64: str | None) -> PilImage:
    from PIL import Image  # noqa: PLC0415

    if bool(path) == bool(image_base64):
        msg = "Give exactly one of path or image_base64."
        raise ValueError(msg)
    if path:
        file = files.resolve(path)
        if file.stat().st_size > MAX_IMAGE_BYTES:
            msg = "Image file is larger than 64 MiB."
            raise ValueError(msg)
        data = file.read_bytes()
    else:
        payload = (image_base64 or "").split(",", 1)[-1]  # accept data: URLs
        try:
            data = base64.b64decode(payload)
        except binascii.Error as e:
            msg = f"image_base64 is not valid base64: {e}"
            raise ValueError(msg) from e
        if len(data) > MAX_IMAGE_BYTES:
            msg = "Image is larger than 64 MiB."
            raise ValueError(msg)
    img = Image.open(io.BytesIO(data))
    if img.width * img.height > MAX_PIXELS:
        msg = "Image has more than 64 megapixels."
        raise ValueError(msg)
    img.load()
    # The scanner lays transparent images on white; convert() would drop their alpha.
    direct = {"L", "RGB", "RGBA", "LA", "PA", "P"}
    return img if img.mode in direct else img.convert("RGB")


def _barcode_json(barcode: tapirscan.Barcode) -> dict[str, Any]:
    d = barcode.as_dict()
    out: dict[str, Any] = {
        "text": barcode.text,
        "format": str(barcode.format),
        "rect": d["rect"],
        "polygon": [[round(x, 1), round(y, 1)] for x, y in barcode.polygon],
        "support": barcode.support,
    }
    for key in (
        "gs1",
        "symbology_identifier",
        "ean_add_on",
        "structured_append",
        "content",
        "composite",
    ):
        if d.get(key) is not None:
            out[key] = d[key]
    return out


def _save(files: Files, save_to: str | None, data: bytes | str) -> str | None:
    if not save_to:
        return None
    file = files.resolve(save_to)
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_bytes(data.encode() if isinstance(data, str) else data)
    return str(file)


# The tools are closures over the allowed roots, so their bodies count towards this
# function's size.
def build_server(  # noqa: C901, PLR0915
    roots: list[Path] | None = None,
) -> Any:  # noqa: ANN401
    """Create the MCP server; file access is limited to ``roots``."""
    try:
        fastmcp = importlib.import_module("mcp.server.fastmcp")
        importlib.import_module("PIL.Image")
    except ImportError as e:
        msg = 'The MCP server needs extra packages: pip install "tapirscan[mcp]"'
        raise ImportError(msg) from e
    files = Files(roots or [])
    server = fastmcp.FastMCP("tapirscan-barcode", instructions=INSTRUCTIONS)
    png_content = fastmcp.Image

    def scan_barcode_image(
        path: str | None = None,
        image_base64: str | None = None,
        formats: str = "common",
        mode: Literal["low", "medium", "high"] = "medium",
    ) -> dict[str, Any]:
        """Scan an image and decode every barcode and QR code in it.

        Give a file `path` (inside the allowed folder) or `image_base64`
        (PNG/JPEG/WebP/TIFF...). `formats` is a keyword (common, retail, 1D, 2D,
        gs1, all) or comma-separated names such as "QRCode,EAN13"; "common" is EAN/UPC,
        Code 128/39, ITF, QR and Data Matrix, "all" adds PDF417, Aztec, MaxiCode,
        DataBar and more (see list_barcode_formats), "gs1" is GS1's formats with
        GS1 Composite. Other opt-in formats (postal, DotCode,
        Han Xin, MicroPDF417...) must be named. `mode` trades speed for reads:
        medium is the default; use high for blurry or tiny codes.
        Returns each code's text, format and position (polygon, rect in pixels).
        """
        img = _load_image(files, path, image_base64)
        selection: Any = (
            [f.strip() for f in formats.split(",")] if "," in formats else formats
        )
        result = tapirscan.scan(img, mode=mode, formats=selection)
        return {
            "count": len(result.barcodes),
            "image": {"width": img.width, "height": img.height},
            "barcodes": [_barcode_json(b) for b in result.barcodes],
        }

    # MCP derives each tool's schema from its parameters, so they stay separate.
    def generate_barcode(  # noqa: PLR0913, PLR0917
        format: str,  # noqa: A002
        data: str,
        output: Literal["svg", "png"] = "png",
        save_to: str | None = None,
        options: dict[str, Any] | None = None,
        check_readable: bool = False,  # noqa: FBT001, FBT002
    ) -> list[Any]:
        """Generate a barcode or QR code image as PNG or SVG.

        `format` is a name from list_barcode_formats (QRCode, EAN13, Code128,
        DataMatrix, PDF417, Aztec...). `data` is the text to encode (EAN/UPC need
        digits). `options` takes encoder and drawing options such as
        {"ecc": 2, "module_size": 6, "foreground": "112233", "background":
        "ffffff", "human_readable": true, "padding": 8, "width": 400}. `save_to`
        writes the file inside the allowed folder. With check_readable the code is
        also scanned back at small sizes, slight rotation and blur.
        """
        fmt: Any = format
        opts: Any = dict(options or {})
        verification: dict[str, Any] | None = None
        if check_readable:
            v = write.verify(fmt, data, **opts)
            verification = {
                "ok": v.ok,
                "passed": v.passed,
                "tried": v.tried,
                "warnings": v.warnings,
            }
        symbol: Any = {
            k: v for k, v in opts.items() if k in write.SymbolOptions.__optional_keys__
        }
        info = write.encode(fmt, data, **symbol)
        meta: dict[str, Any] = {
            "format": info.format,
            "text": info.text,
            "verification": verification,
        }
        if output == "svg":
            svg = write.svg(fmt, data, **opts)
            meta["saved_to"] = _save(files, save_to, svg)
            return [json.dumps(meta), svg]
        img = write.image(fmt, data, **opts)
        png = img.png()
        meta.update(
            width=img.width, height=img.height, saved_to=_save(files, save_to, png)
        )
        return [json.dumps(meta), png_content(data=png, format="png")]

    def render_barcode_scene(  # noqa: PLR0913, PLR0917
        codes: list[dict[str, Any]],
        width: int = 800,
        height: int = 600,
        preset: Literal["clean", "mild", "phone_photo", "bad_print"] = "phone_photo",
        seed: int = 0,
        effects: dict[str, Any] | None = None,
        save_to: str | None = None,
    ) -> list[Any]:
        """Render a realistic, distorted test image containing barcodes.

        Each entry of `codes` is {"format": "QRCode", "data": "hello", "at": [x, y]}
        (centre in pixels; omitted = placed automatically) plus optional
        distortions: rotate, tilt [yaw, pitch], curve, warp, crumple, damage (0-1),
        module_size, foreground, background, human_readable. `preset` sets
        whole-image camera effects (clean, mild, phone_photo, bad_print); `effects`
        overrides single ones (blur, noise, glare, shadow, jpeg_quality...). The
        result lists the exact ground truth (text, corners) of every code, so it
        can be fed to scan_barcode_image to test how readable it is.
        """
        if not (MIN_SIDE <= width <= MAX_SIDE and MIN_SIDE <= height <= MAX_SIDE):
            msg = f"width and height must be {MIN_SIDE}-{MAX_SIDE}."
            raise ValueError(msg)
        if not 1 <= len(codes) <= MAX_CODES:
            msg = f"Give 1-{MAX_CODES} codes."
            raise ValueError(msg)
        fx: Any = {**SCENE_PRESETS[preset], **(effects or {})}
        specs = []
        for entry in codes:
            spec: Any = dict(entry)
            fmt, data = spec.pop("format"), spec.pop("data")
            at = spec.pop("at", None)
            specs.append(write.Code(fmt, data, at=tuple(at) if at else None, **spec))
        scene = write.random_scene(
            width,
            height,
            specs,
            seed=seed,
            channels=4,
            effects=fx or None,
            background={"type": "solid", "color": "ffffff"},
            random=0,
        ).render()
        png = scene.image.flatten().png()
        meta = {
            "width": width,
            "height": height,
            "seed": seed,
            "saved_to": _save(files, save_to, png),
            "codes": [
                {
                    "format": t.format,
                    "text": t.text,
                    "corners": [list(p) for p in t.corners],
                    "visible": t.visible,
                }
                for t in scene.codes
            ],
        }
        return [json.dumps(meta), png_content(data=png, format="png")]

    def list_barcode_formats() -> dict[str, Any]:
        """List the barcode formats that can be generated and scanned, and keywords."""
        return {
            "generate_and_scan": list(WRITE_FORMATS),
            "scan_keywords": {
                "common": (
                    "EAN13, UPCA, EAN8, UPCE, Code128, Code39, ITF, QRCode, "
                    "DataMatrix (default)"
                ),
                "retail": "EAN13, UPCA, EAN8, UPCE",
                "1D": "all linear formats except opt-in ones",
                "2D": "all matrix formats except opt-in ones",
                "all": "every format except opt-in ones (postal, Han Xin, ...)",
            },
        }

    # Image results go back as image content, so these two skip structured output.
    plain = server.tool(structured_output=False)
    structured = server.tool()
    structured(scan_barcode_image)
    plain(generate_barcode)
    plain(render_barcode_scene)
    structured(list_barcode_formats)
    return server


def main() -> None:
    """Run the server on stdio."""
    parser = argparse.ArgumentParser(prog="tapirscan-barcode-mcp", description=__doc__)
    parser.add_argument(
        "--root",
        action="append",
        type=Path,
        default=[],
        help="Folder the server may read images from and write files to "
        "(repeatable). Without it, only image_base64 input works and nothing "
        "is written.",
    )
    args = parser.parse_args()
    build_server(args.root).run()


if __name__ == "__main__":
    main()
