// Strict checks for the maintained release bindings.
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { root } from "./format.mjs";
import { qualityEnvironment, pythonExecutable, rustToolchain } from "./environment.mjs";
const environment = qualityEnvironment(root);
const mode = process.argv[2] ?? "all";
const supported = ["all", "rust", "python", "native", "js"];
if (!supported.includes(mode)) throw new Error(`Use ${supported.join(", ")}`);
let failed = false;
function run(command, args, extraEnv = {}) {
  const result = spawnSync(command, args, {
    cwd: root,
    stdio: "inherit",
    env: { ...environment, ...extraEnv },
  });
  if (result.error) console.error(result.error.message);
  failed ||= result.status !== 0;
  return result.status === 0;
}
const selected = (name) => mode === "all" || mode === name;
const python = selected("python") ? pythonExecutable(root, environment) : null;
if (selected("js")) {
  const tool = (name, ...args) =>
    run(process.execPath, [`tools/quality/node_modules/${name}`, ...args]);
  tool(
    "eslint/bin/eslint.js",
    "--config",
    "tools/quality/eslint.config.mjs",
    "bindings/javascript/src",
    "bindings/javascript/test",
    "bindings/javascript/examples",
    "scripts/*.mjs",
    "tools/quality",
  );
  tool("typescript/bin/tsc", "--noEmit", "-p", "bindings/javascript/tsconfig.json");
  tool(
    "typescript/bin/tsc",
    "--noEmit",
    "--strict",
    "--skipLibCheck",
    "--target",
    "ES2022",
    "--module",
    "NodeNext",
    "bindings/javascript/test/api-types.ts",
  );
}
if (selected("python")) {
  const bin = path.join(root, ".quality-tools/python/bin");
  run(path.join(bin, "ruff"), ["check", "."]);
  run(path.join(bin, "ruff"), ["format", "--check", "."]);
  run(path.join(bin, "ty"), ["check", "--python", python]);
  run(
    path.join(bin, "mypy"),
    [
      "--python-executable",
      python,
      "--config-file",
      "bindings/python/pyproject.toml",
      "bindings/python/src/tapirscan",
      "bindings/python/tests/typecheck_api.py",
    ],
    { MYPYPATH: "bindings/python/src" },
  );
}
fs.mkdirSync(path.join(root, ".quality-cache"), { recursive: true });
if (selected("native")) {
  const warnings = [
    "-Wall",
    "-Wextra",
    "-Wpedantic",
    "-Wconversion",
    "-Wsign-conversion",
    "-Werror",
  ];
  for (const [compiler, standard, source] of [
    [process.env.CC ?? "clang", "c11", "bindings/c/tests/smoke.c"],
    [process.env.CXX ?? "clang++", "c++17", "bindings/cpp/examples/scan_raw.cpp"],
    [process.env.CXX ?? "clang++", "c++17", "bindings/cpp/tests/api.cpp"],
  ])
    run(compiler, [
      `-std=${standard}`,
      ...warnings,
      "-fsyntax-only",
      "-Ibindings/c/include",
      "-Ibindings/cpp/include",
      source,
    ]);
  const java = environment.JAVA_HOME ? path.join(environment.JAVA_HOME, "bin/javac") : "javac";
  const javaSources = ["main", "test"].flatMap((kind) => {
    const folder = `bindings/java/src/${kind}/java/org/tapirscan`;
    return fs
      .readdirSync(path.join(root, folder))
      .filter((name) => name.endsWith(".java"))
      .map((name) => `${folder}/${name}`);
  });
  run(java, [
    "--release",
    "22",
    "-Xlint:all",
    "-Werror",
    "-d",
    ".quality-cache/java",
    ...javaSources,
  ]);
}
if (selected("rust")) {
  const clippy = (manifest, extra = [], extraEnv = {}) =>
    run(
      "rustup",
      [
        "run",
        rustToolchain(root),
        "cargo",
        "clippy",
        "--offline",
        "--locked",
        "--manifest-path",
        manifest,
        "--all-targets",
        ...extra,
        "--",
        "-D",
        "warnings",
        "-W",
        "clippy::pedantic",
        "-W",
        "clippy::dbg_macro",
        "-W",
        "clippy::todo",
      ],
      { CARGO_TARGET_DIR: path.join(root, "build/native-target"), ...extraEnv },
    );
  clippy("bindings/rust/Cargo.toml");
  clippy("bindings/c/Cargo.toml");
  // The WASM adapter is built once without and once with Medium.
  for (const features of [[], ["--features", "mode-medium"]])
    clippy("bindings/wasm/Cargo.toml", ["--target", "wasm32-unknown-unknown", ...features], {
      RUSTFLAGS: undefined,
      CARGO_ENCODED_RUSTFLAGS: "-C\x1ftarget-feature=+simd128",
    });
}
process.exitCode = failed ? 1 : 0;
