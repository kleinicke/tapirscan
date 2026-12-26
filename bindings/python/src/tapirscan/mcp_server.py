"""MCP server that scans and generates barcodes and QR codes.

Install with ``pip install "tapirscan[mcp]"`` and run ``tapirscan-barcode-mcp``.
The ``mcp`` package is imported only when the server is built, so importing this
module never needs it.
"""

from __future__ import annotations

import argparse
import base64
import binascii
import importlib
import io
import json
from contextlib import suppress
from dataclasses import fields
from pathlib import Path
from typing import Any, Literal

import tapirscan
from tapirscan import write
from tapirscan.write import _FIXED_BY_VERIFY, _known, scenes

MAX_IMAGE_BYTES = 64 * 1024 * 1024
MAX_PIXELS = 64_000_000
MIN_SIDE, MAX_SIDE, MAX_CODES = 16, 8192, 64

# Whole-image effects per preset; see `tapirscan.write.scenes.SceneEffects`.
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


def _read_image(files: Files, path: str | None, image_base64: str | None) -> bytes:
    """Return the bytes of an image file that is not too large."""
    from PIL import Image, UnidentifiedImageError  # noqa: PLC0415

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
    # The scan explains why it can't read an unknown file.
    with suppress(UnidentifiedImageError), Image.open(io.BytesIO(data)) as image:
        if image.width * image.height > MAX_PIXELS:
            msg = "Image has more than 64 megapixels."
            raise ValueError(msg)
    return data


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
        if d.get(key):
            out[key] = d[key]
    return out


def _file_type(save_to: str | None, output: str | None) -> str:
    """Return `svg` or `png`: what `save_to` ends in, else `output`, else `png`."""
    if not save_to:
        return output or "png"
    ending = Path(save_to).suffix.lower().removeprefix(".")
    if ending not in ([output] if output else ["svg", "png"]):
        msg = f"save_to must end in .{output or 'svg or .png'}, not {save_to!r}."
        raise ValueError(msg)
    return ending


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
    except ImportError as e:
        msg = 'The MCP server needs an extra package: pip install "tapirscan[mcp]"'
        raise ImportError(msg) from e
    files = Files(roots or [])
    server = fastmcp.FastMCP("tapirscan-barcode", instructions=INSTRUCTIONS)
    png_content = fastmcp.Image

    def scan_barcode_image(
        path: str | None = None,
        image_base64: str | None = None,
        formats: str | list[str] = "common",
        mode: Literal["low", "medium", "high"] = "medium",
    ) -> dict[str, Any]:
        """Scan an image and decode every barcode and QR code in it.

        Give a file `path` (inside the allowed folder) or `image_base64`
        (PNG/JPEG/WebP/TIFF...). `formats` is comma-separated keywords (common,
        retail, extended, all, 1D, 2D, postal) and names such as "QRCode,EAN13".
        "common" is EAN/UPC, Code 128/39, ITF, QR and Data Matrix; "extended" adds
        PDF417, Aztec, MaxiCode, DataBar and more; "all" is every kind of barcode, for
        a code of unknown format (see list_barcode_formats). `mode` trades speed for
        reads: medium is the default; use high for blurry or tiny codes.
        Returns each code's text, format and position (polygon, rect in pixels of the
        image turned upright).
        """
        image = _read_image(files, path, image_base64)
        names = formats.split(",") if isinstance(formats, str) else formats
        selection: Any = [name.strip() for name in names]
        result = tapirscan.scan(image, mode=mode, formats=selection)
        return {
            "count": len(result),
            "image": result.image_size._asdict(),
            "barcodes": [_barcode_json(barcode) for barcode in result],
        }

    # MCP derives each tool's schema from its parameters, so they stay separate.
    def generate_barcode(  # noqa: PLR0913, PLR0917
        format: str,  # noqa: A002
        data: str,
        output: Literal["svg", "png"] | None = None,
        save_to: str | None = None,
        options: dict[str, Any] | None = None,
        check_readable: bool = False,  # noqa: FBT001, FBT002
    ) -> list[Any]:
        """Generate a barcode or QR code image as PNG (the default) or SVG.

        `format` is a name from list_barcode_formats (QRCode, EAN13, Code128,
        DataMatrix, PDF417, Aztec...). `data` is the text to encode (EAN/UPC need
        digits). `options` takes encoder and drawing options such as
        {"ecc": "Q", "module_size": 6, "foreground": "112233", "background":
        "ffffff", "human_readable": true, "padding": 8}, or "width": 400 instead of
        "module_size". `ecc` is the error correction of QR codes: L, M (default), Q or
        H (strongest). Others are quiet_zone and bar_height (modules), rotate
        (degrees), module_mm with dpi (physical size), gs1 (true for data such as
        "(01)09501101530003"), version, variant ("SwissQR", "EPCQR"...) and, for QR
        codes, module_shape ("rounded", "dots"), eye_shape and logo (a file inside the
        allowed folder); an unknown name gets a list of all. `save_to` writes a .png
        or .svg file inside the allowed folder. With
        check_readable the code is also scanned back at small sizes, slight rotation
        and blur, whatever its size here.
        """
        fmt: Any = format
        file_type = _file_type(save_to, output)
        opts: Any = dict(options or {})
        if (logo := opts.get("logo")) is not None:
            if not isinstance(logo, str) or not logo:
                msg = f"`logo` is the path of a file, not {logo!r}"
                raise ValueError(msg)
            opts["logo"] = _read_image(files, logo, None)  # Only from allowed folders.
        verification: dict[str, Any] | None = None
        if check_readable:
            fixed = (*_FIXED_BY_VERIFY, "channels")
            style = {k: v for k, v in opts.items() if k not in fixed}
            v = write.verify(fmt, data, **style)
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
        if file_type == "svg":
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
        module_size, foreground, background, human_readable. Encoder options such as
        ecc go into "options": {"ecc": "H"}. `preset` sets
        whole-image camera effects (clean, mild, phone_photo, bad_print); `effects`
        overrides single ones (blur, noise, shadow, jpeg_quality..., or glare as
        {"strength": 0.8, "x": 0.3, "y": 0.4, "radius": 0.2}, all 0-1). `save_to`
        writes a .png file. The result lists the exact ground truth (text, corners)
        of every code, so it can be fed to scan_barcode_image to test how readable it
        is.
        """
        if not (MIN_SIDE <= width <= MAX_SIDE and MIN_SIDE <= height <= MAX_SIDE):
            msg = f"width and height must be {MIN_SIDE}-{MAX_SIDE}."
            raise ValueError(msg)
        if not 1 <= len(codes) <= MAX_CODES:
            msg = f"Give 1-{MAX_CODES} codes."
            raise ValueError(msg)
        _file_type(save_to, "png")
        fx: Any = {**SCENE_PRESETS[preset], **(effects or {})}
        specs = []
        for entry in codes:
            spec: Any = dict(entry)
            if not {"format", "data"} <= spec.keys():
                msg = f"Each code needs format and data, not only {sorted(spec)}."
                raise ValueError(msg)
            _known(spec, frozenset(f.name for f in fields(scenes.Code)), "code option")
            fmt, data = spec.pop("format"), spec.pop("data")
            at = spec.pop("at", None)
            specs.append(scenes.Code(fmt, data, at=tuple(at) if at else None, **spec))
        scene = scenes.random_scene(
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
            "generate_and_scan": list(write.WRITE_FORMATS),
            "scan_keywords": {
                name: ", ".join(formats)
                for name, formats in tapirscan.FORMAT_GROUPS.items()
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
