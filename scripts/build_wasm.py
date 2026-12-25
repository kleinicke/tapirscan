#!/usr/bin/env python3
"""Build the scanner's WASM files from the adapter around the public Rust API."""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

from build import ROOT, rust_toolchain, wasm_flags

MANIFEST = ROOT / "bindings/javascript/wasm/build.json"
# The compiler flags of each file: retail.wasm reads EAN and UPC alone.
ASSETS = {"medium.wasm": [], "retail.wasm": ["--cfg", "tapirscan_retail"]}


def source_paths(folder: Path) -> list[Path]:
    """Exclude Cargo output when collecting maintained Rust source inputs."""
    return [
        path
        for path in folder.rglob("*")
        if path.is_file()
        and path.suffix in {".rs", ".toml", ".lock"}
        and "target" not in path.relative_to(folder).parts
    ]


def source_files() -> dict[str, str]:
    """Hash the Rust, build-script and configuration inputs of the WASM files."""
    paths: set[str] = set()
    for folder in ("bindings/rust", "bindings/wasm"):
        paths.update(
            p.relative_to(ROOT).as_posix() for p in source_paths(ROOT / folder)
        )
    paths.update(
        [
            "scripts/build.py",
            "scripts/build_wasm.py",
            "scripts/wasm_rustc.py",
            "config/formats.json",
        ]
    )
    return {
        name: hashlib.sha256((ROOT / name).read_bytes()).hexdigest()
        for name in sorted(paths)
    }


def build_environment(root: Path = ROOT) -> dict[str, str]:
    """Use stable crate identities and paths, with cache keys tied to the wrapper."""
    env = dict(os.environ, RUSTUP_TOOLCHAIN=rust_toolchain(), CARGO_INCREMENTAL="0")
    cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    env.pop("RUSTFLAGS", None)
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(
        [
            *wasm_flags(),
            f"--remap-path-prefix={root}=/tapirscan",
            f"--remap-path-prefix={cargo_home}=/cargo",
        ]
    )
    source = Path(__file__).with_name("wasm_rustc.py")
    wrapper_hash = hashlib.sha256(source.read_bytes()).hexdigest()[:16]
    wrapper = root / f"build/wasm-rustc/{wrapper_hash}.py"
    wrapper.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source, wrapper)
    wrapper.chmod(0o755)
    if os.name == "nt":
        launcher = wrapper.with_suffix(".cmd")
        launcher.write_text(f'@"{sys.executable}" "{wrapper}" %*\n')
        wrapper = launcher
    env["RUSTC_WRAPPER"] = str(wrapper)
    env["CARGO_TARGET_DIR"] = str(root / "build/wasm-target")
    return env


def build(
    env: dict[str, str], name: str, target: Path, expected_hash: str | None = None
) -> bytes:
    """Compile the adapter as the file ``name`` of ``target`` and return its content."""
    flags = "\x1f".join([env["CARGO_ENCODED_RUSTFLAGS"], *ASSETS[name]])
    subprocess.run(
        [
            "cargo",
            "build",
            "--offline",
            "--locked",
            "--release",
            "--target",
            "wasm32-unknown-unknown",
            "--manifest-path",
            str(ROOT / "bindings/wasm/Cargo.toml"),
        ],
        env={**env, "CARGO_ENCODED_RUSTFLAGS": flags},
        check=True,
    )
    content = (
        Path(env["CARGO_TARGET_DIR"])
        / "wasm32-unknown-unknown/release/tapirscan_wasm.wasm"
    ).read_bytes()
    actual = hashlib.sha256(content).hexdigest()
    if expected_hash is not None and expected_hash != actual:
        msg = "WASM reproducibility mismatch"
        raise SystemExit(msg)
    (target / name).write_bytes(content)
    print(f"Built public Rust API WASM {name}: {actual}", flush=True)
    return content


def source_digest(inputs: dict[str, str]) -> str:
    """Return the digest that the package verifier recomputes from the tree."""
    return hashlib.sha256(
        json.dumps(sorted(inputs.items()), separators=(",", ":")).encode()
    ).hexdigest()


def main() -> None:
    """Build the package's WASM files and describe them in ``build.json``."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--development",
        action="store_true",
        help="Build under build/wasm-development, without a manifest",
    )
    development = parser.parse_args().development
    env = build_environment()
    if development:
        assets = ROOT / "build/wasm-development/assets"
        assets.mkdir(parents=True, exist_ok=True)
        for name in ASSETS:
            build(env, name, assets)
        return
    inputs = source_files()
    digest = source_digest(inputs)
    assets = MANIFEST.parent
    assets.mkdir(parents=True, exist_ok=True)
    previous = json.loads(MANIFEST.read_text()) if MANIFEST.exists() else {}
    # A hash recorded for this same source has to come out again.
    known = previous.get("files", {}) if previous.get("sourceDigest") == digest else {}
    files = {}
    for name in ASSETS:
        content = build(env, name, assets, known.get(name, {}).get("sha256"))
        files[name] = {
            "sha256": hashlib.sha256(content).hexdigest(),
            "bytes": len(content),
        }
    MANIFEST.write_text(
        json.dumps(
            {
                "schema": 2,
                "rustToolchain": rust_toolchain(),
                "sourceDigest": digest,
                "sourceFiles": inputs,
                "files": files,
            },
            indent=2,
        )
        + "\n"
    )
    shutil.copy2(
        ROOT / "bindings/rust/THIRD_PARTY_NOTICES.md",
        ROOT / "bindings/javascript/THIRD_PARTY_NOTICES.md",
    )


if __name__ == "__main__":
    main()
