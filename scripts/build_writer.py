#!/usr/bin/env python3
"""Build the barcode writer (writer/abi) for the JavaScript and Python bindings.

The writer is a separate library: building it never touches the reader's
WASM files, native library or their build scripts.

- ``--wasm`` (default): ``bindings/javascript/wasm/write.wasm`` plus
  ``write.json`` (size and SHA-256).
- ``--native``: the host's ``libtapirscan_write`` shared library, copied to
  ``build/native/`` next to the reader library (the wheel build bundles it).
"""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

from build import PYTHON_NATIVE, ROOT, rust_toolchain

ABI = ROOT / "writer/abi"
WASM_TARGET = "wasm32-unknown-unknown"
JS_WASM = ROOT / "bindings/javascript/wasm"
NATIVE = ROOT / "build/native"


def caller_flags() -> list[str]:
    """Return the caller's CARGO_ENCODED_RUSTFLAGS or RUSTFLAGS (musl: -crt-static)."""
    encoded = os.environ.get("CARGO_ENCODED_RUSTFLAGS")
    if encoded is not None:
        return encoded.split("\x1f") if encoded else []
    return os.environ.get("RUSTFLAGS", "").split()


def environment(target_dir: Path, extra: list[str] | None = None) -> dict[str, str]:
    """Pinned toolchain, no stray flags, paths remapped for reproducible output."""
    env = dict(os.environ)
    env.pop("RUSTFLAGS", None)
    cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    env.update(
        RUSTUP_TOOLCHAIN=rust_toolchain(),
        CARGO_INCREMENTAL="0",
        CARGO_TARGET_DIR=str(target_dir),
        CARGO_ENCODED_RUSTFLAGS="\x1f".join(
            [
                f"--remap-path-prefix={ROOT}=/tapirscan",
                f"--remap-path-prefix={cargo_home}=/cargo",
                *(extra or []),
            ]
        ),
    )
    return env


def cargo_build(env: dict[str, str], *extra: str) -> None:
    """Build writer/abi in release mode with the locked (empty) dependency set."""
    subprocess.run(
        ["cargo", "build", "--release", "--locked", *extra],
        cwd=ABI,
        env=env,
        check=True,
    )


def build_wasm() -> None:
    """Build write.wasm for the JavaScript package and record its size and hash."""
    target_dir = ROOT / "build/writer-wasm"
    cargo_build(environment(target_dir), "--target", WASM_TARGET)
    built = target_dir / WASM_TARGET / "release/tapirscan_write.wasm"
    JS_WASM.mkdir(parents=True, exist_ok=True)
    out = JS_WASM / "write.wasm"
    shutil.copyfile(built, out)
    data = out.read_bytes()
    record = {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}
    (JS_WASM / "write.json").write_text(
        json.dumps(record, indent=2) + "\n", encoding="utf-8"
    )
    print(f"{out.relative_to(ROOT)}: {record['bytes']} bytes")


def build_native() -> None:
    """Build the host writer library next to the reader library."""
    target_dir = ROOT / "build/writer-target"
    # Host builds keep the caller's flags, as scripts/build_native.py does.
    cargo_build(environment(target_dir, caller_flags()))
    names = {
        "darwin": "libtapirscan_write.dylib",
        "win32": "tapirscan_write.dll",
    }
    name = names.get(sys.platform, "libtapirscan_write.so")
    for folder in (NATIVE, PYTHON_NATIVE):
        folder.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(target_dir / "release" / name, folder / name)
    print(f"{(NATIVE / name).relative_to(ROOT)}")


def main() -> None:
    """Build the requested writer artifacts (write.wasm by default)."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wasm", action="store_true", help="build write.wasm")
    parser.add_argument("--native", action="store_true", help="build the native lib")
    args = parser.parse_args()
    if not args.native or args.wasm:
        build_wasm()
    if args.native:
        build_native()


if __name__ == "__main__":
    main()
