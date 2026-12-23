import path from "node:path";
import { spawnSync } from "node:child_process";
import { root } from "./format.mjs";
import { rustToolchain } from "./environment.mjs";
const mode = process.argv[2] ?? "js";
const commands = [];
if (mode === "rust") {
  for (const manifest of ["multiformat/Cargo.toml", "tools/package-source/Cargo.toml"])
    commands.push([
      "rustup",
      [
        "run",
        rustToolchain(root),
        "cargo",
        "clippy",
        "--offline",
        "--manifest-path",
        manifest,
        "--all-targets",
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
    ]);
} else if (mode === "js") {
  commands.push([
    process.execPath,
    [
      "tools/quality/node_modules/eslint/bin/eslint.js",
      "--config",
      "tools/quality/eslint.config.mjs",
      "bindings/javascript/src",
      "bindings/javascript/test",
      "bindings/javascript/examples",
      "scripts/*.mjs",
      "tools/quality",
    ],
  ]);
  commands.push([
    process.execPath,
    [
      "tools/quality/node_modules/typescript/bin/tsc",
      "--noEmit",
      "-p",
      "bindings/javascript/tsconfig.json",
    ],
  ]);
  commands.push([
      process.execPath,
      [
        "tools/quality/node_modules/typescript/bin/tsc",
        "--noEmit",
        "--strict",
        "--skipLibCheck",
        "--target",
        "ES2022",
        "--module",
        "NodeNext",
        "bindings/javascript/test/api-types.ts",
      ],
    ]);
} else throw new Error("Use rust or js");
let failed = false;
for (const [command, args] of commands) {
  const result = spawnSync(command, args, {
    cwd: root,
    stdio: "inherit",
    env: { ...process.env, CARGO_TARGET_DIR: path.join(root, ".quality-cache/cargo") },
  });
  if (result.error) console.error(result.error.message);
  failed ||= result.status !== 0;
}
process.exitCode = failed ? 1 : 0;
