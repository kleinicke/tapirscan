#!/usr/bin/env python3
"""Test the native library on 32-bit targets with the Android NDK.

The tests are linked statically for 32-bit x86, so a Linux x86-64 host runs them
without a device. 32-bit Arm tests are only compiled, which checks the struct
layouts of the C header and of the Rust ABI.
"""

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

from build_android import MIN_API, toolchain
from build_native import cargo_env, prepare_native_crate, static_library
from prepare_rust import prepared_package

from build import ROOT

TARGET = ROOT / "build/target-32bit"
OUT = ROOT / "build/test-32bit"
X86 = "i686-linux-android"
ARM = "armv7-linux-androideabi"
CLANG = {X86: "i686-linux-android", ARM: "armv7a-linux-androideabi"}
# The first API level whose static C library the whole test suite links against.
STATIC_API = max(MIN_API, 26)
# 32-bit Bionic refuses process ids above this, the default of old kernels.
LARGEST_PID = 65535


def environment(tools: Path, target: str) -> dict[str, str]:
    """Return the cargo environment which links static test programs for `target`."""
    clang = tools / "bin" / f"{CLANG[target]}{STATIC_API}-clang"
    env = cargo_env(TARGET, target)
    key = target.replace("-", "_")
    env[f"CC_{key}"] = str(clang)
    env[f"AR_{key}"] = str(tools / "bin/llvm-ar")
    env[f"CARGO_TARGET_{key.upper()}_LINKER"] = str(clang)
    flags = ["-C", "target-feature=+crt-static"]
    if target == X86:
        # Static x86 programs need the compiler's CPU detection from this library.
        builtins = sorted(
            tools.glob("lib/clang/*/lib/linux/libclang_rt.builtins-i686-android.a")
        )
        flags += ["-C", f"link-arg={builtins[-1]}"]
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    return env


def rust_tests(manifest: Path, target: str, env: dict[str, str]) -> Path:
    """Build a crate's library tests and return the test program."""
    completed = subprocess.run(
        [
            "cargo",
            "test",
            "--offline",
            "--release",
            "--no-run",
            "--lib",
            "--target",
            target,
            "--message-format=json-render-diagnostics",
            "--manifest-path",
            str(manifest),
        ],
        cwd=ROOT,
        env=env,
        check=True,
        text=True,
        stdout=subprocess.PIPE,
    )
    programs = [
        message["executable"]
        for message in map(json.loads, completed.stdout.splitlines())
        if message.get("reason") == "compiler-artifact" and message.get("executable")
    ]
    if len(programs) != 1:
        error = f"Expected one test program for {manifest}, got {programs}"
        raise ValueError(error)
    return Path(programs[0])


def c_programs(tools: Path, library: Path) -> list[Path]:
    """Build the C smoke test and the C++ API test against the static library."""
    include = [
        f"-I{ROOT / 'bindings/c/include'}",
        f"-I{ROOT / 'bindings/cpp/include'}",
    ]
    programs = []
    for compiler, standard, source, name in (
        ("clang", "-std=c11", "bindings/c/tests/smoke.c", "c_smoke"),
        ("clang++", "-std=c++17", "bindings/cpp/tests/api.cpp", "cpp_api"),
    ):
        program = OUT / name
        subprocess.run(
            [
                str(tools / "bin" / f"{CLANG[X86]}{STATIC_API}-{compiler}"),
                standard,
                "-static",
                "-O1",
                "-UNDEBUG",
                "-Wall",
                "-Wextra",
                "-Wshorten-64-to-32",
                *include,
                str(ROOT / source),
                str(library),
                "-lm",
                "-o",
                str(program),
            ],
            check=True,
        )
        programs.append(program)
    return programs


def build(public_crate: Path, ndk: Path) -> list[Path]:
    """Build every test program; return those which run on 32-bit x86."""
    tools = toolchain(ndk)
    subprocess.run(["rustup", "target", "add", X86, ARM], check=True)
    OUT.mkdir(parents=True, exist_ok=True)
    native = prepare_native_crate(public_crate)
    env = environment(tools, X86)
    library = static_library(native, X86, env)
    programs = c_programs(tools, library)
    for manifest in (native / "Cargo.toml", public_crate / "Cargo.toml"):
        programs.append(rust_tests(manifest, X86, env))
    # Compiling checks the constant layout assertions of the C ABI crate.
    rust_tests(native / "Cargo.toml", ARM, environment(tools, ARM))
    return programs


def runs_here() -> bool:
    """Tell whether this host can execute the 32-bit x86 test programs."""
    if not sys.platform.startswith("linux") or os.uname().machine != "x86_64":
        return False
    limit = int(Path("/proc/sys/kernel/pid_max").read_text(encoding="ascii"))
    if limit > LARGEST_PID + 1:
        error = (
            "32-bit Bionic needs small process ids; run "
            f"`sudo sysctl -w kernel.pid_max={LARGEST_PID}` first"
        )
        raise SystemExit(error)
    return True


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ndk", type=Path, required=True, help="Android NDK directory")
    parser.add_argument(
        "--build-only", action="store_true", help="Compile without running"
    )
    args = parser.parse_args()
    public = ROOT / "build/crates/tapirscan"
    with prepared_package(public, refresh=True):
        built = build(public, args.ndk)
    if args.build_only or not runs_here():
        print("Built:", *built, sep="\n  ", flush=True)
    else:
        for program in built:
            print(f"Running {program.name}", flush=True)
            subprocess.run([str(program)], cwd=ROOT, check=True)
