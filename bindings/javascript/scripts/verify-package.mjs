import { createHash } from "node:crypto";
import { readdir, readFile, realpath } from "node:fs/promises";
import { pathToFileURL } from "node:url";

const root = new URL("../../../", import.meta.url);
const pkg = new URL("../", import.meta.url);
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

// Mirrors scripts/build_wasm.py source_files(); the packaging test compares both.
const folders = ["bindings/rust", "bindings/wasm"];
const suffixes = [".rs", ".toml", ".lock"];
const files = [
  "scripts/build.py",
  "scripts/build_wasm.py",
  "scripts/wasm_rustc.py",
  "config/formats.json",
];

async function* walk(folder) {
  for (const entry of await readdir(new URL(`${folder}/`, root), { withFileTypes: true })) {
    if (entry.name === "target") continue;
    const path = `${folder}/${entry.name}`;
    if (entry.isDirectory()) yield* walk(path);
    else if (entry.isFile() && suffixes.some((suffix) => entry.name.endsWith(suffix))) yield path;
  }
}

export async function sourceDigest() {
  const names = new Set(files);
  for (const folder of folders) for await (const path of walk(folder)) names.add(path);
  const entries = [];
  for (const name of [...names].sort())
    entries.push([name, sha256(await readFile(new URL(name, root)))]);
  return sha256(JSON.stringify(entries));
}

// The scanner's WASM files and the workers that load them. scan.wasm, which has every format, is
// also exported by the names of the modes.
const wasmFiles = { "retail.wasm": "browser-worker-retail.js", "scan.wasm": "browser-worker.js" };
export async function verifyPackage() {
  const manifest = JSON.parse(await readFile(new URL("wasm/build.json", pkg), "utf8"));
  if (manifest.schema !== 2) throw Error("Unsupported WASM build manifest");
  if ((await sourceDigest()) !== manifest.sourceDigest)
    throw Error("The WASM files are stale: rebuild them with scripts/build_wasm.py");
  const names = Object.keys(wasmFiles);
  if (Object.keys(manifest.files).sort().join() !== names.join())
    throw Error(`WASM build manifest must list exactly ${names.join(" and ")}`);

  const packageMetadata = JSON.parse(await readFile(new URL("package.json", pkg), "utf8"));
  // The barcode writer (tapirscan/write) ships its own module, checked below.
  const packed = packageMetadata.files.filter((file) => file.startsWith("wasm/")).sort();
  const expected = ["build.json", ...names, "write.wasm"].map((name) => `wasm/${name}`);
  if (packed.join() !== expected.join())
    throw Error("Package file list must include exactly the public WASM files and build.json");
  const { exports } = packageMetadata;
  for (const mode of ["low", "medium", "high", "retail"])
    for (const name of [`browser/${mode}`, `browser/${mode}/worker`, `wasm/${mode}.wasm`])
      if (!(`./${name}` in exports)) throw Error(`Missing package export: ${name}`);
  for (const [name, worker] of Object.entries(wasmFiles)) {
    if (exports[`./wasm/${name}`] !== `./wasm/${name}`) throw Error(`Missing export: ${name}`);
    // Workers need a literal URL so bundlers emit the file.
    const source = await readFile(new URL(`dist/${worker}`, pkg), "utf8");
    if (!source.includes(`"${name}", () => new URL("../wasm/${name}", import.meta.url)`))
      throw Error(`Missing WASM URL in ${worker}`);
    const record = manifest.files[name];
    const binary = await readFile(new URL(`wasm/${name}`, pkg));
    if (binary.byteLength !== record.bytes || sha256(binary) !== record.sha256)
      throw Error(`WASM does not match build.json: ${name}`);
  }
  const { "scan.wasm": all, "retail.wasm": retail } = manifest.files;
  if (retail.bytes > 0.35 * all.bytes) throw Error("retail.wasm holds more than its readers");
  const core = await readFile(new URL("dist/index.js", pkg), "utf8");
  if (!core.includes('"scan.wasm"')) throw Error("The core must load scan.wasm");
  await verifyWriter(packageMetadata);
  const targets = Object.values(exports).flatMap((target) =>
    typeof target === "string" ? target : Object.values(target),
  );
  for (const file of [...targets, "THIRD_PARTY_NOTICES.md"]) await readFile(new URL(file, pkg));
  console.log("Package inputs verified: WASM built from the current source, plus notices");
}

// write.wasm comes from scripts/build_writer.py, which records its size and hash.
async function verifyWriter(packageMetadata) {
  if (
    !packageMetadata.files.includes("wasm/write.wasm") ||
    packageMetadata.exports["./wasm/write.wasm"] !== "./wasm/write.wasm" ||
    packageMetadata.exports["./write"]?.import !== "./dist/write.js"
  )
    throw Error("Package must export tapirscan/write and wasm/write.wasm");
  const record = JSON.parse(await readFile(new URL("wasm/write.json", pkg), "utf8"));
  const binary = await readFile(new URL("wasm/write.wasm", pkg));
  if (binary.byteLength !== record.bytes || sha256(binary) !== record.sha256)
    throw Error("write.wasm does not match write.json: rebuild it with scripts/build_writer.py");
  const { instance } = await WebAssembly.instantiate(binary, {});
  const { abiVersion } = JSON.parse(await readFile(new URL("config/writer.json", root), "utf8"));
  if (instance.exports.tw_abi_version() !== abiVersion || instance.exports.tw_has_augment() !== 1)
    throw Error(`write.wasm must be the ABI ${abiVersion} writer with augmentation`);
}

if (import.meta.url === pathToFileURL(await realpath(process.argv[1])).href) await verifyPackage();
