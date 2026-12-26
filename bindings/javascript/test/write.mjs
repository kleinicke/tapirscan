// tapirscan/write: encode, draw and synthesise, then read back with the scanner.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import { inflateSync } from "node:zlib";
import { Scanner } from "../dist/index.js";
import { createWriter, flatten, toImageData } from "../dist/write.js";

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
  const qr = writer.encode("QRCode", "hello", { version: 2, ecc: "H" });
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
        // Without `channels`, a color that isn't gray makes the image RGBA.
        const foreground = channels === 4 ? "000040" : "000000";
        const image = writer.image(format, data, { ...options, moduleSize: 3, foreground });
        assert.equal(image.channels, channels);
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

test("non-ASCII text gets ECI 26, Code 128 Latin-1, and bytes stay as given", async () => {
  const writer = await createWriter();
  const utf8 = new TextEncoder();
  const formats = ["QRCode", "DataMatrix", "PDF417", "Aztec"];
  for (const format of formats) {
    const text = writer.encode(format, "café").modules;
    assert.deepEqual(text, writer.encode(format, utf8.encode("café"), { eci: 26 }).modules);
    assert.notDeepEqual(text, writer.encode(format, utf8.encode("café")).modules);
    assert.deepEqual(
      writer.encode(format, "cafe").modules,
      writer.encode(format, utf8.encode("cafe")).modules,
    );
  }
  const latin = writer.encode("Code128", "café");
  assert.equal(latin.text, "café");
  assert.deepEqual(
    latin.modules,
    writer.encode("Code128", new Uint8Array([99, 97, 102, 0xe9])).modules,
  );
  assert.throws(
    () => writer.encode("Code128", "5 €"),
    (e) => e.code === "invalid_data" && /ISO 8859-1/.test(e.message),
  );

  const scanner = await Scanner.create({
    mode: "medium",
    loadWasm,
    formats: [...formats, "Code128"],
  });
  try {
    for (const format of formats) {
      const image = writer.image(format, "Zoë €5 日本", { moduleSize: 4 });
      assert.deepEqual(scanner.scan(image).values, ["Zoë €5 日本"], format);
    }
    const image = writer.image("Code128", "café ñ", { moduleSize: 3 });
    assert.deepEqual(scanner.scan(image).values, ["café ñ"]);
  } finally {
    scanner.dispose?.();
  }
});

test("rejects bad input with the encoder's message", async () => {
  const writer = await createWriter();
  assert.throws(() => writer.encode("Nope", "x"), /unknown format/);
  const invalidOption = { name: "WriteError", code: "invalid_option" };
  assert.throws(() => writer.encode("Nope", "x"), invalidOption);
  assert.throws(() => writer.encode("EAN13", "12ab"), {
    name: "WriteError",
    code: "invalid_data",
    message: /\S/,
  });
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
  assert.throws(() => writer.encode("QRCode", "x", { ecc: "3" }), /must be L, M, Q or H/);
  assert.throws(() => writer.encode("PDF417", "x", { ecc: "H" }), /for QR Code/);
  assert.throws(() => writer.encode("QRCode", "x", { verison: 3 }), /unknown option: verison/);
  assert.throws(() => writer.encode("QRCode", "x", { moduleSize: 3 }), /unknown option/);
  assert.throws(() => writer.image("QRCode", "x", { channels: 3 }), /channels must be 1 or 4/);
  assert.throws(() => writer.svg("QRCode", "x", { channels: 4 }), /unknown option: channels/);
  const scene = { width: 100, height: 100, codes: [] };
  assert.throws(() => writer.scene({ ...scene, color: true }), /unknown scene option/);
  assert.throws(() => writer.scene({ ...scene, channels: 3 }), /channels must be 1 or 4/);
  assert.throws(() => writer.scene({ ...scene, decoys: 1.9 }), invalidOption);
  assert.throws(() => writer.scene({ ...scene, effects: { blurr: 1 } }), /unknown effect/);
  const code = { format: "Code128", data: "A", modulPx: 2 };
  assert.throws(() => writer.scene({ ...scene, codes: [code] }), /unknown code option: modulPx/);
  assert.throws(
    () => writer.scene({ ...scene, background: { type: "solid", color: "ffffff80" } }),
    /channels/,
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
      { format: "QRCode", data: "scene", at: [180, 240], moduleSize: 4, rotate: 15 },
      { format: "EAN13", data: "400638133393", at: [470, 240], moduleSize: 2, tilt: [10, 0] },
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
  assert.ok(a.codes[0].moduleSize > 3 && a.codes[0].moduleSize <= 4.01);
  for (const c of a.codes) {
    assert.ok(c.margin > 0 && c.margin <= c.marginP5, JSON.stringify(c));
    assert.equal(c.errors, 0);
    assert.ok(c.contrast > 100);
    assert.equal(c.visible, 1);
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
    channels: 4,
    background: { type: "image", image: bg },
    codes: [{ format: "Aztec", data: "colour", at: [100, 100] }],
  });
  assert.equal(colour.image.channels, 4);
  assert.equal(colour.image.data.length, 200 * 200 * 4);
  assert.deepEqual(colour.decoys, []);

  const clear = writer.scene({
    width: 200,
    height: 200,
    channels: 4,
    background: { type: "transparent" },
    codes: [{ format: "Aztec", data: "clear", at: [100, 100] }],
  });
  assert.equal(clear.image.channels, 4);
  const alpha = clear.image.data.filter((_, i) => i % 4 === 3);
  assert.equal(alpha[0], 0);
  assert.ok(alpha.includes(255));

  const bottle = writer.scene({
    width: 500,
    height: 400,
    seed: 3,
    decoys: 3,
    codes: [
      {
        format: "QRCode",
        data: "bottle",
        at: [250, 200],
        moduleSize: 5,
        curve: 50,
        specular: { strength: 0.4, position: 0.2, width: 0.3 },
      },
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
    channels: 4,
    background: { type: "image", image: photo },
    codes: [{ format: "QRCode", data: "pasted", at: [100, 120], moduleSize: 3, rotate: 25 }],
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

test("rejects scene options outside their range", async () => {
  const writer = await createWriter();
  const render = (options = {}, extra = {}) =>
    writer.scene({
      width: 400,
      height: 400,
      ...extra,
      codes: [{ format: "QRCode", data: "range", at: [200, 200], ...options }],
    });
  for (const [options, message] of [
    [{ damage: 5 }, /`damage` must be between 0 and 1, got 5/],
    [{ damage: -1 }, /`damage`/],
    [{ curve: 170 }, /`curve` must be between 0 and 80/],
    [{ warp: -2 }, /`warp`/],
    [{ distance: -1 }, /`distance`/],
    [{ moduleSize: 0 }, /`moduleSize`/],
    [{ printGrowth: 3 }, /`printGrowth`/],
    [{ tilt: [90, 0] }, /`tilt`/],
    [{ occluders: [{ kind: "sticker", at: [9, 0] }] }, /`occluder at`/],
    [{ specular: { strength: 2, position: 0, width: 0.3 } }, /`specular strength`/],
    [{ specular: 0.5 }, /`specular`/],
    [{ sideShade: 2 }, /`sideShade`/],
    [{ samples: 0 }, /`samples`/],
    [{ damageMix: [0, 0, 0, 0, 0, 0] }, /`damageMix`/],
    [{ halftoneAngles: [1, 2, 3] }, /`halftoneAngles`/],
    [{ grain: 2 }, /`grain`/],
    [{ grain: 0.5, background: "transparent" }, /`grain`/],
    [{ roughEdges: -0.1 }, /`roughEdges`/],
    [{ fade: 2 }, /`fade`/],
    [{ bottle: "285a32" }, /`bottle`/],
    [{ barHeight: 0 }, /`barHeight`/],
  ])
    assert.throws(() => render(options), { code: "invalid_option", message });
  for (const [effects, message] of [
    [{ blur: -3 }, /`blur`/],
    [{ saltPepper: 5 }, /`saltPepper`/],
    [{ jpegQuality: 200 }, /`jpegQuality` must be between 0 and 100/],
    [{ downsample: 0.5 }, /`downsample`/],
  ])
    assert.throws(() => render({}, { effects }), { code: "invalid_option", message });
  assert.throws(() => render({}, { effects: { noise: NaN } }), { code: "invalid_option" });
  assert.throws(() => render({}, { randomEffects: 2 }), /unknown scene option: randomEffects/);
  assert.throws(() => render({}, { decoys: 256 }), /`decoys` must be between 0 and 255/);
  assert.notDeepEqual(
    render({}, { effects: { jpegQuality: 100 } }).image.data,
    render().image.data,
  );
});

test("reports the outline and the covered share", async () => {
  const writer = await createWriter();
  const render = (options) =>
    writer.scene({
      width: 500,
      height: 300,
      seed: 5,
      codes: [
        {
          format: "EAN13",
          data: "400638133393",
          at: [250, 150],
          moduleSize: 3,
          barHeight: 60,
          ...options,
        },
      ],
    }).codes[0];
  const clean = render({ curve: 60 });
  assert.equal(clean.covered, 0);
  assert.equal(clean.outline.length, 64);
  [0, 16, 32, 48].forEach((point, corner) =>
    assert.deepEqual(clean.outline[point], clean.corners[corner]),
  );
  // The top edge of a curved label bends away from the straight corner line.
  const [a, b] = clean.corners;
  assert.ok(Math.abs(clean.outline[8][1] - (a[1] + b[1]) / 2) > 2, `${clean.outline[8]}`);
  const finger = render({
    occluders: [{ kind: "finger", at: [0.5, 0.5], size: 2 }],
  });
  assert.ok(finger.covered > 0.02, `${finger.covered}`);
});

test("passes distortion, damage and effect options through and flattens", async () => {
  const writer = await createWriter();
  const base = { format: "QRCode", data: "worn", at: [200, 150], moduleSize: 5 };
  const render = (code = {}, effects = {}) =>
    writer.scene({
      width: 400,
      height: 300,
      seed: 7,
      channels: 4,
      background: { type: "solid", color: "808080" },
      effects,
      codes: [{ ...base, ...code }],
    });
  const plain = render().image.data;
  // Each option on its own changes the picture.
  for (const code of [
    { distance: 1.2, tilt: [30, 0] },
    { crumple: 1.5 },
    { screen: 0.4 },
    { curve: 40 },
    { damage: 0.1 },
    { damage: 0.1, damageKind: "dropout" },
    { occluders: [{ kind: "dirt", at: [0.4, 0.5], size: 2 }] },
    { occluders: [{ kind: "sticker", at: [0.5, 0.5] }] },
    { specular: { strength: 0.6, position: 0.3, width: 0.3 }, curve: 30 },
    { sideShade: 0.8, curve: 40 },
    { bottle: { color: "285a32", cap: "ff0000", top: 1 }, curve: 40 },
    { halftone: 0.5, halftoneAngles: [20, 70, 5, 40] },
    { damage: 0.1, damageMix: [1, 0, 0, 0, 0, 0] },
    { samples: 1 },
    { seed: 99, damage: 0.1 },
    { grain: 0.6 },
    { roughEdges: 0.6 },
    { fade: 0.6 },
    { halftone: 0.5 },
  ])
    assert.notDeepEqual(render(code).image.data, plain, JSON.stringify(code));
  assert.notDeepEqual(
    render({ curve: 40, bottle: "#285a32" }).image.data,
    render({ curve: 40 }).image.data,
  );
  for (const effects of [
    { chromatic: 3 },
    { warmth: 0.8 },
    { tint: -0.6 },
    { gradientAngle: 90, gradient: 0.3 },
    { shadowAngle: 45, shadow: 0.4 },
  ])
    assert.notDeepEqual(render({}, effects).image.data, plain, JSON.stringify(effects));
  for (const damageKind of [
    "mixed",
    "scratches",
    "scuffs",
    "voids",
    "blots",
    "dropout",
    "tears",
    "cells",
  ])
    render({ damage: 0.05, damageKind });
  for (const kind of ["sticker", "tape", "finger", "dirt"])
    render({ occluders: [{ kind, at: [0.5, 0.5] }] });
  const cut = writer.scene({
    width: 200,
    height: 200,
    codes: [{ ...base, at: [10, 100] }],
  });
  assert.ok(cut.codes[0].visible > 0 && cut.codes[0].visible < 1, `${cut.codes[0].visible}`);

  assert.throws(() => render({ damageKind: "scratch" }), /unknown damage_kind: scratch/);
  assert.throws(() => render({ occluderKind: "thumb" }), /unknown code option: occluderKind$/);
  assert.throws(() => render({ occluders: 1 }), /must be a list/);
  assert.throws(() => render({ random: 1 }), /unknown code option: random$/);
  assert.throws(() => render({ curve: "auto" }), { code: "invalid_option" });
  assert.throws(() => render({ occluderAt: [0, 0] }), /unknown code option: occluderAt$/);
  assert.throws(() => render({ shine: 0.5 }), /unknown code option: shine$/);
  assert.throws(() => render({ bottle: "285a3280" }), /opaque/);
  assert.throws(() => render({ screen: "1" }), { code: "invalid_option" });

  const rgba = {
    width: 3,
    height: 1,
    channels: 4,
    data: new Uint8Array([0, 0, 0, 0, 10, 20, 30, 255, 0, 100, 200, 128]),
  };
  assert.deepEqual(
    [...flatten(rgba).data],
    [255, 255, 255, 255, 10, 20, 30, 255, 127, 177, 227, 255],
  );
  assert.deepEqual([...flatten(rgba, "#102030").data.subarray(0, 4)], [16, 32, 48, 255]);
  assert.equal(rgba.data[3], 0, "the input is not modified");
  const gray = writer.image("QRCode", "x");
  assert.equal(flatten(gray), gray);
  assert.throws(() => flatten(rgba, "ffffff80"), /opaque/);

  const clear = writer.scene({
    width: 200,
    height: 200,
    channels: 4,
    background: { type: "transparent" },
    codes: [{ format: "QRCode", data: "clear", at: [100, 100], moduleSize: 5 }],
  });
  const scanner = await Scanner.create({ mode: "medium", loadWasm });
  try {
    assert.deepEqual(scanner.scan(flatten(clear.image)).values, ["clear"]);
  } finally {
    scanner.dispose?.();
  }
});

test("draws to an exact size", async () => {
  const writer = await createWriter();
  const size = (format, data, options) => {
    const { width, height } = writer.image(format, data, options);
    return [width, height];
  };
  assert.deepEqual(size("EAN13", "400638133393", { width: 1000, height: 100 }), [1000, 100]);
  assert.equal(size("EAN13", "400638133393", { width: 400 })[0], 400);
  assert.equal(size("EAN13", "400638133393", { height: 100 })[1], 100);
  assert.deepEqual(size("QRCode", "hello", { width: 100, height: 1000 }), [100, 1000]);
  const long = "ABCDEFGHIJKL";
  assert.throws(() => writer.image("Code128", long, { width: 100, height: 1000 }), {
    code: "invalid_option",
    message: /module/,
  });
  assert.deepEqual(size("Code128", long, { width: 100, height: 1000, rotate: 90 }), [100, 1000]);
  assert.throws(() => writer.image("EAN13", "400638133393", { width: 400, moduleSize: 2 }), {
    code: "invalid_option",
    message: /module_size/,
  });
  assert.throws(() => writer.image("EAN13", "400638133393", { snap: true }), /snap/);
  assert.throws(() => writer.image("EAN13", "400638133393", { moduleSize: 0 }), /module_size/);
  assert.throws(() => writer.image("EAN13", "400638133393", { snap: 1 }), /snap/);
  assert.match(writer.svg("QRCode", "hello", { width: 300, height: 300 }), /width="300"/);
});

test("prints text and guard bars", async () => {
  const writer = await createWriter();
  const ean = writer.encode("EAN13", "400638133393");
  assert.equal(ean.printed, "4 006381 333931");
  assert.equal(writer.encode("QRCode", "x").printed, "");
  const gs1 = writer.encode("Code128", "(01)09501101530003", { gs1: true });
  assert.equal(gs1.printed, "(01)09501101530003");
  assert.equal(gs1.text, "0109501101530003");

  const size = (options) => {
    const { width, height } = writer.image("EAN13", "400638133393", { moduleSize: 2, ...options });
    return [width, height];
  };
  assert.deepEqual(size({ guardBars: false }), [226, 138]);
  assert.deepEqual(size({ humanReadable: true }), [226, 158]);
  assert.deepEqual(size({}), [226, 148]);
  // False is not the same as unset (on): text without longer guards.
  const flat = writer.image("EAN13", "400638133393", { humanReadable: true, guardBars: false });
  const long = writer.image("EAN13", "400638133393", { humanReadable: true });
  assert.notDeepEqual(flat.data, long.data);

  const star = writer.svg("Code39", "AB", { humanReadable: true });
  const stars = writer.svg("Code39", "AB", { humanReadable: true, asterisks: true });
  assert.ok(stars.length > star.length);
  assert.throws(() => writer.svg("EAN13", "400638133393", { humanReadable: 1 }), /humanReadable/);
  assert.throws(() => writer.svg("EAN13", "400638133393", { guardBars: "no" }), /guardBars/);

  const formats = ["EAN13", "UPCA", "Code39", "ITF"];
  const scanner = await Scanner.create({ mode: "medium", loadWasm, formats });
  try {
    for (const [format, data, options] of [
      ["EAN13", "400638133393", {}],
      ["UPCA", "03600029145", {}],
      ["Code39", "AB-12", { asterisks: true }],
      ["ITF", "1234567890123", { variant: "ITF14" }],
    ]) {
      const image = writer.image(format, data, { ...options, moduleSize: 3, humanReadable: true });
      const { text } = writer.encode(format, data, { variant: options.variant });
      assert.deepEqual(scanner.scan(image).values, [text], format);
    }
    const scene = writer.scene({
      width: 500,
      height: 300,
      codes: [
        {
          format: "EAN13",
          data: "400638133393",
          at: [250, 150],
          humanReadable: true,
          guardBars: true,
        },
      ],
    });
    assert.equal(scene.codes[0].printed, "4 006381 333931");
    assert.deepEqual(scanner.scan(scene.image).values, ["4006381333931"]);
  } finally {
    scanner.dispose?.();
  }
});

test("glare is one spot at its position and codes keep their own seed", async () => {
  const writer = await createWriter();
  const code = { format: "QRCode", data: "spot", at: [100, 100], moduleSize: 4 };
  const render = (effects, codes = [code]) =>
    writer.scene({
      width: 200,
      height: 200,
      channels: 4,
      background: { type: "solid", color: "808080" },
      seed: 4,
      effects,
      codes,
    }).image.data;
  const luma = (data, x, y) => data[(y * 200 + x) * 4];
  const glare = render({ glare: { strength: 1, x: 0.9, y: 0.1, radius: 0.1 } });
  assert.ok(luma(glare, 180, 20) > 240, "centre of the spot is white");
  assert.ok(luma(glare, 20, 180) < 200, "far corner is untouched");
  assert.throws(() => render({ glare: 0.5 }), /glare/);
  // The same code gets the same damage whatever is placed before it.
  const damaged = { ...code, at: [150, 150], damage: 0.2 };
  const alone = render({}, [damaged]);
  const second = render({}, [
    { format: "Aztec", data: "first", at: [40, 40], moduleSize: 3 },
    damaged,
  ]);
  let same = 0;
  for (let y = 110; y < 190; y++)
    for (let x = 110; x < 190; x++) same += luma(alone, x, y) === luma(second, x, y) ? 1 : 0;
  assert.equal(same, 80 * 80);
});

test("randomScene draws an exact scene that scene() renders", async () => {
  const writer = await createWriter();
  const spec = {
    width: 500,
    height: 400,
    seed: 18446744073709551615n,
    random: 0.8,
    background: { type: "texture", color: "e0e0e0" },
    effects: { noise: [1, 3], blur: 0.5 },
    codes: [
      { format: "QRCode", data: "random one", moduleSize: 3, curve: [10, 20], warp: 0 },
      { format: "Code128", data: "RANDOM2", moduleSize: 2, at: [300, 300], random: 0 },
      { format: "Aztec", data: "bottle", moduleSize: 3, bottle: "285a32", curve: 30 },
    ],
  };
  const a = writer.randomScene(spec);
  assert.deepEqual(a, writer.randomScene(spec), "same spec, same scene");
  assert.equal(a.seed, "18446744073709551615", "seeds stay exact beyond 2^53");
  assert.equal(writer.randomScene({ ...spec, seed: "18446744073709551615" }).seed, a.seed);
  assert.notDeepEqual(writer.randomScene({ ...spec, seed: 1 }), a);
  assert.deepEqual(a.codes[1].at, [300, 300]);
  assert.equal(a.codes[1].tilt[0], 0, "random 0 draws nothing");
  assert.equal(a.codes[0].warp, 0);
  assert.ok(a.codes[0].curve >= 10 && a.codes[0].curve <= 20, `${a.codes[0].curve}`);
  assert.ok(a.effects.noise >= 1 && a.effects.noise <= 3 && a.effects.blur === 0.5);
  assert.equal(typeof a.codes[0].seed, "string");
  assert.equal(a.codes[2].bottle.color, "285a32");
  for (const c of a.codes)
    assert.ok(Array.isArray(c.at) && !("random" in c) && !("offCanvas" in c));
  assert.deepEqual(a.background, spec.background);

  // The drawn scene is exact: rendering it twice, or after storing it as JSON, gives one image.
  const image = writer.scene(a).image;
  assert.deepEqual(writer.scene(a).image.data, image.data);
  assert.deepEqual(writer.scene(JSON.parse(JSON.stringify(a))).image.data, image.data);
  // Editing one value changes only what it controls.
  const moved = structuredClone(a);
  moved.codes[1].at = [320, 300];
  assert.notDeepEqual(writer.scene(moved).image.data, image.data);

  // Reordering or inserting codes keeps the others' textures and options.
  const swapped = writer.randomScene({ ...spec, codes: [...spec.codes].reverse() });
  assert.deepEqual(swapped.codes.map((c) => c.seed).sort(), a.codes.map((c) => c.seed).sort());
  const text = (c) => c.data;
  const same = (code) => a.codes.find((c) => text(c) === text(code)).seed;
  for (const code of swapped.codes) assert.equal(code.seed, same(code));

  // A bigint seed works in exact scenes too; invalid ones are errors.
  const exact = { width: 100, height: 100, codes: [] };
  writer.scene({ ...exact, seed: 2n ** 64n - 1n });
  for (const seed of [-1, 1.5, 2 ** 53, 2n ** 64n, "1e3", "-4", "", Number.NaN])
    assert.throws(() => writer.scene({ ...exact, seed }), { code: "invalid_option" }, String(seed));

  // Bad ranges and misplaced options are errors, not silent.
  const one = (code, extra = {}) =>
    writer.randomScene({
      width: 300,
      height: 200,
      ...extra,
      codes: [{ format: "QRCode", data: "x", moduleSize: 3, ...code }],
    });
  assert.throws(() => one({ warp: [2, 1] }), /warp/);
  assert.throws(() => one({ random: 2 }), /random/);
  assert.throws(() => one({ curve: "much" }), { code: "invalid_option" });
  assert.throws(() => one({ tilt: [1] }), /tilt/);
  assert.throws(() => one({}, { randomEffects: 2 }), /random_effects|randomEffects/);
  assert.throws(() => one({ modulePx: 2 }), /unknown code option: modulePx/);
  assert.throws(() => one({ occluders: [{ kind: "tape", at: [0.5, 0.5] }], seed: -1 }), /seed/);
  assert.equal(one({ occluders: [{ kind: "tape", at: [0.5, 0.5] }] }).codes[0].occluders.length, 1);
  const crowded = one({ occluders: [3, 3], occluderKind: "sticker" }).codes[0].occluders;
  assert.ok(crowded.length >= 3 && crowded.every((o) => o.kind === "sticker"));

  // The drawn scene still reads.
  const scanner = await Scanner.create({ mode: "medium", loadWasm });
  try {
    const clean = writer.randomScene({
      width: 400,
      height: 300,
      seed: 5,
      random: 0,
      randomEffects: 0,
      codes: [{ format: "QRCode", data: "drawn", moduleSize: 4 }],
    });
    assert.deepEqual(scanner.scan(writer.scene(clean).image).values, ["drawn"]);
  } finally {
    scanner.dispose?.();
  }
});

test("physical size, padding and RGBA colors match the Python binding", async () => {
  const writer = await createWriter();
  const image = (options) => writer.image("QRCode", "PARITY", options);
  const px = image({ moduleSize: 5 });
  const mm = image({ moduleMm: 0.5, dpi: 254 });
  assert.deepEqual(mm, { ...px, dpi: 254 });
  assert.equal(writer.png(mm).length, writer.png(px).length + 21, "with the size of a pixel");
  const padded = image({ moduleSize: 5, padding: [3, 5, 7, 11] });
  assert.deepEqual([padded.width, padded.height], [px.width + 8, px.height + 18]);
  assert.equal(image({ moduleSize: 5, padding: 4 }).width, px.width + 8);
  const fitted = image({ width: 300, height: 200, padding: 10 });
  assert.deepEqual([fitted.width, fitted.height], [300, 200]);
  for (const bad of [
    { moduleMm: 0.5 },
    { dpi: 300 },
    { moduleMm: 0.5, dpi: 300, moduleSize: 2 },
    { moduleMm: 0.5, dpi: 300, width: 100 },
    { padding: [1, 2, 3] },
    { width: 20, padding: 10 },
  ])
    assert.throws(() => image(bad), { code: "invalid_option" }, JSON.stringify(bad));
  const doc = writer.svg("QRCode", "PARITY", { moduleMm: 0.5, dpi: 254, padding: 5 });
  assert.match(doc, /width="[\d.]+mm"/);
  assert.match(doc, /translate\(5 5\)/);

  const inked = image({
    moduleSize: 4,
    channels: 4,
    foreground: "c8000080",
    background: "0000c8",
  });
  const colors = new Set();
  for (let i = 0; i < inked.data.length; i += 4) colors.add(inked.data.subarray(i, i + 4).join());
  assert.ok(colors.has("0,0,200,255"));
  assert.ok(colors.has("100,0,100,255"));
  const solid = { type: "solid", color: "14783c80" };
  assert.throws(
    () =>
      writer.scene({
        width: 64,
        height: 64,
        background: solid,
        codes: [{ format: "QRCode", data: "x", at: [32, 32] }],
      }),
    /channels/,
  );

  const digest = (data) => createHash("sha256").update(data).digest("hex").slice(0, 16);
  assert.deepEqual(
    {
      rgba_padded: digest(
        image({
          moduleSize: 4,
          channels: 4,
          padding: [2, 3, 4, 5],
          foreground: "c8141480",
          background: "0a0ac8",
        }).data,
      ),
      physical: digest(image({ moduleMm: 0.25, dpi: 300 }).data),
      svg: digest(writer.svg("QRCode", "PARITY", { moduleMm: 0.5, dpi: 254, padding: 5 })),
      scene_rgba: digest(
        writer.scene({
          width: 120,
          height: 120,
          seed: 3,
          channels: 4,
          background: solid,
          codes: [
            {
              format: "QRCode",
              data: "PARITY",
              at: [60, 60],
              moduleSize: 3,
              foreground: "c8141480",
              background: "f0f078c8",
            },
          ],
        }).image.data,
      ),
    },
    {
      rgba_padded: "999f4f0b45f02cf6",
      physical: "0fe9c780d1949b37",
      svg: "a833310d082f929c",
      scene_rgba: "83d7fed8dc8edb7b",
    },
  );
});

const LONG_URL = "https://example.com/tapirscan/styled/qr/codes?with=a-long-payload";
const logoImage = (side = 16) => ({
  width: side,
  height: side,
  data: new Uint8Array(side * side * 4).map((_, i) => [20, 120, 190, 255][i % 4]),
});

test("styled QR Codes: shapes, eye color and logo in SVG and pixels", async () => {
  const writer = await createWriter();
  const plain = writer.svg("QRCode", "styled");
  assert.doesNotMatch(plain, / A|<image/);
  const rounded = writer.svg("QRCode", "styled", { moduleShape: "rounded" });
  assert.match(rounded, /A0\.5 0\.5/, "rounded corners are arcs");
  const dots = writer.svg("QRCode", "styled", { moduleShape: "dots" });
  assert.match(dots, /A0\.45 0\.45/, "dots are circles of 0.9 modules");
  const eyes = writer.svg("QRCode", "styled", { eyeShape: "circle", eyeColor: "#aa0000" });
  assert.match(eyes, /aa0000/);
  assert.match(eyes, /A3\.5 3\.5|A3\.5,3\.5/, "circular finder patterns");
  assert.notEqual(writer.svg("QRCode", "styled", { eyeShape: "rounded" }), plain);
  for (const moduleShape of ["square", "rounded", "dots"])
    for (const eyeShape of ["square", "rounded", "circle"]) {
      const image = writer.image("QRCode", "styled", { moduleShape, eyeShape, channels: 4 });
      const unstyled = writer.image("QRCode", "styled", { channels: 4 });
      assert.deepEqual([image.width, image.height], [unstyled.width, unstyled.height]);
      assert.equal(image.data.length, image.width * image.height * 4);
    }
  // The default style is the plain code, byte for byte.
  assert.equal(
    writer.svg("QRCode", "styled", { moduleShape: "square", eyeShape: "square" }),
    plain,
  );

  const logo = { image: logoImage(), size: 0.15 };
  const withLogo = writer.svg("QRCode", LONG_URL, { version: 20, logo });
  assert.match(withLogo, /<image /);
  // The logo makes the encoder default to level H; an explicit ecc wins.
  const gray = writer.image("QRCode", LONG_URL, { version: 20, logo, channels: 4 });
  assert.deepEqual(
    gray,
    writer.image("QRCode", LONG_URL, { version: 20, logo, ecc: "H", channels: 4 }),
  );
  assert.throws(
    () => writer.image("QRCode", LONG_URL, { version: 20, logo, ecc: 0 }),
    { code: "invalid_option", message: /logo/ },
    "level L cannot carry a logo",
  );
  const explicit = writer.encode("QRCode", LONG_URL, { version: 20, ecc: 3 });
  assert.equal(explicit.gridWidth, 97);
  assert.equal(writer.encode("QRCode", LONG_URL, { version: 20 }).gridWidth, 97);
  const round = writer.svg("QRCode", LONG_URL, {
    version: 20,
    logo: { ...logo, round: true, margin: 2 },
  });
  assert.match(round, /<image /);
  // Without a version, the code is as large as the logo needs: 6 instead of 3.
  const link = writer.image("QRCode", "https://example.com", { logo: { image: logoImage() } });
  assert.equal(link.width, 4 * (4 + 41 + 4));
  // A logo changes pixels in the middle only: the corner finder patterns are untouched.
  const plainPixels = writer.image("QRCode", LONG_URL, { version: 20, ecc: 3, channels: 4 });
  assert.deepEqual([gray.width, gray.height], [plainPixels.width, plainPixels.height]);
  assert.notDeepEqual(gray.data, plainPixels.data);
  // Gray output works too.
  assert.equal(
    writer.image("QRCode", LONG_URL, { version: 20, logo, channels: 1 }).data.length,
    gray.width * gray.height,
  );
});

test("style options are validated like the other options", async () => {
  const writer = await createWriter();
  const bad = { code: "invalid_option" };
  assert.throws(() => writer.svg("QRCode", "x", { moduleShape: "hexagon" }), bad);
  assert.throws(() => writer.svg("QRCode", "x", { eyeShape: "star" }), bad);
  assert.throws(() => writer.svg("QRCode", "x", { moduleShape: 3 }), bad);
  assert.throws(() => writer.svg("QRCode", "x", { eyeColor: "red" }), bad);
  assert.throws(() => writer.svg("QRCode", "x", { eyeColor: "#aaaaaa" }), bad, "contrast 3:1");
  assert.throws(
    () =>
      writer.svg("QRCode", "x", {
        moduleShape: "dots",
        foreground: "#777777",
        background: "#808080",
      }),
    bad,
  );
  assert.throws(() => writer.svg("QRCode", "x", { logo: {} }), bad);
  assert.throws(() => writer.svg("QRCode", "x", { logo: null }), bad);
  assert.throws(() => writer.svg("QRCode", "x", { logo: { image: logoImage(), speed: 1 } }), bad);
  assert.throws(
    () =>
      writer.svg("QRCode", "x", { logo: { image: { ...logoImage(), data: new Uint8Array(5) } } }),
    bad,
  );
  assert.throws(
    () => writer.svg("QRCode", "x", { logo: { image: { ...logoImage(), width: 0 } } }),
    bad,
  );
  assert.throws(
    () => writer.svg("QRCode", "x", { logo: { image: { ...logoImage(), channels: 1 } } }),
    bad,
  );
  assert.throws(
    () => writer.svg("QRCode", "x", { logo: { image: logoImage(), round: "yes" } }),
    bad,
  );
  assert.throws(() => writer.svg("QRCode", "x", { logo: { image: logoImage(), size: 2 } }), bad);
  const small = { version: 1, logo: { image: logoImage() } };
  assert.throws(() => writer.svg("QRCode", "x", small), {
    code: "invalid_option",
    message: /logo is too large/,
  });
  for (const style of [{ moduleShape: "dots" }, { eyeShape: "circle" }, { eyeColor: "#cc0000" }]) {
    for (const format of ["EAN13", "DataMatrix", "MicroQRCode", "RMQRCode"]) {
      assert.throws(
        () => writer.svg(format, format === "EAN13" ? "400638133393" : "1", style),
        bad,
        format,
      );
    }
    assert.throws(
      () => writer.encode("QRCode", "x", style),
      { message: /unknown option/ },
      "render only",
    );
  }
  assert.throws(() => writer.svg("DataMatrix", "x", { logo: { image: logoImage() } }), bad);
  // A transparent logo-sized image is still a logo.
  assert.throws(
    () =>
      writer.scene({
        width: 100,
        height: 100,
        codes: [{ format: "QRCode", data: "x", at: [50, 50], moduleShape: "dots" }],
      }),
    bad,
    "scenes do not take styles",
  );
});

test("a background with alpha is transparent in pixels and SVG", async () => {
  const writer = await createWriter();
  for (const background of ["#00000000", "ffffff00", "#ffffff80"]) {
    const image = writer.image("QRCode", "alpha", { background, channels: 4 });
    const alpha = Number.parseInt(background.slice(-2), 16);
    assert.equal(image.data[3], alpha, `${background} corner alpha`);
    assert.match(writer.svg("QRCode", "alpha", { background }), /fill-opacity="0\.(000|502)"/);
  }
  // Styled codes keep the transparent background (a light one; black-on-black is rejected).
  const styled = writer.image("QRCode", "alpha", {
    moduleShape: "dots",
    background: "#ffffff00",
    channels: 4,
  });
  assert.equal(styled.data[3], 0);
  assert.ok(
    styled.data.some((_, i) => i % 4 === 3 && styled.data[i] === 255),
    "dark modules are opaque",
  );
  // Readers ignore alpha: flatten onto white before scanning.
  const scanner = await Scanner.create({ mode: "medium", loadWasm, formats: ["QRCode"] });
  try {
    assert.deepEqual(scanner.scan(flatten(styled)).values, ["alpha"]);
  } finally {
    scanner.dispose?.();
  }
});

test("verify reads a styled code back and reports contrast", async () => {
  const writer = await createWriter();
  const result = await writer.verify("QRCode", LONG_URL, {
    moduleShape: "rounded",
    eyeShape: "circle",
    eyeColor: "#aa0000",
    version: 20,
    logo: { image: logoImage(), size: 0.15 },
  });
  assert.equal(result.tried, 12);
  assert.equal(result.ok, true, JSON.stringify(result.failures));
  assert.deepEqual([result.passed, result.failures], [12, []]);
  assert.equal(result.contrast.foreground, 21);
  assert.ok(result.contrast.eye > 5 && result.contrast.eye < 8, String(result.contrast.eye));
  assert.equal(result.warnings.length, 1);
  assert.match(result.warnings[0], /OpenCV/);
  assert.ok((await writer.verify("DataMatrix", "(01)09501101530003", { gs1: true })).ok);
  const bytes = new Uint8Array(40).map((_, i) => 128 + i); // Not text.
  assert.ok((await writer.verify("QRCode", bytes)).ok);
  await assert.rejects(writer.verify("DXFilmEdge", "115-10/11A"), { code: "unsupported" });
  const plain = await writer.verify("QRCode", "plain", { scanner: { mode: "high" } });
  assert.deepEqual([plain.ok, plain.tried, plain.warnings], [true, 12, []]);
  // Ink with alpha is composited over the background, which is over white:
  // 50% black on white is 7f7f7f (4:1), the same number the writer checks.
  const half = await writer.verify("QRCode", "a", { foreground: "#00000080" });
  assert.equal(half.contrast.foreground, 4);
  assert.equal(
    (await writer.verify("QRCode", "a", { foreground: "#767676" })).contrast.foreground,
    4.54,
  );
  const ean = await writer.verify("EAN13", "400638133393", { moduleSize: undefined });
  assert.equal(ean.tried, 12);
  // A transparent background is checked over white.
  assert.equal((await writer.verify("QRCode", "t", { background: "#ffffff00" })).ok, true);

  // Nothing to read: ink equal to the paper.
  const blank = await writer.verify("QRCode", "x", {
    foreground: "#808080",
    background: "#808080",
  });
  assert.equal(blank.ok, false);
  assert.equal(blank.passed, 0);
  assert.equal(blank.contrast.foreground, 1);
  assert.deepEqual(Object.keys(blank.failures[0]).sort(), [
    "blur",
    "moduleSize",
    "reason",
    "rotate",
  ]);
  assert.equal(blank.failures[0].reason, "not decoded");
  assert.deepEqual([...new Set(blank.failures.map((f) => f.moduleSize))], [2.5, 3, 4]);

  // A styled code with a foreground too close to the background never gets drawn.
  const bad = { code: "invalid_option" };
  await assert.rejects(
    writer.verify("QRCode", "x", {
      moduleShape: "dots",
      foreground: "#777777",
      background: "#808080",
    }),
    bad,
  );
  await assert.rejects(writer.verify("EAN13", "400638133393", { moduleShape: "dots" }), bad);
  for (const key of ["moduleSize", "rotate", "width", "snap"])
    await assert.rejects(writer.verify("QRCode", "x", { [key]: 3 }), bad, key);
  await assert.rejects(writer.verify("QRCode", "x", { eyeShpae: "circle" }), bad);
});

test("payload builders write the formats and the codes read back", async () => {
  const writer = await createWriter();
  const p = writer.payload;
  const bs = String.fromCharCode(92);
  assert.equal(p.url("https://example.com/a?b=1"), "https://example.com/a?b=1");
  assert.equal(
    p.wifi({ ssid: "My;Net", password: "pass-word1", hidden: true }),
    `WIFI:T:WPA;S:My${bs};Net;P:pass-word1;H:true;;`,
  );
  assert.equal(p.wifi({ ssid: "Open" }), "WIFI:T:nopass;S:Open;;");
  assert.equal(p.tel("+41 44 668 18 00".replaceAll(" ", "")), "tel:+41446681800");
  assert.equal(p.sms({ number: "+4915112345", message: "Hi" }), "smsto:+4915112345:Hi");
  assert.equal(
    p.geo({ latitude: 47.3769, longitude: 8.5417, query: "Zürich HB" }),
    "geo:47.3769,8.5417?q=Z%C3%BCrich%20HB",
  );
  assert.equal(
    p.mailto({ to: ["a@example.org", "b@example.org"], subject: "Hi & bye", body: "x\ny" }),
    "mailto:a@example.org,b@example.org?subject=Hi%20%26%20bye&body=x%0D%0Ay",
  );
  assert.equal(
    p.matmsg({ to: "a@example.org", subject: "S", body: "B" }),
    "MATMSG:TO:a@example.org;SUB:S;BODY:B;;",
  );
  const card = p.vcard({
    firstName: "Ada",
    lastName: "Lovelace",
    phones: [{ value: "+441234567", type: ["WORK", "CELL"] }, "+449876543"],
    emails: ["ada@example.org"],
    address: { street: "1 Mill Lane", city: "London", type: "HOME" },
  });
  assert.match(card, /^BEGIN:VCARD\r\nVERSION:3.0\r\n/);
  assert.match(card, /TEL;TYPE=WORK,CELL:\+441234567\r\n/);
  assert.match(card, /\r\nEND:VCARD$/);
  assert.match(
    p.mecard({ firstName: "Ada", lastName: "Lovelace", phones: ["+441234567"] }),
    /^MECARD:N:Lovelace,Ada;TEL:\+441234567;;$/,
  );
  const ev = p.event({
    summary: "Launch",
    start: "2026-12-24T18:00:00Z",
    end: "2026-12-24T20:00:00Z",
  });
  assert.match(
    ev,
    /^BEGIN:VCALENDAR\r\n.*DTSTART:20261224T180000Z\r\nDTEND:20261224T200000Z\r\n.*END:VCALENDAR$/s,
  );

  // Known answers: the EPC example and the SIX Swiss QR bill example.
  const epc = p.epc({
    name: "Red Cross of Belgium",
    iban: "BE72 0003 2476 8571".replace("BE72 0003 2476 8571", "BE68 5390 0754 7034"),
    bic: "BPOTBEB1",
    amount: 123.45,
    purpose: "CHAR",
    text: "Urgency fund",
  });
  assert.equal(
    epc,
    "BCD\n002\n1\nSCT\nBPOTBEB1\nRed Cross of Belgium\nBE68539007547034\nEUR123.45\nCHAR\n\nUrgency fund",
  );
  const bill = p.swissQr({
    iban: "CH4431999123000889012",
    creditor: {
      name: "Robert Schneider AG",
      street: "Rue du Lac",
      buildingNumber: "1268",
      postalCode: "2501",
      town: "Biel",
      country: "CH",
    },
    amount: "2500.25",
    currency: "CHF",
    reference: "21 00000 00003 13947 14300 09017",
    message: "Instruction of 03.04.2019",
    debtor: {
      name: "Pia-Maria Rutschmann-Schnyder",
      line1: "Grosse Marktgasse 28",
      line2: "9400 Rorschach",
      country: "CH",
    },
  });
  assert.match(bill, /^SPC\n0200\n1\nCH4431999123000889012\nS\n/);
  assert.match(
    bill,
    /\nK\nPia-Maria Rutschmann-Schnyder\nGrosse Marktgasse 28\n9400 Rorschach\n\n\nCH\n/,
  );
  assert.match(bill, /\nQRR\n210000000003139471430009017\n/);
  const upn = p.upnQr({
    payerName: "Janez Novak",
    amount: "123.45",
    iban: "SI56 1910 0000 0123 438",
    reference: "SI121234-5-67890",
    creditorName: "Podjetje d.o.o.",
    creditorTown: "2000 Maribor",
  });
  assert.equal(upn.split("\n")[0], "UPNQR");

  // Draw and read back with the scanner: the payment variants and the cross.
  const scanner = await Scanner.create({ mode: "medium", loadWasm, formats: ["QRCode"] });
  try {
    for (const [data, options] of [
      [card, {}],
      [ev, {}],
      [epc, { variant: "EPCQR" }],
      [bill, { variant: "SwissQR" }],
      [bill, { variant: "SwissQR", swissCross: true }],
      [upn, { variant: "UPNQR" }],
    ]) {
      const image = writer.image("QRCode", data, { ...options, moduleSize: 5 });
      assert.deepEqual(scanner.scan(image).values, [data], JSON.stringify(options));
    }
  } finally {
    scanner.dispose?.();
  }
  const withCross = writer.svg("QRCode", bill, { variant: "SwissQR", swissCross: true });
  assert.notEqual(withCross, writer.svg("QRCode", bill, { variant: "SwissQR" }));
  assert.equal(writer.encode("QRCode", bill, { variant: "SwissQR" }).variant, "SwissQR");
});

test("payload builders reject what the formats cannot carry", async () => {
  const writer = await createWriter();
  const p = writer.payload;
  const bad = (code) => (error) => error.name === "WriteError" && error.code === code;
  assert.throws(
    () => p.wifi({ ssid: "x", password: "short", security: "WPA" }),
    bad("invalid_data"),
  );
  assert.throws(() => p.wifi({ ssid: "x", security: "WPA3" }), bad("invalid_option"));
  assert.throws(() => p.wifi({ ssid: "x", colour: "red" }), bad("invalid_option"));
  assert.throws(() => p.wifi({}), bad("invalid_data"));
  assert.throws(() => p.wifi({ ssid: 5 }), bad("invalid_option"));
  assert.throws(() => p.geo({ latitude: 95, longitude: 1 }), bad("invalid_data"));
  assert.throws(() => p.tel("call me"), bad("invalid_data"));
  assert.throws(() => p.mailto({ to: "not an address" }), bad("invalid_data"));
  assert.throws(() => p.url("example.com"), bad("invalid_data"));
  assert.throws(
    () => p.epc({ name: "A", iban: "BE68539007547035", amount: 1 }),
    (e) => e.code === "invalid_data" && /IBAN|checksum|check/i.test(e.message),
  );
  assert.throws(
    () => p.event({ summary: "x", start: "2026-12-24", end: "2026-12-23" }),
    bad("invalid_data"),
  );
  assert.throws(
    () => p.vcard({ firstName: "A", address: { street: "x", colour: "y" } }),
    bad("invalid_option"),
  );
  assert.throws(() => p.mecard({ middleName: "B", firstName: "A" }), bad("invalid_option"));
  assert.throws(
    () => p.swissQr({ iban: "CH4431999123000889012", currency: "CHF" }),
    bad("invalid_data"),
  );
  assert.throws(() => p.upnQr({ iban: "SI56191000000123438" }), bad("invalid_data"));
  // References are model and number together, without spaces.
  assert.throws(
    () =>
      p.upnQr({
        iban: "SI56191000000123438",
        reference: "SI12 1234-5-67890",
        creditorName: "X",
        creditorTown: "Y",
      }),
    (e) => e.code === "invalid_data" && /without spaces/.test(e.message),
  );
  assert.throws(
    () => p.upnQr({ iban: "SI56191000000123438", creditorName: " X", creditorTown: "Y" }),
    (e) => e.code === "invalid_data" && /space/.test(e.message),
  );
  // QR-IBAN and EUR, a leading zero in the amount, host:port as a URL.
  const party = {
    name: "N",
    street: "S",
    buildingNumber: "1",
    postalCode: "2501",
    town: "Biel",
    country: "CH",
  };
  assert.throws(
    () =>
      p.swissQr({
        iban: "CH4431999123000889012",
        currency: "EUR",
        creditor: party,
        reference: "210000000003139471430009017",
      }),
    (e) => e.code === "invalid_data" && /CHF/.test(e.message),
  );
  assert.throws(
    () =>
      p.swissQr({
        iban: "CH9300762011623852957",
        currency: "CHF",
        creditor: party,
        amount: "007.5",
      }),
    (e) => e.code === "invalid_data" && /leading zeros/.test(e.message),
  );
  assert.throws(() => p.url("localhost:3000/x"), bad("invalid_data"));
  assert.throws(() => p.url("example.com:8080"), bad("invalid_data"));
  assert.equal(p.tel("*31#123"), "tel:*31%23123");
  // Wi-Fi: UTF-8 bytes for WPA, 1 to 128 bytes for SAE.
  assert.equal(p.wifi({ ssid: "x", password: "pässwörd" }), "WIFI:T:WPA;S:x;P:pässwörd;;");
  assert.equal(p.wifi({ ssid: "x", password: "z", security: "SAE" }), "WIFI:T:SAE;S:x;P:z;;");
  assert.throws(() => p.wifi({ ssid: "x", password: "z", security: "WPA" }), bad("invalid_data"));
  assert.throws(
    () => p.wifi({ ssid: "x", password: "a".repeat(129), security: "SAE" }),
    bad("invalid_data"),
  );
  // The variants check the text, not only the options.
  assert.throws(
    () => writer.encode("QRCode", "hello", { variant: "SwissQR" }),
    bad("invalid_data"),
  );
  assert.throws(
    () => writer.encode("QRCode", "BCD\nx", { variant: "EPCQR", ecc: 2 }),
    bad("invalid_option"),
  );
  assert.throws(() => writer.svg("QRCode", "hello", { swissCross: true }), bad("invalid_option"));
  assert.throws(() => writer.svg("QRCode", "hello", { swissCross: "yes" }), bad("invalid_option"));
});

test("payload builders reject bad shapes and text they would alter", async () => {
  const writer = await createWriter();
  const p = writer.payload;
  const bad = (code) => (error) => error.name === "WriteError" && error.code === code;
  // A bare string where a list is expected would be read letter by letter.
  assert.throws(() => p.mecard({ firstName: "A", phones: "+441234567" }), bad("invalid_option"));
  assert.throws(() => p.mecard({ firstName: "A", emails: "a@example.org" }), bad("invalid_option"));
  assert.throws(
    () => p.mecard({ firstName: "A", urls: "https://example.org" }),
    bad("invalid_option"),
  );
  assert.throws(() => p.vcard({ firstName: "A", phones: "+441234567" }), bad("invalid_option"));
  assert.throws(() => p.vcard({ firstName: "A", emails: "a@example.org" }), bad("invalid_option"));
  assert.throws(
    () => p.vcard({ firstName: "A", urls: "https://example.org" }),
    bad("invalid_option"),
  );
  // A list where one value is expected is no better.
  assert.throws(() => p.wifi({ ssid: ["a", "b"] }), bad("invalid_option"));
  // Options that are not objects.
  for (const nothing of [null, undefined, 5, "x", []]) {
    assert.throws(() => p.wifi(nothing), bad("invalid_option"), String(nothing));
    assert.throws(() => p.vcard(nothing), bad("invalid_option"), String(nothing));
    assert.throws(() => p.mecard(nothing), bad("invalid_option"), String(nothing));
    assert.throws(() => p.swissQr(nothing), bad("invalid_option"), String(nothing));
  }
  // A lone surrogate is not text: no silent U+FFFD.
  assert.throws(() => p.wifi({ ssid: "a\ud800b" }), bad("invalid_data"));
  assert.throws(() => p.wifi({ ssid: "a\udc00" }), bad("invalid_data"));
  assert.equal(p.wifi({ ssid: "a\ud83d\ude00b" }), "WIFI:T:nopass;S:a\u{1f600}b;;");
  // The builder enforces the character sets and the single-valued fields.
  assert.throws(
    () =>
      p.upnQr({
        payerName: "Janez \u4e2d",
        amount: "1.00",
        iban: "SI56191000000123438",
        creditorName: "X",
        creditorTown: "Y",
      }),
    bad("invalid_data"),
  );
  assert.throws(() => p.event({ summary: "x", start: "2026-12-24T12:345Z" }), bad("invalid_data"));
  // A lone CR cannot start a new line.
  assert.equal(
    p.matmsg({ to: "a@example.org", subject: "S", body: "x\ry" }),
    "MATMSG:TO:a@example.org;SUB:S;BODY:x\ny;;",
  );
  // An all-hex SSID is quoted so that readers do not take it for hex.
  assert.equal(p.wifi({ ssid: "CAFE" }), 'WIFI:T:nopass;S:"CAFE";;');
});

// Shared with scripts/test_python_write.py: the same number gives the same text.
const NUMBER_TEXT = [
  [0, "0"],
  [-0, "0"],
  [1, "1"],
  [-1.5, "-1.5"],
  [47.37, "47.37"],
  [1e-7, "0.0000001"],
  [-1e-7, "-0.0000001"],
  [1.5e-10, "0.00000000015"],
  [123456.789e-12, "0.000000123456789"],
  [1e21, "1000000000000000000000"],
  [1.5e22, "15000000000000000000000"],
  [1.2345e25, "12345000000000000000000000"],
];

test("numbers are written as plain decimal text, the same as in Python", async () => {
  const writer = await createWriter();
  const p = writer.payload;
  for (const [n, text] of NUMBER_TEXT.slice(0, 9))
    assert.equal(p.geo({ latitude: n, longitude: 0 }), `geo:${text},0`, String(n));
  for (const [n, text] of NUMBER_TEXT.slice(9))
    assert.equal(p.geo({ latitude: 0, longitude: 0, altitude: n }), `geo:0,0,${text}`, String(n));
  for (const n of [Infinity, -Infinity, NaN])
    assert.throws(
      () => p.geo({ latitude: n, longitude: 0 }),
      (e) => e.code === "invalid_option",
    );
});

test("payload builders: typed entries, types and K addresses behave like Python", async () => {
  const writer = await createWriter();
  const p = writer.payload;
  const bad = (code) => (error) => error.name === "WriteError" && error.code === code;
  // A typed entry needs a value.
  assert.throws(() => p.vcard({ phones: [{ type: "WORK" }] }), bad("invalid_option"));
  assert.throws(() => p.vcard({ phones: [{ value: undefined }] }), bad("invalid_option"));
  assert.throws(() => p.vcard({ phones: [{ value: "1", extra: "x" }] }), bad("invalid_option"));
  // TYPE items must be strings, in a list entry and in the address.
  assert.throws(() => p.vcard({ phones: [{ value: "1", type: [1] }] }), bad("invalid_option"));
  assert.throws(() => p.vcard({ phones: [{ value: "1", type: 5 }] }), bad("invalid_option"));
  assert.throws(() => p.vcard({ address: { street: "x", type: [1] } }), bad("invalid_option"));
  // undefined means absent: a party with line1 undefined is an S address.
  const party = {
    name: "N",
    street: "S",
    buildingNumber: "1",
    postalCode: "2501",
    town: "Biel",
    country: "CH",
  };
  const bill = p.swissQr({
    iban: "CH9300762011623852957",
    currency: "CHF",
    creditor: { ...party, line1: undefined, line2: undefined },
  });
  assert.match(bill, /\nS\nN\nS\n1\n2501\nBiel\nCH\n/);
});

test("importing the writer does not load the scanner", async () => {
  const source = await readFile(new URL("../dist/write.js", import.meta.url), "utf8");
  assert.doesNotMatch(
    source,
    /^\s*(import|export)\b[^;]*from\s+["'](?:tapirscan|\.\/index\.js)["']/m,
  );
  assert.match(source, /import\("tapirscan"\)/);
});
