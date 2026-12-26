"""The command `tapirscan`: read barcodes from image files."""

from __future__ import annotations

import argparse
import json
import sys
from io import TextIOWrapper
from typing import cast, get_args
from unicodedata import category

from . import Mode, ScanResult, __version__, scan_many
from ._formats import FormatSelection, known_names, plain_name, suggestion


def _formats(names: str) -> list[str]:
    known = known_names()
    formats = []
    for name in names.split(","):
        if plain_name(name) not in known:
            msg = f"unknown format {name!r}.{suggestion(name)}"
            raise argparse.ArgumentTypeError(msg)
        formats.append(known[plain_name(name)])
    return formats


def _visible(text: str) -> str:
    """Escape control characters, so that a barcode can't steer the terminal."""
    return "".join(
        repr(char)[1:-1] if char == "\\" or category(char).startswith("C") else char
        for char in text
    )


def main(arguments: list[str] | None = None) -> int:
    """Return 0 if a barcode was read, 1 if none was, and 2 after an error."""
    parser = argparse.ArgumentParser(
        prog="tapirscan",
        description="Read barcodes from image files.",
        epilog="Exit status: 0 if a barcode was read, 1 if none was, 2 after an error.",
    )
    add = parser.add_argument
    add(
        "files",
        nargs="+",
        metavar="FILE",
        help="an image file, or - for stdin",
    )
    add(
        "-f",
        "--formats",
        type=_formats,
        default="common",
        metavar="NAMES",
        help='names or groups such as "qrcode,retail" (default: common)',
    )
    add("-m", "--mode", choices=get_args(Mode), default="medium", help="the effort")
    add("--json", action="store_true", help="print one JSON object for each file")
    add("--version", action="version", version=f"%(prog)s {__version__}")
    options = parser.parse_args(arguments)
    if isinstance(sys.stdout, TextIOWrapper):  # Not every terminal knows every letter.
        sys.stdout.reconfigure(errors="backslashreplace")

    status = 1
    failed = False
    results = scan_many(
        (sys.stdin.buffer if name == "-" else name for name in options.files),
        formats=cast("FormatSelection", options.formats),
        mode=options.mode,
        return_exceptions=True,
    )
    for name, (_, result) in zip(options.files, results, strict=True):
        if not isinstance(result, ScanResult):
            reason = isinstance(result, OSError) and result.strerror
            print(f"tapirscan: {name}: {reason or result}", file=sys.stderr)
            failed = True
            if options.json:
                print(json.dumps({"file": name, "error": str(result)}))
            continue
        if result:
            status = 0
        if options.json:
            print(json.dumps({"file": name, **result.as_dict()}))
            continue
        for barcode in result:
            row = [barcode.format, _visible(barcode.text)]
            print(*([name, *row] if len(options.files) > 1 else row), sep="\t")
    return 2 if failed else status


if __name__ == "__main__":
    sys.exit(main())
