// tapirscan/write: encode, draw and synthesise, then read back with the scanner.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { inflateSync } from "node:zlib";
import { Scanner } from "../dist/index.js";
import { createWriter, toImageData } from "../dist/write.js";

const loadWasm = async (url) => {
  const b = await readFile(url);
  return b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength);
};

test("encodes, draws and reads back", async () => {
  const writer = await createWriter();
  assert.equal(await createWriter(), writer, "default writer is shared");
  const ean = writer.encode("EAN13", "400638133393");
  assert.equal(ean.text, "4006381333931");
  assert.equal(ean.kind, "linear");
  assert.equal(ean.modules.length, ean.gridWidth * ean.gridHeight);
  const qr = writer.encode("QRCode", "hello", { version: 2, ecc: 3 });
  assert.equal(qr.kind, "matrix");
  assert.equal(qr.gridWidth, 25);
  const kanji = new Uint8Array(80).map((_, i) => (i % 2 ? 0xfa : 0x93)); // "日" x 40 in Shift JIS
  assert.equal(writer.encode("QRCode", kanji, { ecc: 0 }).gridWidth, 37);
  assert.equal(writer.encode("QRCode", kanji, { ecc: 0, multibyte: true }).gridWidth, 33);
  const itf14 = writer.encode("ITF", "1234567890123", { variant: "ITF14" });
  assert.deepEqual([itf14.format, itf14.variant, itf14.text], ["ITF", "ITF14", "12345678901231"]);
  assert.equal(itf14.kind, "matrix", "bearer box");
  assert.equal(
    writer.encode("ITF", "1234567890123", { variant: "ITF14", bearer: 0 }).kind,
    "linear",
  );
  assert.equal(writer.encode("ITF", "12").variant, undefined);
  assert.equal(writer.encode("DotCode", "dots").kind, "dots");

  const svg = writer.svg("DataMatrix", "svg", { moduleSize: 3, foreground: "#123456" });
  assert.match(svg, /<svg[^>]*>/);
  assert.match(svg, /123456/);

  const formats = ["QRCode", "DataMatrix", "Code128", "EAN13", "PDF417"];
  const scanner = await Scanner.create({ mode: "medium", loadWasm, formats });
  try {
    for (const [format, data, options, text] of [
      ["QRCode", "https://example.com/tapir", {}],
      ["DataMatrix", "Tapirscan", {}],
      ["Code128", "ABC-123", {}],
      ["EAN13", "400638133393", {}],
      ["PDF417", "stacked", { columns: 3 }],
      ["QRCode", kanji, { multibyte: true }, "日".repeat(40)],
    ]) {
      for (const channels of [1, 4]) {
        const image = writer.image(format, data, { ...options, moduleSize: 3, channels });
        assert.equal(image.data.length, image.width * image.height * channels);
        const values = scanner.scan(image).values;
        const expected = text ?? (format === "EAN13" ? "4006381333931" : data);
        assert.deepEqual(values, [expected], `${format} ${channels}`);
      }
    }
  } finally {
    scanner.dispose?.();
  }
});

test("rejects bad input with the encoder's message", async () => {
  const writer = await createWriter();
  assert.throws(() => writer.encode("Nope", "x"), /unknown format/);
  assert.throws(() => writer.encode("EAN13", "12ab"), Error);
  const invalidOption = { name: "WriteError", code: "invalid_option" };
  assert.throws(() => writer.encode("Nope", "x"), invalidOption);
  assert.throws(() => writer.encode("EAN13", "12ab"), { code: "invalid_data" });
  assert.throws(() => writer.encode("QRCode", "x".repeat(8000)), { code: "data_too_long" });
  assert.throws(() => writer.encode("QRCode", "x", { version: "3" }), invalidOption);
  assert.throws(() => writer.encode("QRCode", "x", { gs1: 1 }), invalidOption);
  assert.throws(() => writer.encode("QRCode", 5), invalidOption);
  assert.throws(() => writer.image("QRCode", "x", { foreground: "red" }), invalidOption);
  assert.throws(() => writer.encode("EAN13", "1", { addOn: "1\nx=2" }), invalidOption);
  assert.throws(() => writer.encode("QRCode", "x", { readerInit: true }), /`readerInit`/);
  const bad = "(01)09501101530004";
  assert.ok(writer.encode("QRCode", bad, { gs1: true }));
  assert.throws(() => writer.encode("QRCode", bad, { gs1: true, gs1Strict: true }), /check digit/);
  assert.throws(() => writer.encode("QRCode", "x", { gs1Strict: true }), /`gs1Strict`/);
  // Misspelt options and values are errors rather than silently ignored.
  assert.throws(() => writer.encode("QRCode", "x", { verison: 3 }), /unknown option: verison/);
  assert.throws(() => writer.encode("QRCode", "x", { moduleSize: 3 }), /unknown option/);
  assert.throws(() => writer.image("QRCode", "x", { channels: 3 }), /channels must be 1 or 4/);
  assert.throws(() => writer.svg("QRCode", "x", { channels: 4 }), /unknown option: channels/);
  const scene = { width: 100, height: 100, codes: [] };
  assert.throws(() => writer.scene({ ...scene, colour: true }), /unknown scene option/);
  assert.throws(() => writer.scene({ ...scene, color: 1 }), /`color` must be a boolean/);
  assert.throws(() => writer.scene({ ...scene, decoys: 1.9 }), invalidOption);
  assert.throws(() => writer.scene({ ...scene, effects: { blurr: 1 } }), /unknown effect/);
  const code = { format: "Code128", data: "A", modulPx: 2 };
  assert.throws(() => writer.scene({ ...scene, codes: [code] }), /unknown code option: modulPx/);
  assert.throws(
    () => writer.scene({ ...scene, background: { type: "solid", color: "ffffff80" } }),
    /opaque/,
  );
  assert.throws(
    () => writer.scene({ ...scene, background: { type: "solid", colour: "ffffff" } }),
    /unknown background option: colour/,
  );
});

test("scenes are deterministic and carry ground truth", async () => {
  const writer = await createWriter();
  const options = {
    width: 640,
    height: 480,
    seed: 11,
    background: { type: "clutter" },
    effects: { noise: 2, blur: 0.4, jpegQuality: 80 },
    codes: [
      { format: "QRCode", data: "scene", at: [180, 240], modulePx: 4, rotate: 15 },
      { format: "EAN13", data: "400638133393", at: [470, 240], modulePx: 2, tilt: [10, 0] },
    ],
  };
  const a = writer.scene(options);
  const b = writer.scene(options);
  assert.deepEqual(a.image.data, b.image.data);
  assert.equal(a.image.channels, 1);
  assert.deepEqual(
    a.codes.map((c) => [c.format, c.text]),
    [
      ["QRCode", "scene"],
      ["EAN13", "4006381333931"],
    ],
  );
  assert.equal(a.codes[0].corners.length, 4);
  assert.ok(a.codes[0].modulePx > 3 && a.codes[0].modulePx <= 4.01);
  for (const c of a.codes) {
    assert.ok(c.margin > 0 && c.margin <= c.marginP5, JSON.stringify(c));
    assert.equal(c.errors, 0);
    assert.ok(c.contrast > 100);
  }

  const scanner = await Scanner.create({ mode: "medium", loadWasm });
  try {
    const values = [...scanner.scan(a.image).values].sort();
    assert.deepEqual(values, ["4006381333931", "scene"]);
  } finally {
    scanner.dispose?.();
  }

  const bg = { width: 4, height: 4, channels: 1, data: new Uint8Array(16).fill(90) };
  const colour = writer.scene({
    width: 200,
    height: 200,
    color: true,
    background: { type: "image", image: bg },
    codes: [{ format: "Aztec", data: "colour" }],
  });
  assert.equal(colour.image.channels, 4);
  assert.equal(colour.image.data.length, 200 * 200 * 4);
  assert.deepEqual(colour.decoys, []);

  const bottle = writer.scene({
    width: 500,
    height: 400,
    seed: 3,
    decoys: 3,
    codes: [
      { format: "QRCode", data: "bottle", at: [250, 200], modulePx: 5, curve: 50, shine: 0.4 },
    ],
  });
  assert.equal(bottle.decoys.length, 3);
  assert.equal(bottle.decoys[0].length, 4);
  const reader = await Scanner.create({ mode: "medium", loadWasm });
  try {
    assert.deepEqual(reader.scan(bottle.image).values, ["bottle"]);
  } finally {
    reader.dispose?.();
  }
});

/** Decode an 8-bit gray or RGBA PNG with node:zlib (test helper). */
function decodePng(file) {
  const view = new DataView(file.buffer, file.byteOffset, file.byteLength);
  let pos = 8;
  let width = 0;
  let height = 0;
  let channels = 0;
  const idat = [];
  while (pos < file.length) {
    const len = view.getUint32(pos);
    const type = String.fromCharCode(...file.subarray(pos + 4, pos + 8));
    const body = file.subarray(pos + 8, pos + 8 + len);
    if (type === "IHDR") {
      width = view.getUint32(pos + 8);
      height = view.getUint32(pos + 12);
      channels = body[9] === 6 ? 4 : 1;
    } else if (type === "IDAT") idat.push(body);
    pos += 12 + len;
  }
  const raw = inflateSync(Buffer.concat(idat));
  const stride = width * channels;
  const out = new Uint8Array(stride * height);
  for (let y = 0; y < height; y++) {
    const kind = raw[y * (stride + 1)];
    for (let i = 0; i < stride; i++) {
      const a = i >= channels ? out[y * stride + i - channels] : 0;
      const b = y > 0 ? out[(y - 1) * stride + i] : 0;
      const c = y > 0 && i >= channels ? out[(y - 1) * stride + i - channels] : 0;
      const p = a + b - c;
      const [pa, pb, pc] = [Math.abs(p - a), Math.abs(p - b), Math.abs(p - c)];
      const pred = [0, a, b, (a + b) >> 1, pa <= pb && pa <= pc ? a : pb <= pc ? b : c][kind];
      out[y * stride + i] = (raw[y * (stride + 1) + 1 + i] + pred) & 255;
    }
  }
  return { width, height, channels, data: out };
}

test("rotates, writes PNG and converts for canvas", async () => {
  const writer = await createWriter();
  const scanner = await Scanner.create({ mode: "medium", loadWasm });
  try {
    for (const rotate of [0, 30, 90, -45]) {
      const image = writer.image("QRCode", "rotated", { moduleSize: 3, rotate, channels: 4 });
      assert.deepEqual(scanner.scan(image).values, ["rotated"], `rotate ${rotate}`);
      const png = writer.png(image);
      assert.deepEqual(decodePng(png), image);
    }
  } finally {
    scanner.dispose?.();
  }
  const upright = writer.image("EAN13", "400638133393");
  const turned = writer.image("EAN13", "400638133393", { rotate: 90 });
  assert.deepEqual([turned.width, turned.height], [upright.height, upright.width]);
  assert.deepEqual(decodePng(writer.png(upright)), upright);
  assert.match(writer.svg("QRCode", "x", { rotate: 20 }), /rotate\(20\)/);

  globalThis.ImageData ??= class {
    constructor(data, width, height) {
      Object.assign(this, { data, width, height });
    }
  };
  const id = toImageData(upright);
  assert.equal(id.data.length, upright.width * upright.height * 4);
  assert.deepEqual([...id.data.subarray(0, 4)], [255, 255, 255, 255]);
});

test("draws a code onto a photo and leaves the rest unchanged", async () => {
  const writer = await createWriter();
  const [width, height] = [320, 240];
  const data = new Uint8ClampedArray(width * height * 4).map((_, i) =>
    i % 4 === 3 ? 255 : (i * 37) % 251,
  );
  globalThis.ImageData ??= class {
    constructor(data, width, height) {
      Object.assign(this, { data, width, height });
    }
  };
  const photo = new ImageData(data, width, height);
  const { image, codes } = writer.scene({
    width,
    height,
    color: true,
    background: { type: "image", image: photo },
    codes: [{ format: "QRCode", data: "pasted", at: [100, 120], modulePx: 3, rotate: 25 }],
  });
  const xs = codes[0].corners.map((p) => p[0]);
  const right = Math.ceil(Math.max(...xs)) + 20; // past the label
  for (let y = 0; y < height; y++)
    for (let x = right; x < width; x++)
      for (let k = 0; k < 4; k++) {
        const i = (y * width + x) * 4 + k;
        if (image.data[i] !== data[i]) assert.fail(`pixel ${x},${y} changed`);
      }
  const scanner = await Scanner.create({ mode: "medium", loadWasm });
  try {
    assert.deepEqual(scanner.scan(image).values, ["pasted"]);
  } finally {
    scanner.dispose?.();
  }
});
