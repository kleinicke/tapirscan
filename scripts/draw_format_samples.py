"""Draw one small sample of every format for the README: docs/assets/formats/*.svg.

Needs the tapirscan package (pip install tapirscan). Run it after adding a format.
"""

from __future__ import annotations

import html
import json
import sys
from itertools import groupby
from pathlib import Path
from typing import TYPE_CHECKING, cast

from tapirscan import write

if TYPE_CHECKING:
    from tapirscan.write import SymbolOptions, WriteFormat

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "docs/assets/formats"
WIDTH, HEIGHT = 144, 48
BAR_HEIGHT = 34  # leaves a line of text below

# What a sample holds, the text printed below its bars ("" for none) and writer options.
SAMPLES: dict[str, tuple[str, str, SymbolOptions]] = {
    "EAN13": ("4006381333931", "", {}),
    "UPCA": ("036000291452", "", {}),
    "EAN8": ("96385074", "", {}),
    "UPCE": ("01234565", "", {}),
    "Code128": ("TAPIR-128", "TAPIR-128", {}),
    "Code39": ("TAPIR", "*TAPIR*", {}),
    "ITF": ("10012345678902", "1 00 12345 67890 2", {}),
    "QRCode": ("tapirscan.dev", "", {}),
    "DataMatrix": ("tapirscan.dev", "", {}),
    "DataBar": ("0950110153000", "(01)09501101530003", {"variant": "StackedOmni"}),
    "DataBarExpanded": ("(10)TAPIR", "(10)TAPIR", {}),
    "DataBarLimited": ("0950110153000", "(01)09501101530003", {}),
    "Codabar": ("A40156B", "A40156B", {}),
    "Code93": ("TAPIR-93", "TAPIR-93", {}),
    "PDF417": ("tapirscan.dev", "", {"columns": 2}),
    "Aztec": ("tapirscan.dev", "", {}),
    "MicroQRCode": ("TAPIR", "", {}),
    "MaxiCode": ("tapirscan.dev", "", {}),
    "MSIPlessey": ("1234567", "1234567", {}),
    "Code11": ("123-456", "123-456", {}),
    "Pharmacode": ("1234", "", {}),
    "Telepen": ("TAPIR", "TAPIR", {}),
    "Industrial25": ("1234567", "1234567", {}),
    "IATA25": ("1234567", "1234567", {}),
    "Matrix25": ("1234567", "1234567", {}),
    "Datalogic25": ("1234567", "1234567", {}),
    "MicroPDF417": ("tapirscan", "", {"columns": 4}),
    "RMQRCode": ("tapirscan", "", {"rows": 7}),
    "DotCode": ("TAPIRSCAN", "", {}),
    "HanXin": ("tapirscan", "", {}),
    "GS1Composite": ("0950110153000", "", {"composite": "(17)271231"}),
    "RM4SCC": ("SN34RD1A", "", {}),
    "Mailmark": ("1100000000000XY11", "", {}),
    "KIX": ("2500GG30250", "", {}),
    "IntelligentMail": ("01234567094987654321", "", {}),
    "POSTNET": ("555551237", "", {}),
    "PLANET": ("01234567890", "", {}),
    "AustraliaPost": ("1139987520", "", {}),
    "JapanPost": ("1540023-1-3-2", "", {}),
    "KoreaPost": ("123456", "123456", {}),
    "Code39Extended": ("Tapir", "Tapir", {}),
    "Code32": ("01234567", "A012345676", {}),
    "PZN": ("0253287", "PZN - 02532876", {}),
    "TelepenNumeric": ("123456", "123456", {}),
}

# EAN and UPC: the modules of the longer guard bars, and digits with their middle.
GUARDS = {
    "EAN13": ((0, 3), (45, 50), (92, 95)),
    "UPCA": ((0, 10), (45, 50), (85, 95)),
    "EAN8": ((0, 3), (31, 36), (64, 67)),
    "UPCE": ((0, 3), (45, 51)),
}
DIGITS = {
    "EAN13": (("4", -6), ("006381", 24.5), ("333931", 71.5)),
    "UPCA": (("0", -6), ("36000", 28), ("29145", 67), ("2", 101)),
    "EAN8": (("9638", 17), ("5074", 50)),
    "UPCE": (("0", -6), ("123456", 24), ("5", 57)),
}


def label(text: str, middle: float, spacing: float = 0.5) -> str:
    """Return the text printed below the bars."""
    style = f'font-size="10" text-anchor="middle" letter-spacing="{spacing:g}"'
    return (
        f'<text x="{middle:g}" y="46" font-family="Arial,Helvetica,sans-serif" {style}>'
        f"{html.escape(text)}</text>"
    )


def bars(
    rows: list[bytes], heights: list[float], module: float, x: float, y: float
) -> str:
    """Return the path of a grid: equal rows become one, and dark neighbours one bar."""
    path = []
    row = 0
    for modules, equal in groupby(rows):
        count = len(list(equal))
        height = sum(heights[row : row + count])
        row += count
        column = 0
        for dark, run in groupby(modules):
            width = len(list(run))
            if dark:
                path.append(
                    f"M{x + column * module:g} {y:g}h{width * module:g}v{height:g}"
                    f"h{-width * module:g}z"
                )
            column += width
        y += height
    return f'<path d="{"".join(path)}"/>'


def dots(rows: list[bytes], module: float, x: float, y: float) -> str:
    """Return round dots for the dark modules."""
    return "".join(
        f'<circle cx="{x + (i + 0.5) * module:g}" cy="{y + (j + 0.5) * module:g}" '
        f'r="{module * 0.45:g}"/>'
        for j, modules in enumerate(rows)
        for i, dark in enumerate(modules)
        if dark
    )


def maxicode(data: str) -> str:
    """Return a MaxiCode, whose hexagons are no grid, scaled to the sample."""
    svg = write.svg("MaxiCode", data, quiet_zone=0)
    width, height = map(float, svg.split('viewBox="0 0 ')[1].split('"')[0].split())
    scale = (HEIGHT - 4) / height
    inner = svg[svg.index(">") + 1 : svg.rindex("</svg>")]
    left = (WIDTH - width * scale) / 2
    return f'<g transform="translate({left:.2f} 2) scale({scale:.4f})">{inner}</g>'


def sample(name: str) -> str:
    """Return the drawing of one format."""
    data, text, options = SAMPLES[name]
    # A composite is an option of its bar code, not a format of the writer.
    written = cast("WriteFormat", "DataBar" if name == "GS1Composite" else name)
    symbol = write.encode(written, data, **options)
    columns, count = symbol.grid_width, symbol.grid_height
    rows = [symbol.modules[i * columns : (i + 1) * columns] for i in range(count)]
    limit = WIDTH - 8
    if name in GUARDS:
        left = (WIDTH - columns) // 2
        guards = bytes(
            any(a <= i < b for a, b in GUARDS[name]) and dark
            for i, dark in enumerate(rows[0])
        )
        drawing = bars([rows[0], guards], [BAR_HEIGHT, 5], 1, left, 2)
        return drawing + "".join(
            label(digits, left + middle, 1) for digits, middle in DIGITS[name]
        )
    if name == "MaxiCode":
        return maxicode(data)
    if text or symbol.kind == "linear":
        height = BAR_HEIGHT if text else HEIGHT - 8
        module = min(2 if columns * 2 <= limit else 1, limit / columns)
        # A stacked DataBar has thin rows between its two rows of bars.
        tall = [row in (rows[0], rows[-1]) for row in rows]
        share = (height - tall.count(False) * module) / tall.count(True)
        heights = [share if is_tall else module for is_tall in tall]
        left = (WIDTH - columns * module) // 2
        drawing = bars(rows, heights, module, left, 2 if text else 4)
        return drawing + (label(text, WIDTH / 2) if text else "")
    module = max(1, min(limit // columns, (HEIGHT - 2) // count))
    if name == "MicroPDF417":
        height = 2.0
    elif symbol.kind == "four_state" or name in {"POSTNET", "PLANET"}:
        height = module * 1.6
    else:
        height = module
    left = (WIDTH - columns * module) // 2
    top = round((HEIGHT - count * height) / 2)
    if name == "DotCode":
        return dots(rows, module, left, top)
    return bars(rows, [height] * count, module, left, top)


def main() -> int:
    """Write the samples."""
    names = {
        item[0]
        for item in json.loads((ROOT / "config/formats.json").read_text())["formats"]
    }
    if names != set(SAMPLES):
        print(f"Samples and formats differ: {names ^ set(SAMPLES)}", file=sys.stderr)
        return 1
    OUTPUT.mkdir(parents=True, exist_ok=True)
    size = f'width="{WIDTH}" height="{HEIGHT}"'
    for name in SAMPLES:
        (OUTPUT / f"{name}.svg").write_text(
            f'<svg xmlns="http://www.w3.org/2000/svg" {size} '
            f'viewBox="0 0 {WIDTH} {HEIGHT}"><rect {size} rx="4" fill="#fff"/>'
            f"{sample(name)}</svg>\n"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
