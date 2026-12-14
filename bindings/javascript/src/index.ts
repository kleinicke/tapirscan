import {
  hasKey,
  maskFor,
  resolveFormats,
  type Format,
  type FormatSelection,
} from "./multiformat/formats.js";
import type { ContentKind } from "./content-kind.js";
import { freeze, type ReadonlyDeep } from "./freeze.js";
import { pixelLayout } from "./layout.js";
import { registerRowScan } from "./row-scan.js";
import { type RowReader, RustScannerSession, ScannerError } from "./rust-session.js";
import { wasmSupported } from "./support.js";

export {
  commonFormats,
  commonLinearFormats,
  linearFormats,
  matrixFormats,
  retailFormats,
} from "./multiformat/formats.js";
export type { Format, FormatSelection } from "./multiformat/formats.js";
export type { ContentKind } from "./content-kind.js";
export { ScannerError } from "./rust-session.js";

export type Quad = readonly [
  readonly [number, number],
  readonly [number, number],
  readonly [number, number],
  readonly [number, number],
];
export interface Image {
  readonly data: Uint8Array;
  readonly width: number;
  readonly height: number;
  readonly channels: 1 | 3 | 4;
  readonly stride?: number;
}
export type Mode = "low" | "medium" | "high" | "very-high";
export interface ScanOptions {
  /** Stop once a selected reader accepts a barcode. Defaults to scanning all. */
  stopAfterFirst?: boolean;
  /** Formats for this call only; defaults to the scanner's formats. */
  formats?: FormatSelection;
}
interface RawDiagnostics {
  scan: { barcodes: RawDiagnosticBarcode[]; unfinished: boolean; candidates?: unknown[] };
  localization?: { proposals: { polygon: Quad; score?: number; text?: string }[] };
  searchWindows?: { kind: string; polygon: number[][]; candidateIndex: number }[];
  [key: string]: unknown;
}
interface RawDiagnosticBarcode {
  text: string;
  format: Format | "Unknown";
  polygon: Quad;
  support: number;
  bytes?: number[];
  candidate_indices?: number[];
  gs1?: boolean;
  readerInitialization?: boolean;
  structuredAppend?: StructuredAppend;
  eanAddOn?: string;
  codabarStartStop?: string;
  composite?: Composite;
  [key: string]: unknown;
}
export type DiagnosticBarcode = ReadonlyDeep<RawDiagnosticBarcode>;
export interface UndecodedRegion {
  readonly format: Format | "Unknown";
  readonly polygon: Quad;
}
export interface RegionEvidence {
  readonly proposals: ReadonlyDeep<NonNullable<RawDiagnostics["localization"]>["proposals"]> | null;
  readonly searchWindows: ReadonlyDeep<NonNullable<RawDiagnostics["searchWindows"]>> | null;
  readonly undecoded: readonly UndecodedRegion[];
}
export type Diagnostics = ReadonlyDeep<RawDiagnostics> & { readonly regions: RegionEvidence };
export interface StructuredAppend {
  readonly index: number;
  readonly count: number;
  readonly id?: string;
  readonly parity?: number;
}
/**
 * The parts of a GS1Composite result. `text` starts with the linear symbol's
 * element string, `linearLength` characters long; the 2D component's element
 * string follows, after a GS ("\x1d") unless the linear part ends in a field of
 * predefined length.
 */
export interface Composite {
  /** Format of the linear symbol: an EAN/UPC, DataBar or GS1-128 ("Code128") format. */
  readonly linearFormat: Format;
  readonly linearLength: number;
}
/** One named value; names repeat where the payload repeats them. */
export interface ContentField {
  /** GS1 application identifier such as "01", otherwise a camelCase name such as "ssid". */
  readonly name: string;
  readonly value: string;
}
/** Structured content of the decoded text, with fields in payload order. */
export interface Content {
  readonly kind: ContentKind;
  readonly fields: readonly ContentField[];
}
export interface Barcode {
  /** Payload bytes before character-set interpretation; absent when unavailable. */
  readonly payloadBytes?: readonly number[];
  readonly text: string;
  /** Decoded barcodes always have a known format; only undecoded regions report "Unknown". */
  readonly format: Format;
  /** Reader-specific ranking evidence, not a probability or cross-reader confidence. */
  readonly support: number;
  readonly gs1?: boolean;
  readonly readerInitialization?: boolean;
  readonly structuredAppend?: StructuredAppend;
  readonly eanAddOn?: string;
  /** Codabar start and stop characters (A to D) in reading order, such as "AB"; `text` omits them. Absent for other formats. */
  readonly codabarStartStop?: string;
  /** The linear and 2D parts of a GS1Composite result; absent for other formats. */
  readonly composite?: Composite;
  /** Recognized structure of `text` (GS1 elements, Wi-Fi, contact, payment, ...); absent for plain text. */
  readonly content?: Content;
  readonly polygon: Quad;
  readonly rect: {
    readonly left: number;
    readonly top: number;
    readonly width: number;
    readonly height: number;
  };
}
/** Decoded values and their source-image locations. */
export interface ScanResult {
  readonly barcodes: readonly Barcode[];
  readonly values: readonly string[];
  /** Largest reader-specific support; not a cross-format confidence comparison. */
  readonly best: Barcode | undefined;
}
export interface InspectionResult extends ScanResult {
  readonly image: { readonly width: number; readonly height: number };
  /** Effort mode used; absent for Turbo presets, which report `experimentalTurbo`. */
  readonly mode?: Mode;
  /** @experimental Selected Turbo preset, when requested. */
  readonly experimentalTurbo?: ExperimentalTurbo;
  /** Whole synchronous WASM call time measured by the JavaScript host. */
  readonly elapsedMs: number;
  readonly undecoded: readonly UndecodedRegion[];
  readonly diagnostics: Diagnostics;
}
export type EanAddOnPolicy = "ignore" | "read" | "require";
export type ExperimentalTurbo = 2 | 4 | 8 | 16;
export interface ScannerOptions {
  mode?: Mode;
  /** @experimental Targets faster 1D scanning, not 2D speedups. May change in minor releases. */
  experimentalTurbo?: ExperimentalTurbo;
  /** Optional EAN/UPC supplement policy, fixed at creation. */
  eanAddOnPolicy?: EanAddOnPolicy;
  formats?: FormatSelection;
  /** Directory containing the packaged WASMs; relative to the page or worker in browsers. */
  wasmBaseUrl?: string | URL;
  /** Advanced loader, receiving URLs resolved against wasmBaseUrl. */
  loadWasm?: (url: URL) => Promise<ArrayBuffer>;
}
export type PixelImage = Image | Pick<ImageData, "data" | "width" | "height">;

interface PreparedImage {
  data: Uint8Array;
  width: number;
  height: number;
  channels: 1 | 3 | 4;
  stride: number;
}
type WireBarcode = Barcode;
interface WireResult {
  barcodes: WireBarcode[];
  undecoded: { format?: Format | null; polygon: Quad }[];
  image: { width: number; height: number };
  mode: Mode;
  elapsedMs: number;
  debug?: RawDiagnostics;
}

const modes: Record<Mode, { id: number; file: string }> = {
  low: { id: 0, file: "low.wasm" },
  medium: { id: 1, file: "medium.wasm" },
  high: { id: 2, file: "high.wasm" },
  "very-high": { id: 3, file: "very-high.wasm" },
};
const turboFiles: Record<ExperimentalTurbo, string> = {
  2: "experimental-turbo2.wasm",
  4: "experimental-turbo4.wasm",
  8: "experimental-turbo8.wasm",
  16: "experimental-turbo16.wasm",
};
const addOnPolicies: Record<EanAddOnPolicy, number> = { ignore: 0, read: 1, require: 2 };

function pixels(image: PixelImage): PreparedImage {
  const { data, width, height, channels, stride } = pixelLayout(image);
  return {
    data: new Uint8Array(data.buffer, data.byteOffset, data.byteLength),
    width,
    height,
    channels,
    stride,
  };
}

// The package's wasm/ directory. Bundlers (Turbopack, webpack, Vite) resolve
// `new URL("literal", import.meta.url)` as a file and fail on a directory; browser
// bundles load WASM through tapirscan/browser's static per-file URLs instead.
// A module inlined into a blob: or data: worker cannot tell where the package is.
function packagedWasm(): URL | undefined {
  const url = new URL(import.meta.url);
  if (url.protocol === "blob:" || url.protocol === "data:") return undefined;
  url.pathname = url.pathname.replace(/[^/]*\/[^/]*$/, "wasm/");
  return url;
}

// Relative URLs resolve against the page or worker in browsers and the module in
// Node. A blob: URL cannot be a base, so a blob: worker resolves against its origin.
function relativeBase(): string {
  if (typeof location === "undefined") return import.meta.url;
  return location.protocol === "blob:" ? `${location.origin}/` : location.href;
}

// Bound retained WASM bytes across stable modes, experimental presets and custom URLs.
const wasmLoads = new Map<string, Promise<ArrayBuffer>>();
function loadDefault(url: URL): Promise<ArrayBuffer> {
  const key = url.href;
  const cached = wasmLoads.get(key);
  if (cached) return cached;
  const pending = readWasm(url).catch((error: unknown) => {
    if (wasmLoads.get(key) === pending) wasmLoads.delete(key);
    throw error;
  });
  wasmLoads.set(key, pending);
  if (wasmLoads.size > 4) {
    const oldest = wasmLoads.keys().next().value;
    if (oldest !== undefined) wasmLoads.delete(oldest);
  }
  return pending;
}
async function readWasm(url: URL): Promise<ArrayBuffer> {
  if (url.protocol === "file:") {
    const nodeFs = "node:fs/promises";
    const fs = (await import(/* @vite-ignore */ nodeFs)) as {
      readFile: (url: URL) => Promise<Uint8Array>;
    };
    return new Uint8Array(await fs.readFile(url)).buffer;
  }
  const response = await fetch(url);
  if (!response.ok) throw new Error(`WASM load failed: ${String(response.status)}`);
  return response.arrayBuffer();
}
function wireResult(value: unknown): WireResult {
  if (
    value === null ||
    typeof value !== "object" ||
    !("barcodes" in value) ||
    !Array.isArray(value.barcodes) ||
    !("undecoded" in value) ||
    !Array.isArray(value.undecoded) ||
    !("image" in value) ||
    value.image === null ||
    typeof value.image !== "object" ||
    !("mode" in value) ||
    typeof value.mode !== "string" ||
    !hasKey(modes, value.mode)
  )
    throw new ScannerError("invalid_output", "Scanner returned an invalid result");
  return value as WireResult;
}
function publicResult(
  raw: WireResult,
  elapsedMs: number,
  experimentalTurbo?: ExperimentalTurbo,
): InspectionResult {
  if (!raw.debug) throw new ScannerError("invalid_output", "Scanner omitted requested diagnostics");
  const barcodes = raw.barcodes;
  const undecoded = raw.undecoded.map(({ format, polygon }) => ({
    format: format ?? ("Unknown" as const),
    polygon,
  }));
  const regions = {
    proposals: raw.debug.localization?.proposals ?? null,
    searchWindows: raw.debug.searchWindows ?? null,
    undecoded,
  };
  return freeze({
    barcodes,
    values: barcodes.map((b) => b.text),
    best: bestOf(barcodes),
    image: raw.image,
    ...(experimentalTurbo === undefined ? { mode: raw.mode } : { experimentalTurbo }),
    elapsedMs,
    undecoded,
    diagnostics: { ...raw.debug, regions },
  });
}

/** A reusable scanner. Results own their data and remain valid after later scans or disposal. */
export class Scanner {
  private constructor(
    private readonly host: RustScannerSession,
    /** Effort mode, fixed at creation; undefined for Turbo presets. */
    readonly mode: Mode | undefined,
    private readonly configuredFormats: readonly Format[],
    private readonly addOnPolicy: EanAddOnPolicy,
    /** @experimental Selected Turbo preset, fixed at creation. */
    readonly experimentalTurbo?: ExperimentalTurbo,
  ) {
    Object.freeze(configuredFormats);
    // The browser worker streams large decoded images through this internal path.
    registerRowScan(this, (image, read, options, inspect) => {
      // Time spent producing rows (decoding, reading the canvas) is not scan time,
      // so elapsedMs matches inspecting the same pixels as one buffer.
      let reading = 0;
      const timedRead: RowReader = (y, count, target) => {
        const readStart = performance.now();
        try {
          read(y, count, target);
        } finally {
          reading += performance.now() - readStart;
        }
      };
      const start = performance.now();
      const raw = this.host.scanRows(image, timedRead, ...scanArguments(options, inspect));
      return inspect
        ? publicResult(
            wireResult(raw),
            Math.max(0, performance.now() - start - reading),
            this.experimentalTurbo,
          )
        : scanResult(raw);
    });
  }
  /** Default formats, fixed at creation; individual scans may override them. */
  get formats(): readonly Format[] {
    return this.configuredFormats;
  }
  get eanAddOnPolicy(): EanAddOnPolicy {
    return this.addOnPolicy;
  }

  static async create(options: ScannerOptions = {}): Promise<Scanner> {
    validateOptionsObject(options, "scanner");
    for (const key of Object.keys(options))
      if (
        ![
          "mode",
          "experimentalTurbo",
          "formats",
          "wasmBaseUrl",
          "loadWasm",
          "eanAddOnPolicy",
        ].includes(key)
      )
        throw new TypeError(`Unknown scanner option: ${key}`);
    const turbo = options.experimentalTurbo;
    if (turbo !== undefined) {
      if (typeof turbo !== "number" || !hasKey(turboFiles, turbo))
        throw new TypeError("experimentalTurbo must be 2, 4, 8 or 16");
      if (options.mode !== undefined)
        throw new TypeError("Choose mode or experimentalTurbo, not both");
      if (options.eanAddOnPolicy !== undefined && options.eanAddOnPolicy !== "ignore")
        throw new TypeError('experimentalTurbo requires eanAddOnPolicy: "ignore"');
    }
    // Only undefined or a supported string: null or objects that stringify to a mode are errors.
    if (
      options.mode !== undefined &&
      (typeof options.mode !== "string" || !hasKey(modes, options.mode))
    )
      throw new TypeError("Unknown scanner mode");
    const mode = turbo === undefined ? (options.mode ?? "medium") : "low";
    const formats = resolveFormats(options.formats);
    const addOnPolicy = options.eanAddOnPolicy === undefined ? "ignore" : options.eanAddOnPolicy;
    if (typeof addOnPolicy !== "string" || !hasKey(addOnPolicies, addOnPolicy))
      throw new TypeError('eanAddOnPolicy must be "ignore", "read" or "require"');
    if (options.loadWasm !== undefined && typeof options.loadWasm !== "function")
      throw new TypeError("loadWasm must be a function");
    if (
      options.wasmBaseUrl !== undefined &&
      typeof options.wasmBaseUrl !== "string" &&
      !(options.wasmBaseUrl instanceof URL)
    )
      throw new TypeError("wasmBaseUrl must be a string or URL");
    // Checked before loading, so an unsupported runtime downloads nothing.
    if (!wasmSupported())
      throw new ScannerError(
        "unsupported",
        "Tapirscan needs WebAssembly SIMD, which this runtime lacks",
      );
    let base: URL | undefined;
    try {
      base =
        options.wasmBaseUrl === undefined
          ? (packagedWasm() ?? (options.loadWasm && new URL(relativeBase())))
          : new URL(options.wasmBaseUrl, relativeBase());
    } catch {
      base = undefined;
    }
    if (base === undefined)
      throw new TypeError(
        options.wasmBaseUrl === undefined
          ? "Tapirscan cannot locate its WASM files from a blob: or data: URL; set an absolute wasmBaseUrl or loadWasm"
          : "wasmBaseUrl cannot be resolved here; use an absolute URL",
      );
    if (!base.pathname.endsWith("/")) base.pathname += "/";
    const selected = modes[mode];
    const bytes = await (options.loadWasm ?? loadDefault)(
      new URL(turbo === undefined ? selected.file : turboFiles[turbo], base),
    );
    const host = await RustScannerSession.create(
      bytes,
      selected.id,
      maskFor(formats),
      addOnPolicies[addOnPolicy],
      turbo,
    );
    // Turbo presets run in the Low engine slot but have no effort mode of their own.
    return new Scanner(host, turbo === undefined ? mode : undefined, formats, addOnPolicy, turbo);
  }

  /** Decode barcodes with positions. Use inspect() for diagnostic evidence. */
  scan(inputImage: PixelImage, options: ScanOptions = {}): ScanResult {
    return scanResult(this.host.scan(pixels(inputImage), ...scanArguments(options, false)));
  }

  /** Inspect barcodes, unread regions, timing and engine diagnostics. */
  inspect(inputImage: PixelImage, options: ScanOptions = {}): InspectionResult {
    const start = performance.now();
    const raw = wireResult(this.host.scan(pixels(inputImage), ...scanArguments(options, true)));
    return publicResult(raw, performance.now() - start, this.experimentalTurbo);
  }

  /** Release the WASM session. Repeated disposal is safe; scanning afterward fails. */
  dispose(): void {
    this.host.dispose();
  }
}

function validateOptionsObject(input: unknown, kind: "scan" | "scanner"): void {
  if (input === null || typeof input !== "object" || Array.isArray(input))
    throw new TypeError(`Invalid ${kind} options`);
}

/** Validate once for direct, worker, and row-streamed scans. Zero keeps the configured formats. */
function scanArguments(options: ScanOptions, inspect: boolean): [flags: number, formats: number] {
  validateOptionsObject(options, "scan");
  for (const key of Object.keys(options))
    if (key !== "formats" && key !== "stopAfterFirst")
      throw new TypeError(`Unknown scan option: ${key}`);
  const first = options.stopAfterFirst;
  if (first !== undefined && typeof first !== "boolean")
    throw new TypeError("stopAfterFirst must be a boolean");
  return [
    (inspect ? 2 : 0) | (first ? 4 : 0),
    options.formats === undefined ? 0 : maskFor(resolveFormats(options.formats)),
  ];
}

function scanResult(raw: unknown): ScanResult {
  if (
    raw === null ||
    typeof raw !== "object" ||
    !("barcodes" in raw) ||
    !Array.isArray(raw.barcodes)
  )
    throw new ScannerError("invalid_output", "Scanner returned an invalid barcode list");
  const barcodes = raw.barcodes as Barcode[];
  return freeze({
    barcodes,
    values: barcodes.map((barcode) => barcode.text),
    best: bestOf(barcodes),
  });
}

/** Highest support, keeping the first read on ties; undefined when empty. */
function bestOf(barcodes: readonly Barcode[]): Barcode | undefined {
  let winner: Barcode | undefined;
  for (const barcode of barcodes) if (!winner || barcode.support > winner.support) winner = barcode;
  return winner;
}

/** Scan one image with automatic cleanup. Reuse Scanner for a stream of images. */
export async function scan(
  image: PixelImage,
  options: ScannerOptions & ScanOptions = {},
): Promise<ScanResult> {
  validateOptionsObject(options, "scanner");
  const { stopAfterFirst, ...configuration } = options;
  const scanner = await Scanner.create(configuration);
  try {
    return scanner.scan(image, { stopAfterFirst });
  } finally {
    scanner.dispose();
  }
}

/** Inspect one image with automatic cleanup. */
export async function inspect(
  image: PixelImage,
  options: ScannerOptions & ScanOptions = {},
): Promise<InspectionResult> {
  validateOptionsObject(options, "scanner");
  const { stopAfterFirst, ...configuration } = options;
  const scanner = await Scanner.create(configuration);
  try {
    return scanner.inspect(image, { stopAfterFirst });
  } finally {
    scanner.dispose();
  }
}
