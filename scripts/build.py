"""The repository root, compiled modes and toolchain that the build scripts share."""

import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# Where the Python package looks for its libraries, also in a source checkout.
PYTHON_NATIVE = ROOT / "bindings/python/src/tapirscan/_native"
# The compiled engines; High runs Medium's (bindings/rust/src/copies.rs).
MODES = tuple(
    json.loads((ROOT / "config/modes.json").read_text(encoding="utf-8"))["modes"]
)


def rust_toolchain() -> str:
    """Return the Rust channel pinned by rust-toolchain.toml, the single source."""
    match = re.search(
        r'^channel\s*=\s*"([^"]+)"',
        (ROOT / "rust-toolchain.toml").read_text(encoding="utf-8"),
        re.MULTILINE,
    )
    if match is None:
        message = "rust-toolchain.toml has no channel"
        raise ValueError(message)
    return str(match[1])


def wasm_flags() -> list[str]:
    """Canonicalize std source paths whether rust-src is installed or absent."""
    rustc = ["rustc", f"+{rust_toolchain()}"]
    sysroot = subprocess.check_output(
        [*rustc, "--print", "sysroot"],
        text=True,
    ).strip()
    version = subprocess.check_output([*rustc, "-vV"], text=True)
    commit = next(
        line.split(": ", 1)[1]
        for line in version.splitlines()
        if line.startswith("commit-hash: ")
    )
    return [
        "-C",
        "target-feature=+simd128",
        (
            f"--remap-path-prefix={sysroot}/lib/rustlib/src/rust/library="
            f"/rustc/{commit}/library"
        ),
    ]
