import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile, mkdtemp, writeFile, rm } from "node:fs/promises";
import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Scanner, scan, formatGroups } from "../dist/index.js";
const loadWasm = async (url) => {
  const b = await readFile(url);
  return b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength);
};
import { fixture } from "./fixtures.mjs";
for (const mode of ["low", "medium", "high"]) {
  test(`${mode}: known EAN, native/WASM parity and lifetime`, async () => {
    const scanner = await Scanner.create({ mode, loadWasm, formats: "EAN13" });
    const temp = await mkdtemp(join(tmpdir(), "barcode-parity-"));
    try {
      const { text, image } = fixture();
      const compact = scanner.scan(image);
      assert.ok(Array.isArray(compact.barcodes));
      assert.deepEqual(compact.values, [text]);
      assert.equal(compact.diagnostics, undefined);
      assert.ok(compact.barcodes[0].support > 0);
      assert.ok(Object.isFrozen(compact));
      assert.ok(Object.isFrozen(compact.barcodes[0].polygon));
      assert.throws(() => scanner.inspect(image, null), TypeError);
      assert.throws(() => scanner.inspect(image, []), TypeError);
      assert.throws(() => scanner.inspect(image, { multiple: 1 }), TypeError);
      assert.throws(() => scanner.inspect(image, { includeRegions: "yes" }), TypeError);
      assert.throws(() => scanner.inspect(image, { unknown: true }), TypeError);

      assert.throws(() => scanner.inspect(image, { extendedBudget: true }), /Unknown scan option/);
      const result = scanner.inspect(image, {});
      assert.deepEqual(compact.barcodes, result.barcodes);
      for (const { imageSize } of [compact, result])
        assert.deepEqual(imageSize, { width: image.width, height: image.height });
      assert.equal(compact.best, compact.barcodes[0]);
      assert.ok(Object.isFrozen(compact.values));
      assert.ok(result.diagnostics.scan.barcodes.some((b) => b.text === text));
      assert.ok(result.diagnostics.scan.barcodes.every((b) => b.text === text));
      const raw = join(temp, "image.gray");
      await writeFile(raw, image.data);
      const binary = fileURLToPath(
        new URL("../../../build/native-target/release/examples/scan_raw", import.meta.url),
      );
      const native = JSON.parse(
        execFileSync(
          binary,
          [
            mode,
            String(image.width),
            String(image.height),
            "1",
            String(image.width),
            raw,
            "1",
            "1",
          ],
          {
            encoding: "utf8",
          },
        ),
      ).debug.scan;
      assert.deepEqual(native.barcodes, result.diagnostics.scan.barcodes);
      assert.equal(native.unfinished, result.diagnostics.scan.unfinished);
      assert.throws(() => scanner.inspect({ ...image, data: new Uint8Array(1) }));
      const blank = scanner.inspect({
        ...image,
        data: new Uint8Array(image.data.length).fill(255),
      });
      assert.deepEqual(blank.barcodes, []);
      scanner.dispose();
      scanner.dispose();
      assert.throws(() => scanner.inspect(image));
    } finally {
      scanner.dispose();
      await rm(temp, { recursive: true, force: true });
    }
  });
}
test("images above 32 megapixels scan as a reduced copy in source coordinates", async () => {
  const { text, image } = fixture();
  const factor = 20;
  const width = image.width * factor,
    height = image.height * factor,
    data = new Uint8Array(width * height);
  for (let y = 0; y < height; y++)
    for (let x = 0; x < width; x++)
      data[y * width + x] =
        image.data[Math.floor(y / factor) * image.width + Math.floor(x / factor)];
  const result = await scan({ data, width, height, channels: 1 });
  assert.deepEqual(result.values, [text]);
  // The bars start at x = 50 × 20 and end at (50 + 95 × 4) × 20.
  const { left, width: span } = result.barcodes[0].rect;
  assert.ok(Math.abs(left - 1000) <= 40 && Math.abs(left + span - 8600) <= 40, `${left}+${span}`);
});

test("invalid mode fails before loading", async () => {
  // null and objects that stringify to a mode are rejected, not coerced.
  for (const mode of ["very-high", null, { toString: () => "medium" }])
    await assert.rejects(
      Scanner.create({
        mode,
        loadWasm: () => {
          throw Error("must not load");
        },
      }),
      /mode must be "low", "medium" or "high"/,
    );
  await assert.rejects(
    Scanner.create({ eanAddOnPolicy: { toString: () => "ignore" }, loadWasm: () => {} }),
    /eanAddOnPolicy/,
  );
});

test("default Node loader, ImageData input and one-shot scan", async () => {
  const { image, text } = fixture();
  const storage = new Uint8ClampedArray(8 + image.width * image.height * 4);
  const data = storage.subarray(8);
  for (let i = 0; i < image.data.length; i++) {
    data.fill(image.data[i], i * 4, i * 4 + 3);
    data[i * 4 + 3] = 255;
  }
  const result = await scan({ data, width: image.width, height: image.height });
  assert.ok(Array.isArray(result.barcodes));
  assert.deepEqual(result.values, [text]);
  assert.ok(result.barcodes[0].rect.width > 0);
  assert.equal(result.barcodes[0].polygon.length, 4);
});
test("format presets and invalid format validation", async () => {
  const { retail, common1D, common, gs1 } = formatGroups;
  assert.deepEqual(retail, ["EAN13", "UPCA", "EAN8", "UPCE"]);
  assert.deepEqual(common1D, [...retail, "Code128", "Code39", "ITF"]);
  assert.deepEqual(common, [...common1D, "QRCode", "DataMatrix"]);
  assert.deepEqual(formatGroups.all, [...formatGroups["1D"], ...formatGroups["2D"]]);
  for (const [formats, members] of Object.entries(formatGroups)) {
    const scanner = await Scanner.create({ formats });
    try {
      assert.deepEqual(scanner.formats, members);
      const result = scanner.inspect(fixture().image);
      assert.deepEqual(result.values, formats === "2D" ? [] : [fixture().text]);
    } finally {
      scanner.dispose();
    }
  }
  const mixed = await Scanner.create({ formats: ["QRCode", "gs1", "DotCode"] });
  assert.deepEqual(new Set(mixed.formats), new Set([...gs1, "DotCode"]));
  assert.equal(mixed.formats.length, gs1.length + 1);
  mixed.dispose();
  for (const formats of ["typo", ["gs1", "typo"]])
    await assert.rejects(
      Scanner.create({
        formats,
        loadWasm: () => {
          throw Error("must not load");
        },
      }),
      /format or preset: typo/,
    );
});

test("results are deeply immutable and survive subsequent scans and disposal", async () => {
  for (const formats of [["EAN13"], "all"]) {
    const scanner = await Scanner.create({ mode: "low", formats });
    try {
      const { image, text } = fixture();
      const result = scanner.inspect(image, {});
      for (const mutate of [
        () => {
          result.barcodes.pop();
        },
        () => {
          result.barcodes[0].text = "changed";
        },
        () => {
          result.values[0] = "changed";
        },
        () => {
          result.best.polygon[0][0] = -100;
        },
        () => {
          result.best.rect.left = -100;
        },
        () => {
          result.diagnostics.scan.barcodes[0].polygon[0][0] = -100;
        },
      ])
        assert.throws(mutate, TypeError);
      const snapshot = JSON.stringify(result);
      scanner.inspect({ ...image, data: new Uint8Array(image.data.length).fill(255) });
      scanner.dispose();
      scanner.dispose();
      assert.throws(() => scanner.inspect(image));
      assert.equal(JSON.stringify(result), snapshot);
      assert.deepEqual(result.values, [text]);
      assert.equal(Object.isFrozen(image.data), false);
    } finally {
      scanner.dispose();
    }
  }
});

test("explicit buffers default stride and validate storage across engine paths", async () => {
  const { image, text } = fixture();
  const { stride: _stride, ...packed } = image;
  for (const formats of [["EAN13"], "all"]) {
    const scanner = await Scanner.create({ mode: "low", formats });
    try {
      assert.deepEqual(scanner.inspect(packed).values, [text]);
      for (const [invalid, message] of [
        [null, /./],
        [{}, /^Expected ImageData or decoded pixels$/],
        [{ ...image, data: [...image.data] }, /^data must be a Uint8Array/],
        [{ ...image, channels: 2 }, /^channels must be 1, 3 or 4, not 2$/],
        [{ ...image, width: 2 }, /^width and height .* not 2 x /],
        [{ ...image, stride: image.width - 1 }, /^stride must be/],
        [{ ...image, stride: 1024 * 1024 * 1024 }, /1 GiB/],
        [{ ...image, data: new Uint8Array(1) }, /^data must have \d+ bytes, not 1$/],
      ])
        assert.throws(() => scanner.inspect(invalid), { name: "TypeError", message });
      for (const [formats, message] of [
        ["EAN-13", /: EAN-13\. Did you mean "EAN13"\?$/],
        [["qr"], /: qr\. Did you mean "QRCode"\?$/],
        ["DotMatrix", /: DotMatrix\. See https:/],
      ])
        assert.throws(() => scanner.inspect(image, { formats }), { name: "TypeError", message });
      for (const options of [{ multiple: false }, { includeRegions: true }, { debug: 1 }])
        assert.throws(() => scanner.inspect(image, options), TypeError);
    } finally {
      scanner.dispose();
    }
  }
});

test("WASM base directory composes with the advanced loader", async () => {
  const { image, text } = fixture();
  const base = new URL("../wasm/", import.meta.url);
  const result = await scan(image, { wasmBaseUrl: base.href.replace(/\/$/, ""), formats: "all" });
  assert.deepEqual(result.values, [text]);
  for (const options of [
    null,
    [],
    { debug: 1 },
    { loadWasm: 1 },
    { wasmBaseUrl: 42 },
    { multiple: false },
  ])
    await assert.rejects(scan(image, options), TypeError);
  const loaded = [];
  const scanner = await Scanner.create({
    mode: "medium",
    formats: "all",
    wasmBaseUrl: base,
    loadWasm: async (url) => {
      assert.equal(new URL(".", url).href, base.href);
      loaded.push(url.pathname.split("/").pop());
      return loadWasm(url);
    },
  });
  scanner.dispose();
  assert.deepEqual(loaded, ["medium.wasm"]);
});

test("UPC-A selection owns only one primary engine", async () => {
  const instantiate = WebAssembly.instantiate;
  let instances = 0;
  WebAssembly.instantiate = (...args) => {
    instances++;
    return instantiate(...args);
  };
  try {
    for (const formats of [["EAN13"], ["UPCA"]]) {
      instances = 0;
      const scanner = await Scanner.create({ mode: "low", formats });
      try {
        assert.equal(instances, 1);
      } finally {
        scanner.dispose();
      }
    }
  } finally {
    WebAssembly.instantiate = instantiate;
  }
});

test("per-call formats override the scanner defaults for one call", async () => {
  const scanner = await Scanner.create({ mode: "low", formats: ["EAN13", "QRCode"] });
  try {
    const { image, text } = fixture();
    assert.deepEqual(scanner.inspect(image, { formats: "EAN13" }).values, [text]);
    assert.deepEqual(scanner.inspect(image, { formats: "QRCode" }).values, []);
    assert.deepEqual(scanner.inspect(image).values, [text]);
    assert.deepEqual(scanner.inspect(image, { formats: "Code128" }).values, []);
    assert.deepEqual(scanner.inspect(image, { formats: "retail" }).values, [text]);
    assert.throws(() => scanner.inspect(image, { formats: [] }), /format/i);
  } finally {
    scanner.dispose();
  }
  assert.deepEqual((await scan(fixture().image, { formats: "EAN13" })).values, [fixture().text]);
});

test("QR-only creation loads one complete engine", async () => {
  const loaded = [];
  const scanner = await Scanner.create({
    formats: "QRCode",
    loadWasm: async (url) => {
      loaded.push(url.pathname.split("/").pop());
      return loadWasm(url);
    },
  });
  try {
    assert.deepEqual(loaded, ["medium.wasm"]);
    assert.deepEqual(scanner.inspect(fixture().image).values, []);
    assert.deepEqual(scanner.inspect(fixture().image, { formats: "EAN13" }).values, [
      fixture().text,
    ]);
  } finally {
    scanner.dispose();
  }
});

test("public results preserve semantic metadata independently of diagnostics", async () => {
  const scanner = await Scanner.create({ formats: "QRCode" });
  try {
    // Exercise the public adapter with metadata combinations the engine may return.
    scanner.host.scan = (_image, flags) => ({
      barcodes: [
        {
          text: "part",
          format: "QRCode",
          support: 3,
          polygon: [
            [0, 0],
            [10, 0],
            [10, 10],
            [0, 10],
          ],
          gs1: true,
          readerInitialization: false,
          structuredAppend: { index: 1, count: 2, id: "group", parity: 7 },
          eanAddOn: "12",
          rect: { left: 0, top: 0, width: 10, height: 10 },
        },
      ],
      undecoded: [],
      mode: "medium",
      ...(flags & 2 ? { debug: { scan: { barcodes: [], unfinished: true } } } : {}),
    });
    {
      const result = scanner.inspect(fixture().image);
      assert.equal(result.best.gs1, true);
      assert.equal(result.best.readerInitialization, false);
      assert.equal(result.best.support, 3);
      assert.equal(result.best.eanAddOn, "12");
      assert.deepEqual(result.best.structuredAppend, {
        index: 1,
        count: 2,
        id: "group",
        parity: 7,
      });
      assert.throws(() => {
        result.best.structuredAppend.index = 2;
      }, TypeError);
      assert.ok(result.diagnostics);
    }
  } finally {
    scanner.dispose();
  }
});

test("inspection reports localization limits", async () => {
  const scanner = await Scanner.create({ mode: "low", formats: "EAN13" });
  try {
    for (const [workLimited, omitted] of [
      [true, 0],
      [false, 1],
      [false, 0],
    ]) {
      scanner.host.scan = (_image, flags) => ({
        barcodes: [],
        undecoded: [],
        mode: "low",
        ...(flags & 2
          ? {
              debug: {
                scan: { barcodes: [], unfinished: workLimited || omitted > 0 },
                localization: { proposals: [], omitted, workLimited },
              },
            }
          : {}),
      });
      {
        const result = scanner.inspect(fixture().image);
        assert.ok(result.diagnostics);
      }
    }
  } finally {
    scanner.dispose();
  }
});

test("formats are public and immutable", async () => {
  const scanner = await Scanner.create({ mode: "low", formats: ["EAN13", "QRCode"] });
  try {
    assert.deepEqual(scanner.formats, ["EAN13", "QRCode"]);
    assert.throws(() => scanner.formats.push("Code128"), TypeError);
    assert.throws(() => {
      scanner.formats = ["Code128"];
    }, TypeError);
  } finally {
    scanner.dispose();
  }
});

test("EAN evidence stays available when creation enables additional formats", async () => {
  for (const mode of ["low", "medium", "high"]) {
    const results = [];
    for (const formats of ["EAN13", "all"]) {
      const scanner = await Scanner.create({ mode, formats });
      try {
        const result = scanner.inspect(fixture().image, { formats: "EAN13" });
        results.push(result);
        assert.ok(Object.isFrozen(result.undecoded));
      } finally {
        scanner.dispose();
      }
    }
    assert.deepEqual(results[0].undecoded, results[1].undecoded);
    const [one, all] = results.map(({ diagnostics }) => diagnostics.localization);
    assert.deepEqual(one, all);
    assert.deepEqual(results[0].values, results[1].values);
  }
  const scanner = await Scanner.create({ formats: "QRCode" });
  try {
    const result = scanner.inspect(fixture().image, {});
    assert.equal(result.diagnostics.localization?.proposals, undefined);
  } finally {
    scanner.dispose();
  }
});

test("supplement policy is opt-in, validated at creation and fixed for scans", async () => {
  const { image, text } = fixture();
  for (const policy of ["ignore", "read", "require"]) {
    const loaded = [];
    const scanner = await Scanner.create({
      mode: "low",
      eanAddOnPolicy: policy,
      formats: "EAN13",
      loadWasm: async (url) => {
        loaded.push(url.pathname.split("/").pop());
        return loadWasm(url);
      },
    });
    try {
      assert.equal(scanner.eanAddOnPolicy, policy);
      assert.deepEqual(loaded, ["medium.wasm"]);
      assert.deepEqual(scanner.inspect(image).values, policy === "require" ? [] : [text]);
      assert.deepEqual(
        scanner.scan(image, { stopAfterFirst: true }).values,
        policy === "require" ? [] : [text],
      );
      assert.throws(() => {
        scanner.eanAddOnPolicy = "read";
      }, TypeError);
      assert.throws(() => scanner.inspect(image, { eanAddOnPolicy: "read" }), TypeError);
    } finally {
      scanner.dispose();
    }
  }
  assert.deepEqual((await scan(image, { eanAddOnPolicy: "require" })).values, []);
  for (const policy of [null, "Read", true, 0, {}])
    await assert.rejects(
      Scanner.create({
        eanAddOnPolicy: policy,
        formats: "EAN13",
        loadWasm: () => {
          throw Error("must validate before loading");
        },
      }),
      /eanAddOnPolicy/,
    );
});

test("one-shot accepts creation options", async () => {
  assert.deepEqual((await scan(fixture().image, { mode: "high", loadWasm })).values, [
    fixture().text,
  ]);
});

test("format groups cannot be changed by callers", async () => {
  assert.ok(Object.isFrozen(formatGroups));
  for (const group of Object.values(formatGroups))
    assert.throws(() => group.push("QRCode"), TypeError);
  const scanner = await Scanner.create();
  try {
    assert.deepEqual(scanner.formats, formatGroups.common);
  } finally {
    scanner.dispose();
  }
});

test("barcodes carry the structured content of their text", async () => {
  // GS1-128: start C, FNC1, (01)09506000134352, check character and stop.
  const widths =
    "211232 411131 222122 221213 231131 314111 212222 122132 112331 213311 131141 2331112"
      .replaceAll(" ", "")
      .split("")
      .map(Number);
  const width = 480,
    height = 120,
    data = new Uint8Array(width * height).fill(255);
  let x = 40;
  widths.forEach((modules, i) => {
    if (i % 2 === 0)
      for (let y = 20; y < 100; y++) data.fill(0, y * width + x, y * width + x + modules * 3);
    x += modules * 3;
  });
  const scanner = await Scanner.create({ formats: "Code128" });
  try {
    const [barcode] = scanner.scan({ data, width, height, channels: 1, stride: width }).barcodes;
    assert.equal(barcode.gs1, true);
    assert.deepEqual(barcode.content, {
      kind: "GS1",
      fields: [{ name: "01", value: "09506000134352" }],
    });
    assert.ok(Object.isFrozen(barcode.content.fields[0]));
    const { text, image } = fixture();
    const [plain] = scanner.scan(image, { formats: "EAN13" }).barcodes;
    assert.equal(plain.text, text);
    assert.equal(plain.content, undefined);
  } finally {
    scanner.dispose();
  }
});

test("Codabar reports its start and stop characters beside the stripped text", async () => {
  // Bar/space/bar/space/bar/space/bar per character, 1 marking a wide element.
  const patterns = {
    0: "0000011",
    1: "0000110",
    2: "0001001",
    3: "1100000",
    4: "0010010",
    5: "1000010",
    6: "0100001",
    7: "0100100",
    8: "0110000",
    9: "1001000",
    "-": "0001100",
    $: "0011000",
    ":": "1000101",
    "/": "1010001",
    ".": "1010100",
    "+": "0010101",
    A: "0011010",
    B: "0101001",
    C: "0001011",
    D: "0001110",
  };
  const symbols = ["A123456B", "C40156D", "D7-$:/.+9A"];
  const width = 480,
    band = 120,
    height = band * symbols.length,
    data = new Uint8Array(width * height).fill(255);
  symbols.forEach((symbol, row) => {
    let x = 40;
    for (const character of symbol) {
      // Narrow elements are 2 px, wide 5 px; a narrow space separates characters.
      [...patterns[character], "0"].forEach((wide, element) => {
        const w = wide === "1" ? 5 : 2;
        if (element % 2 === 0 && element < 7)
          for (let y = row * band + 20; y < row * band + 100; y++)
            data.fill(0, y * width + x, y * width + x + w);
        x += w;
      });
    }
  });
  const image = { data, width, height, channels: 1, stride: width };
  for (const mode of ["low", "medium", "high"]) {
    const scanner = await Scanner.create({ mode, loadWasm, formats: "Codabar" });
    try {
      const reads = scanner
        .scan(image)
        .barcodes.map((b) => [b.text, b.codabarStartStop, b.symbologyIdentifier])
        .sort();
      assert.deepEqual(
        reads,
        [
          ["123456", "AB", "]F0"],
          ["40156", "CD", "]F0"],
          ["7-$:/.+9", "DA", "]F0"],
        ],
        mode,
      );
      const { barcodes } = scanner.inspect(fixture().image, { formats: "EAN13" });
      assert.ok(barcodes.length === 1 && !("codabarStartStop" in barcodes[0]), mode);
    } finally {
      scanner.dispose();
    }
  }
});

test("RM4SCC (format bit 32) is opt-in and survives masks, scans and results", async () => {
  // "W1J0TR01" plus its check character: Ascender, Descender, Full or Tracker bars.
  const bars = "AAFDTTDAFADTFTTFFFDATFTADTTFFTDAFAFDTF";
  const width = 12 * bars.length + 40,
    height = 64,
    data = new Uint8Array(width * height).fill(255);
  [...bars].forEach((bar, i) => {
    const top = "AF".includes(bar) ? 12 : 26,
      bottom = "DF".includes(bar) ? 52 : 38;
    for (let y = top; y < bottom; y++)
      data.fill(0, y * width + 20 + 12 * i, y * width + 26 + 12 * i);
  });
  const image = { data, width, height, channels: 1, stride: width };
  for (const mode of ["low", "medium", "high"]) {
    for (const formats of ["all", ["RM4SCC", "EAN13"]]) {
      const scanner = await Scanner.create({ mode, loadWasm, formats });
      try {
        const read = scanner.scan(image).barcodes.map((b) => [b.format, b.text]);
        assert.deepEqual(read, formats === "all" ? [] : [["RM4SCC", "W1J0TR01"]], mode);
        const only = scanner.scan(image, { formats: "RM4SCC" }).barcodes;
        assert.deepEqual(
          only.map((b) => [b.text, "symbologyIdentifier" in b]),
          [["W1J0TR01", false]],
          mode,
        );
      } finally {
        scanner.dispose();
      }
    }
  }
});

test("MSI Plessey is opt-in and read when selected", async () => {
  // Start bit, 8052344 and its mod-10 check digit 2, stop bit and closing bar.
  let bits = "110";
  for (const digit of "80523442")
    for (const bit of Number(digit).toString(2).padStart(4, "0"))
      bits += bit === "1" ? "110" : "100";
  bits += "1001";
  const width = bits.length * 3 + 120,
    height = 90,
    data = new Uint8Array(width * height).fill(255);
  for (let y = 15; y < 75; y++)
    for (let i = 0; i < bits.length; i++)
      if (bits[i] === "1") data.fill(0, y * width + 60 + i * 3, y * width + 63 + i * 3);
  const image = { data, width, height, channels: 1, stride: width };
  const scanner = await Scanner.create({ formats: "MSIPlessey" });
  try {
    const [barcode] = scanner.scan(image).barcodes;
    assert.deepEqual([barcode.format, barcode.text], ["MSIPlessey", "80523442"]);
    assert.deepEqual(scanner.scan(image, { formats: "all" }).barcodes, []);
  } finally {
    scanner.dispose();
  }
});

test("Industrial 2 of 5 and Pharmacode are opt-in and read when selected", async () => {
  const draw = (bits) => {
    const width = bits.length * 3 + 120,
      height = 90,
      data = new Uint8Array(width * height).fill(255);
    for (let y = 15; y < 75; y++)
      for (let i = 0; i < bits.length; i++)
        if (bits[i] === "1") data.fill(0, y * width + 60 + i * 3, y * width + 63 + i * 3);
    return { data, width, height, channels: 1, stride: width };
  };
  // Industrial 2 of 5 "4711": bars only (wide 111, narrow 1), narrow spaces.
  const digits = [
    "nnwwn",
    "wnnnw",
    "nwnnw",
    "wwnnn",
    "nnwnw",
    "wnwnn",
    "nwwnn",
    "nnnww",
    "wnnwn",
    "nwnwn",
  ];
  const bar = (wide) => (wide ? "1110" : "10");
  let industrial = bar(true) + bar(true) + bar(false);
  for (const digit of "4711") for (const c of digits[Number(digit)]) industrial += bar(c === "w");
  industrial += "1110101110";
  // Pharmacode 1234: narrow bar 1, wide 111, spaces 00, read left to right.
  const bars = [];
  for (let value = 1234; value > 0;) {
    const wide = value % 2 === 0;
    bars.unshift(wide ? "111" : "1");
    value = (value - (wide ? 2 : 1)) / 2;
  }
  for (const [format, image, text] of [
    ["Industrial25", draw(industrial), "4711"],
    ["Pharmacode", draw(bars.join("00")), "1234"],
  ]) {
    const scanner = await Scanner.create({ formats: format });
    try {
      const [barcode] = scanner.scan(image).barcodes;
      assert.deepEqual([barcode.format, barcode.text], [format, text]);
      assert.deepEqual(scanner.scan(image, { formats: "all" }).barcodes, []);
    } finally {
      scanner.dispose();
    }
  }
});

test("DataBar Limited and Micro QR are read with their presets", async () => {
  // DataBar Limited 0123456789012 (Zint 2.16): element widths from the first bar.
  const widths = [
    1, 1, 1, 6, 3, 2, 1, 1, 1, 4, 1, 1, 1, 2, 1, 1, 1, 2, 1, 1, 1, 1, 2, 1, 1, 2, 2, 1, 1, 3, 3, 2,
    2, 1, 1, 1, 1, 1, 1, 1, 4, 4, 1, 1, 1,
  ];
  const bits = widths.map((w, i) => (i % 2 === 0 ? "1" : "0").repeat(w)).join("");
  const lw = bits.length * 3 + 120,
    lh = 90,
    linear = new Uint8Array(lw * lh).fill(255);
  for (let y = 15; y < 75; y++)
    for (let i = 0; i < bits.length; i++)
      if (bits[i] === "1") linear.fill(0, y * lw + 60 + i * 3, y * lw + 63 + i * 3);
  // Micro QR M1 "12345" (Zint 2.16) at 8 pixels per module with a 4-module margin.
  const rows = [
    "#######.#.#",
    "#.....#.##.",
    "#.###.#.#..",
    "#.###.#....",
    "#.###.#.###",
    "#.....#..##",
    "#######.#..",
    ".........##",
    "##..###..##",
    ".#.#...##..",
    "####.....##",
  ];
  const side = (11 + 8) * 8,
    matrix = new Uint8Array(side * side).fill(255);
  rows.forEach((row, y) => {
    for (let x = 0; x < 11; x++)
      if (row[x] === "#")
        for (let yy = 0; yy < 8; yy++) {
          const at = ((y + 4) * 8 + yy) * side + (x + 4) * 8;
          matrix.fill(0, at, at + 8);
        }
  });
  for (const [format, image, text, family] of [
    ["DataBarLimited", { data: linear, width: lw, height: lh }, "0101234567890128", "DataBar"],
    ["MicroQRCode", { data: matrix, width: side, height: side }, "12345", "QRCode"],
  ]) {
    const gray = { ...image, channels: 1, stride: image.width };
    const scanner = await Scanner.create({ formats: format });
    try {
      const read = (formats) =>
        scanner.scan(gray, { formats }).barcodes.map((b) => [b.format, b.text]);
      assert.deepEqual(read(format), [[format, text]]);
      assert.deepEqual(read("all"), [[format, text]]);
      assert.deepEqual(read(family), []);
    } finally {
      scanner.dispose();
    }
  }
});

test("Extended Code 39, IATA 2 of 5 and Matrix 2 of 5 are opt-in", async () => {
  const draw = (bits) => {
    const width = bits.length * 3 + 120,
      height = 90,
      data = new Uint8Array(width * height).fill(255);
    for (let y = 15; y < 75; y++)
      for (let i = 0; i < bits.length; i++)
        if (bits[i] === "1") data.fill(0, y * width + 60 + i * 3, y * width + 63 + i * 3);
    return { data, width, height, channels: 1, stride: width };
  };
  const patterns = [
    "nnwwn",
    "wnnnw",
    "nwnnw",
    "wwnnn",
    "nnwnw",
    "wnwnn",
    "nwwnn",
    "nnnww",
    "wnnwn",
    "nwnwn",
  ];
  const twoOfFive = (text, format) => {
    const matrix = format !== "IATA25";
    const long = format === "Matrix25";
    const widths = long ? [4, 1, 1, 1, 1, 1] : [1, 1, 1, 1];
    for (const d of text) {
      for (const c of patterns[Number(d)]) {
        widths.push(c === "w" ? 3 : 1);
        if (!matrix) widths.push(1);
      }
      if (matrix) widths.push(1);
    }
    widths.push(...(long ? [4, 1, 1, 1, 1] : [3, 1, 1]));
    return widths.map((w, i) => (i % 2 === 0 ? "1" : "0").repeat(w)).join("");
  };
  // Code 39 "+H+I" (Zint 2.16 `-b 9 -d hi`).
  const extended = "10010110110101001010010010110101001101010010100100101011010011010100101101101";
  for (const [format, image, text] of [
    ["Code39Extended", draw(extended), "hi"],
    ["IATA25", draw(twoOfFive("4711", "IATA25")), "4711"],
    ["Matrix25", draw(twoOfFive("4711", "Matrix25")), "4711"],
    ["Datalogic25", draw(twoOfFive("4711", "Datalogic25")), "4711"],
  ]) {
    const scanner = await Scanner.create({ formats: format });
    try {
      const [barcode] = scanner.scan(image).barcodes;
      assert.deepEqual([barcode.format, barcode.text], [format, text]);
      const all = scanner.scan(image, { formats: "all" }).barcodes.map((b) => b.format);
      assert.deepEqual(all, format === "Code39Extended" ? ["Code39"] : []);
    } finally {
      scanner.dispose();
    }
  }
});

test("an engine trap fails one scan; the next scan starts a fresh engine", async () => {
  const scanner = await Scanner.create({ loadWasm, formats: "EAN13" });
  const { text, image } = fixture();
  // Exports objects are frozen, so the session's reference is replaced instead:
  // the next scan traps as an out-of-memory abort would.
  const host = scanner.host;
  const exports = host.exports;
  for (const trap of [new WebAssembly.RuntimeError("unreachable"), new RangeError("stack")]) {
    host.exports = {
      ...exports,
      tapirscan_scan: () => {
        throw trap;
      },
    };
    assert.throws(
      () => scanner.scan(image),
      (error) => error.name === "ScannerError" && error.code === "engine" && error.cause === trap,
    );
    assert.equal(host.exports, undefined);
    assert.deepEqual(scanner.scan(image).values, [text]);
    assert.notEqual(host.exports, exports);
  }
  // Other errors leave the engine in place.
  assert.throws(() => scanner.scan({ data: new Uint8Array(4), width: 2, height: 2, channels: 1 }));
  assert.deepEqual(scanner.scan(image).values, [text]);
  // A row reader's own failure reaches the caller unchanged and keeps the engine.
  const live = host.exports;
  const failure = new RangeError("canvas too large");
  assert.throws(
    () =>
      host.scanRows(
        { width: 8192, height: 8192, channels: 1 },
        () => {
          throw failure;
        },
        0,
        1,
      ),
    (error) => error === failure,
  );
  assert.equal(host.exports, live);
  assert.deepEqual(scanner.scan(image).values, [text]);
  // A reopen that fails the same way is reported as an engine failure and retried.
  host.exports = {
    ...host.exports,
    tapirscan_scan: () => {
      throw new WebAssembly.RuntimeError("unreachable");
    },
  };
  assert.throws(
    () => scanner.scan(image),
    (error) => error.code === "engine",
  );
  const Instance = WebAssembly.Instance;
  WebAssembly.Instance = function () {
    throw new RangeError("out of memory");
  };
  try {
    assert.throws(
      () => scanner.scan(image),
      (error) => error.code === "engine" && error.cause.message === "out of memory",
    );
  } finally {
    WebAssembly.Instance = Instance;
  }
  assert.deepEqual(scanner.scan(image).values, [text]);
  // A stopped engine stays disposed after dispose().
  host.exports = {
    ...host.exports,
    tapirscan_scan: () => {
      throw new WebAssembly.RuntimeError("unreachable");
    },
  };
  assert.throws(() => scanner.scan(image), /next scan starts a fresh one/);
  scanner.dispose();
  assert.throws(
    () => scanner.scan(image),
    (error) => error.code === "disposed",
  );
});

test("HanXin (format bit 37) is opt-in and read by name", async () => {
  // Version 3 "Hello 123" (Zint 2.16 -b 116 --vers=3 --secure=3 --mask=3).
  const rows = [
    "#######.#.##.##.#...#######",
    "#.......#..#..#.#.#.......#",
    "#.#####.#..##...#.#.#####.#",
    "#.#.....#..##..#........#.#",
    "#.#.###..#.#..#..#..###.#.#",
    "#.#.###..####.#..#..###.#.#",
    "#.#.###.##...#..#.#.###.#.#",
    ".........#####.###.........",
    "...#.############.#.#......",
    ".......#...##.##.##.#.#..#.",
    "..#.######....#.#.#...#.##.",
    "#########.##.#.#.#..#..#.#.",
    "#....#.#..#..###...##..##..",
    "...##.#.#.##..#..#.....#..#",
    ".#....#.###....#########..#",
    "#####..#..##..##.##.#.#..#.",
    "..###.#.##..#.....##.#.#..#",
    "########.##.#..##.#.#.#####",
    "......#.#.#..#..#.####.#...",
    "...........##.##.#.........",
    "#######.#..#.#....#.###.#.#",
    "......#...#..#..#...###.#.#",
    "#####.#....#..#.....###.#.#",
    "....#.#.....##.####.....#.#",
    "###.#.#.#.#..#..#.#.#####.#",
    "###.#.#.#..#....###.......#",
    "###.#.#..##..######.#######",
  ];
  const scale = 4,
    margin = 4,
    side = (rows.length + 2 * margin) * scale,
    data = new Uint8Array(side * side).fill(255);
  rows.forEach((row, y) =>
    [...row].forEach((cell, x) => {
      if (cell !== "#") return;
      for (let yy = 0; yy < scale; yy++) {
        const at = ((y + margin) * scale + yy) * side + (x + margin) * scale;
        data.fill(0, at, at + scale);
      }
    }),
  );
  const image = { data, width: side, height: side, channels: 1, stride: side };
  for (const mode of ["low", "medium", "high"]) {
    for (const formats of ["all", "2D", ["HanXin", "QRCode"]]) {
      const scanner = await Scanner.create({ mode, loadWasm, formats });
      try {
        const read = scanner.scan(image).barcodes.map((b) => [b.format, b.text]);
        assert.deepEqual(read, Array.isArray(formats) ? [["HanXin", "Hello 123"]] : [], mode);
        const only = scanner.scan(image, { formats: "HanXin" }).barcodes.map((b) => b.text);
        assert.deepEqual(only, ["Hello 123"], mode);
      } finally {
        scanner.dispose();
      }
    }
  }
});

test("DotCode (format bit 38) is opt-in and read by name", async () => {
  // "Hello 123" (Zint 2.16 -b 115), one character per dot position.
  const rows = [
    "#.#...#.#...#.#.....#.",
    ".#.....#.#...#.....#.#",
    "..#.....#.#.#.....#.#.",
    ".#.....#...#.#.#...#.#",
    "..#.#.#.#.#.......#...",
    "...#.#.#...#.#.......#",
    "..#.#...#.......#...#.",
    "...#.#...#.....#.#.#.#",
    "#.#.#...#.#...#.....#.",
    ".#.#.......#.#.......#",
    "#...#.#...#.#...#.#...",
    ".#.#.#...#...#.......#",
    "....#.#.#.......#.#...",
    ".....#.#...#...#.#....",
    "#.#.#.#.....#.#.#.#...",
  ];
  const scale = 8,
    margin = 3,
    width = (rows[0].length + 2 * margin) * scale,
    height = (rows.length + 2 * margin) * scale,
    data = new Uint8Array(width * height).fill(255);
  rows.forEach((row, y) =>
    [...row].forEach((cell, x) => {
      if (cell !== "#") return;
      for (let py = 0; py < scale; py++) {
        for (let px = 0; px < scale; px++) {
          const distance = Math.hypot(px + 0.5 - scale / 2, py + 0.5 - scale / 2);
          if (distance <= 0.4 * scale) {
            data[((y + margin) * scale + py) * width + (x + margin) * scale + px] = 0;
          }
        }
      }
    }),
  );
  const image = { data, width, height, channels: 1, stride: width };
  for (const mode of ["low", "medium", "high"]) {
    for (const formats of ["all", "2D", ["DotCode", "QRCode"]]) {
      const scanner = await Scanner.create({ mode, loadWasm, formats });
      try {
        const read = scanner.scan(image).barcodes.map((b) => [b.format, b.text]);
        assert.deepEqual(read, Array.isArray(formats) ? [["DotCode", "Hello 123"]] : [], mode);
        const only = scanner.scan(image, { formats: "DotCode" }).barcodes.map((b) => b.text);
        assert.deepEqual(only, ["Hello 123"], mode);
      } finally {
        scanner.dispose();
      }
    }
  }
});

test("one-shot first-hit options require an object", async () => {
  for (const invalid of [false, 0, [], null]) {
    await assert.rejects(scan(fixture().image, invalid), TypeError);
  }
});

test("first accepted is a per-call choice across all modes", async () => {
  const { image, text } = fixture();
  const data = new Uint8Array(image.data.length * 3).fill(255);
  data.set(image.data);
  data.set(image.data, image.data.length * 2);
  const pair = { ...image, height: image.height * 3, data };
  const blank = { ...image, data: new Uint8Array(image.data.length).fill(255) };
  for (const mode of ["low", "medium", "high"]) {
    const scanner = await Scanner.create({ mode, formats: "retail", loadWasm });
    try {
      const first = { stopAfterFirst: true };
      const all = scanner.scan(pair);
      assert.ok(all.barcodes.length > 0);
      if (mode === "medium") assert.equal(all.barcodes.length, 2);
      const single = scanner.scan(pair, first);
      assert.deepEqual(single.values, [text]);
      assert.deepEqual(scanner.inspect(pair, first).barcodes, single.barcodes);
      assert.deepEqual(scanner.scan(blank, first).values, []);
      assert.deepEqual(scanner.scan(pair, { ...first, formats: "QRCode" }).values, []);
      assert.deepEqual(scanner.scan(pair, { stopAfterFirst: false }).barcodes, all.barcodes);
      for (const invalid of [0, "true", null]) {
        assert.throws(() => scanner.scan(pair, { stopAfterFirst: invalid }), TypeError);
      }
    } finally {
      scanner.dispose();
    }
  }
});
