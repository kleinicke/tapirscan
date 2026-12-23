#!/usr/bin/env python3
"""Assemble a self-contained Cargo package from maintained production sources."""

import argparse
import errno
import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
import time
from collections.abc import Iterator
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path
from typing import BinaryIO

from build import ROOT, rust_toolchain

if sys.platform == "win32":
    import msvcrt
else:
    import fcntl

# Seconds between attempts to take the package lock, and between the messages
# that say a build is waiting for it.
POLL_INTERVAL = 0.5
WAIT_NOTICE = 60.0
# Locks this process holds: a second acquisition would wait for itself.
HELD: set[Path] = set()
# Errors that mean another process holds the lock; others are raised.
BUSY = {errno.EACCES, errno.EAGAIN, errno.EWOULDBLOCK, errno.EDEADLK}


@dataclass
class Module:
    """Namespace of one embedded crate and of the crates that it uses."""

    namespace: str
    aliases: dict[str, str]


def copy_module(
    source: Path,
    destination: Path,
    module: Module,
    *,
    rewriter: Path,
) -> None:
    """Relocate the crate paths of `source` into `module`."""
    files = {
        str(path.relative_to(source)): path.read_text(encoding="utf-8")
        for path in sorted(source.rglob("*.rs"))
    }
    result = json.loads(
        subprocess.check_output(
            [str(rewriter)],
            input=json.dumps(
                {
                    "namespace": module.namespace,
                    "aliases": module.aliases,
                    "files": files,
                }
            ),
            text=True,
        )
    )
    destination.mkdir(parents=True)
    for relative, text in result["files"].items():
        target = destination / ("mod.rs" if relative == "lib.rs" else relative)
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")


def source_rewriter() -> Path:
    """Build the pinned token-aware module relocation tool once per preparation."""
    target = ROOT / "build/source-tool"
    toolchain = rust_toolchain()
    version = subprocess.check_output(
        ["rustc", f"+{toolchain}", "-vV"], cwd=ROOT, text=True
    )
    host = next(
        (
            line.removeprefix("host: ").strip()
            for line in version.splitlines()
            if line.startswith("host: ")
        ),
        None,
    )
    if not host:
        msg = f"`rustc +{toolchain} -vV` reported no host target:\n{version}"
        raise ValueError(msg)
    # An explicit host target and target directory fix the output path, even
    # when the caller's Cargo configuration selects another target (WASM).
    subprocess.run(
        [
            "cargo",
            f"+{toolchain}",
            "build",
            "--target",
            host,
            "--offline",
            "--locked",
            "--manifest-path",
            str(ROOT / "tools/package-source/Cargo.toml"),
            "--target-dir",
            str(target),
        ],
        cwd=ROOT,
        check=True,
    )
    suffix = ".exe" if sys.platform == "win32" else ""
    return target / host / "debug" / f"tapirscan-package-source{suffix}"


def assemble(destination: Path) -> None:
    """Generate a complete package before updating the live Cargo inputs."""
    destination.mkdir(parents=True, exist_ok=True)
    rewriter = source_rewriter()
    binding = ROOT / "bindings/rust"
    for name in ["Cargo.toml", "README.md"]:
        shutil.copy2(binding / name, destination / name)
    if (binding / "Cargo.lock").exists():
        shutil.copy2(binding / "Cargo.lock", destination / "Cargo.lock")
    shutil.copy2(ROOT / "LICENSE", destination / "LICENSE")
    # The crate embeds the multiformat readers, so it carries their notices.
    shutil.copy2(
        ROOT / "multiformat/THIRD_PARTY_NOTICES.md",
        destination / "THIRD_PARTY_NOTICES.md",
    )
    shutil.copytree(binding / "api", destination / "api")
    shutil.copytree(binding / "tests", destination / "tests")
    shutil.copytree(binding / "examples", destination / "examples")
    generated = destination / "generated"
    aliases = {
        "barcode_multiformat": "multiformat",
        "scanner_types": "crate::types",
        "scanner_timer": "crate::timer",
    }
    for source, module in [
        (binding / "src", Module("scanner", aliases)),
        (ROOT / "multiformat/src", Module("multiformat", {})),
    ]:
        copy_module(source, generated / module.namespace, module, rewriter=rewriter)
    (generated / "mod.rs").write_text(
        "pub(crate) mod multiformat;\npub(crate) mod scanner;\n", encoding="utf-8"
    )
    provenance = {
        "adaptations": [
            "crate paths relocated into private modules",
            "C exports use Rust symbol mangling",
            (
                "edge-weight test preserves exact decisions with "
                "4-epsilon relative weight tolerance across libm implementations"
            ),
        ],
        "sourceHashes": {
            str(p.relative_to(ROOT)): hashlib.sha256(p.read_bytes()).hexdigest()
            for folder in [
                binding / "src",
                binding / "api",
                binding / "tests",
                binding / "examples",
                ROOT / "multiformat/src",
            ]
            for p in sorted(folder.rglob("*.rs"))
        },
        "packagingSourceHashes": {
            str(p.relative_to(ROOT)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in [
                Path(__file__),
                binding / "Cargo.toml",
                binding / "Cargo.lock",
                binding / "README.md",
                ROOT / "LICENSE",
                ROOT / "tools/package-source/Cargo.toml",
                ROOT / "tools/package-source/Cargo.lock",
                ROOT / "tools/package-source/src/main.rs",
            ]
        },
        "generatedHashes": {
            str(p.relative_to(destination)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(generated.rglob("*"))
            if p.is_file()
        },
    }
    (destination / "provenance.json").write_text(
        json.dumps(provenance, indent=2) + "\n", encoding="utf-8"
    )


def write_changed(path: Path, data: bytes) -> None:
    """Preserve Cargo input timestamps when generated content is unchanged."""
    if not path.exists() or path.read_bytes() != data:
        path.write_bytes(data)


def sync_tree(source: Path, destination: Path) -> None:
    """Update changed bytes only, removing obsolete generated files."""
    destination.mkdir(parents=True, exist_ok=True)
    for old in destination.iterdir():
        if not (source / old.name).exists():
            if old.is_dir():
                shutil.rmtree(old)
            else:
                old.unlink()
    for item in source.iterdir():
        target = destination / item.name
        if item.is_dir():
            sync_tree(item, target)
        elif not target.exists() or item.read_bytes() != target.read_bytes():
            shutil.copy2(item, target)


def try_lock(handle: BinaryIO) -> bool:
    """Take the exclusive lock on an open file without blocking."""
    handle.seek(0)
    try:
        if sys.platform == "win32":
            msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError as error:
        if error.errno in BUSY:
            return False
        raise
    return True


def unlock(handle: BinaryIO) -> None:
    """Release a lock taken by try_lock; closing the file would also release it."""
    handle.seek(0)
    if sys.platform == "win32":
        msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
    else:
        fcntl.flock(handle.fileno(), fcntl.LOCK_UN)


@contextmanager
def exclusive(lock: Path, *, notice: float = WAIT_NOTICE) -> Iterator[None]:
    """Hold an OS file lock, waiting as long as another build holds it.

    The operating system releases the lock when its holder exits, however it
    exits, so a lock cannot go stale and the wait has no timeout: it only ever
    waits for a build that is still running. The lock file itself stays.
    """
    if lock in HELD:
        msg = f"This process already holds {lock}"
        raise RuntimeError(msg)
    with lock.open("a+b") as handle:
        announced = None
        while not try_lock(handle):
            now = time.monotonic()
            if announced is None or now - announced >= notice:
                print(
                    f"Waiting for another build to release {lock}",
                    file=sys.stderr,
                    flush=True,
                )
                announced = now
            time.sleep(POLL_INTERVAL)
        HELD.add(lock)
        try:
            yield
        finally:
            HELD.discard(lock)
            unlock(handle)


@contextmanager
def prepared_package(destination: Path, *, refresh: bool = False) -> Iterator[Path]:
    """Hold an exclusive package lock through preparation and its consuming build."""
    destination.parent.mkdir(parents=True, exist_ok=True)
    with exclusive(destination.with_name(destination.name + ".build-lock")):
        if destination.exists() and not refresh:
            raise FileExistsError(destination)
        subprocess.run(
            [sys.executable, str(ROOT / "scripts/verify_sources.py")],
            check=True,
        )
        with tempfile.TemporaryDirectory(
            prefix="prepare-", dir=destination.parent
        ) as temporary:
            staged = Path(temporary)
            assemble(staged)
            destination.mkdir(parents=True, exist_ok=True)
            for item in staged.iterdir():
                target = destination / item.name
                if item.is_dir():
                    sync_tree(item, target)
                elif not target.exists() or item.read_bytes() != target.read_bytes():
                    shutil.copy2(item, target)
        print(destination)
        yield destination


def prepare(destination: Path, *, refresh: bool = False) -> None:
    """Refresh generated inputs without touching unchanged files or Cargo caches."""
    with prepared_package(destination, refresh=refresh):
        pass


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "destination", type=Path, nargs="?", default=ROOT / "build/crates/tapirscan"
    )
    parser.add_argument(
        "--refresh",
        action="store_true",
        help="Verify history and refresh sources, keeping Cargo caches",
    )
    args = parser.parse_args()
    prepare(args.destination.resolve(), refresh=args.refresh)
