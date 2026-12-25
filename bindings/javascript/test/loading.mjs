import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { Scanner } from "../dist/index.js";
import { ean8, fixture } from "./fixtures.mjs";

const bytes = await readFile(new URL(import.meta.resolve("tapirscan/wasm/medium.wasm")));
const image = { data: new Uint8Array(100).fill(255), width: 10, height: 10, channels: 1 };

async function createAndDispose(wasmBaseUrl) {
  const scanner = await Scanner.create({ wasmBaseUrl });
  try {
    assert.deepEqual(scanner.inspect(image).values, []);
  } finally {
    scanner.dispose();
  }
}

test("stable exports resolve to a working scanner for each mode", async () => {
  for (const mode of ["low", "medium", "high", "very-high"]) {
    const scanner = await Scanner.create({
      mode,
      loadWasm: async () => {
        const data = await readFile(new URL(import.meta.resolve(`tapirscan/wasm/${mode}.wasm`)));
        return data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength);
      },
    });
    try {
      const result = scanner.inspect(image);
      assert.deepEqual(result.values, []);
      // The former fourth mode means High.
      assert.equal(result.mode, mode === "very-high" ? "high" : mode);
    } finally {
      scanner.dispose();
    }
  }
});

test("retail.wasm reads EAN and UPC as medium.wasm does and refuses other formats", async () => {
  const file = await readFile(new URL(import.meta.resolve("tapirscan/wasm/retail.wasm")));
  const loadWasm = async () => file.buffer.slice(file.byteOffset, file.byteOffset + file.length);
  const refusal = { name: "TypeError", message: /read only EAN13, EAN8, UPCA and UPCE/ };
  // RM4SCC is in the high half of the format mask, QRCode in the low one.
  for (const formats of [undefined, "1D", "RM4SCC", ["EAN13", "QRCode"]])
    await assert.rejects(Scanner.create({ loadWasm, formats }), refusal);
  for (const mode of ["low", "medium", "high"]) {
    for (const eanAddOnPolicy of ["ignore", "read"]) {
      const options = { mode, eanAddOnPolicy, formats: "retail" };
      const small = await Scanner.create({ ...options, loadWasm });
      const full = await Scanner.create(options);
      try {
        for (const photo of [fixture().image, ean8(), ean8(2, 20)]) {
          const { barcodes, undecoded } = full.inspect(photo);
          assert.ok(barcodes.length > 0);
          const found = small.inspect(photo);
          assert.deepEqual([found.barcodes, found.undecoded], [barcodes, undecoded]);
          const first = { stopAfterFirst: true };
          assert.deepEqual(small.scan(photo, first).barcodes, full.scan(photo, first).barcodes);
        }
        assert.throws(() => small.scan(image, { formats: "Code128" }), refusal);
      } finally {
        small.dispose();
        full.dispose();
      }
    }
  }
});

test("default loader shares concurrent and completed loads, with independent sessions", async (t) => {
  let calls = 0;
  t.mock.method(globalThis, "fetch", async () => {
    calls++;
    return new Response(bytes);
  });
  const options = { wasmBaseUrl: "https://cache.test/shared/" };
  const scanners = await Promise.all([Scanner.create(options), Scanner.create(options)]);
  try {
    assert.equal(calls, 1);
    scanners[0].dispose();
    assert.deepEqual(scanners[1].inspect(image).values, []);
    await createAndDispose(options.wasmBaseUrl);
    assert.equal(calls, 1);
    await createAndDispose("https://cache.test/other/");
    assert.equal(calls, 2);
  } finally {
    for (const scanner of scanners) scanner.dispose();
  }
});

test("failed HTTP and network loads can be retried", async (t) => {
  let calls = 0;
  t.mock.method(globalThis, "fetch", async () => {
    calls++;
    if (calls === 1) return new Response("unavailable", { status: 503 });
    if (calls === 2) throw new Error("offline");
    return new Response(bytes);
  });
  const wasmBaseUrl = "https://cache.test/retry/";
  await assert.rejects(Scanner.create({ wasmBaseUrl }), /503/);
  await assert.rejects(Scanner.create({ wasmBaseUrl }), /offline/);
  await createAndDispose(wasmBaseUrl);
  assert.equal(calls, 3);
});

test("cache retention is bounded across changing asset URLs", async (t) => {
  const urls = [];
  t.mock.method(globalThis, "fetch", async (url) => {
    urls.push(url.href);
    return new Response(bytes);
  });
  for (let i = 0; i < 5; i++) await createAndDispose(`https://cache.test/bounded/${i}/`);
  await createAndDispose("https://cache.test/bounded/4/");
  assert.equal(urls.length, 5);
  await createAndDispose("https://cache.test/bounded/0/");
  assert.equal(urls.length, 6);
  assert.equal(urls[0], urls[5]);
});

test("custom loaders retain control over repeated loads", async () => {
  let calls = 0;
  for (let i = 0; i < 2; i++) {
    const scanner = await Scanner.create({
      loadWasm: () => {
        calls++;
        return Promise.resolve(
          bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength),
        );
      },
    });
    scanner.dispose();
  }
  assert.equal(calls, 2);
});

test("a runtime without WebAssembly SIMD is reported before any WASM loads", async (t) => {
  const { wasmSupported } = await import("../dist/support.js");
  // Only tapirscan/support exports the checks, so they load nothing else.
  assert.equal("wasmSupported" in (await import("../dist/index.js")), false);
  assert.equal("browserSupported" in (await import("../dist/browser.js")), false);
  assert.equal(wasmSupported(), true);
  t.mock.method(WebAssembly, "validate", () => false);
  assert.equal(wasmSupported(), false);
  let loads = 0;
  await assert.rejects(
    Scanner.create({
      loadWasm: async () => {
        loads++;
        return bytes;
      },
    }),
    { name: "ScannerError", code: "unsupported" },
  );
  assert.equal(loads, 0);
});
