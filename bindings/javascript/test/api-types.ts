// Compile-time consumer contract. This function is never executed.
import {
  scan,
  Scanner,
  type Barcode,
  type Format,
  type InspectionResult,
  type PixelImage,
  type ScanResult,
  type ScannerOptions,
} from "../dist/index.js";

export async function consumer(data: Uint8Array, imageData: ImageData) {
  const image: PixelImage = { data, width: 640, height: 480, channels: 1 };
  const scanner = await Scanner.create({
    mode: "high",
    formats: "1D",
    eanAddOnPolicy: "read",
    wasmBaseUrl: "/engines/",
  });
  try {
    const scanResult: ScanResult = scanner.scan(image);
    const barcodes: readonly Barcode[] = scanResult.barcodes;
    console.log(barcodes.length);
    const first: Barcode | undefined = scanResult.best;
    // Decoded barcodes always have a known format.
    const format: Format | undefined = first?.format;
    console.log(format);
    console.log(first?.text);
    // @ts-expect-error Ordinary scans do not collect diagnostics.
    console.log(scanResult.diagnostics);
    // @ts-expect-error Inspection is a separate operation.
    scanner.scan(image, { debug: true });
    const result: InspectionResult = scanner.inspect(image, {});
    const best: Barcode | undefined = result.best;
    const values: readonly string[] = result.values;
    const formats = scanner.formats;
    for (const region of result.undecoded) {
      // @ts-expect-error Undecoded regions have no decoded text.
      region.text = "decoded";
      // @ts-expect-error Region geometry is immutable.
      region.polygon[0][0] = 0;
      const seen: Format | undefined = region.format;
      console.log(seen);
    }
    // @ts-expect-error Supplement policy is fixed at creation.
    scanner.eanAddOnPolicy = "ignore";
    // @ts-expect-error No per-call supplement policy.
    scanner.inspect(image, { eanAddOnPolicy: "require" });
    // @ts-expect-error Invalid supplement policy.
    await scan(image, { eanAddOnPolicy: "Read" });
    const size: { readonly width: number; readonly height: number } = scanResult.imageSize;
    console.log(size);
    const bytes: readonly number[] | undefined = best?.payloadBytes;
    if (bytes) {
      // @ts-expect-error Original payload bytes remain immutable.
      bytes[0] = 0;
    }
    // @ts-expect-error Creation formats remain immutable.
    formats[0] = "QRCode";
    await scan(imageData, { formats: ["EAN13"] });
    await scan(imageData, { formats: ["extended", "DotCode"] });
    // @ts-expect-error Neither a format nor a group.
    await scan(imageData, { formats: ["gs2"] });
    // @ts-expect-error Results are immutable, including nested coordinates.
    result.barcodes[0].polygon[0][0] = 0;
    // @ts-expect-error Derived values cannot drift through caller mutation.
    result.values[0] = "changed";
    // @ts-expect-error Select one read through result.best.
    scanner.inspect(image, { multiple: false });
    // @ts-expect-error There is one diagnostic option.
    scanner.inspect(image, { includeRegions: true });
    scanner.inspect(image, { formats: "EAN13" });
    // @ts-expect-error Removed in 1.3.0.
    scanner.inspect(image, { extendedBudget: true });
    const support: number | undefined = best?.support;
    const append: number | undefined = best?.structuredAppend?.index;
    const startStop: string | undefined = best?.codabarStartStop;
    const identifier: string | undefined = best?.symbologyIdentifier;
    if (best?.structuredAppend) {
      // @ts-expect-error Metadata remains immutable.
      best.structuredAppend.index = 2;
    }
    return { best, values, support, append, startStop, identifier };
  } finally {
    scanner.dispose();
  }
}

export interface ApplicationOptions extends ScannerOptions {
  label: string;
}

// tapirscan/browser: synchronous construction, promise results, browser sources.
import {
  scan as scanSource,
  Scanner as BrowserScanner,
  type InspectionResult as BrowserResult,
  type ScanResult as BrowserScanResult,
} from "../dist/browser.js";

export async function browserConsumer(file: File, video: HTMLVideoElement, image: PixelImage) {
  const scanner = new BrowserScanner({ mode: "low", formats: "retail" });
  try {
    await scanner.ready;
    const fromFile: BrowserScanResult = await scanner.scan(file);
    const fromVideo: BrowserResult = await scanner.inspect(video, { formats: "EAN13" });
    const fromPixels: BrowserScanResult = await scanSource(image, { formats: "EAN13" });
    await scanSource(image, { transfer: true, mode: "low" });
    // @ts-expect-error Results are frozen.
    fromFile.barcodes[0].text = "changed";
    // @ts-expect-error Functions cannot reach the worker; use the core entry.
    new BrowserScanner({ loadWasm: () => Promise.resolve(new ArrayBuffer(0)) });
    // @ts-expect-error Scans need an image source.
    await scanner.scan("photo.png");
    return [fromFile.best?.text, fromVideo.values, fromPixels.barcodes.length];
  } finally {
    scanner.dispose();
  }
}

// tapirscan/browser/low and tapirscan/camera: another default mode, any scanner.
import {
  Scanner as LowScanner,
  scan as scanLow,
  type OneShotOptions as LowOneShotOptions,
  type ScannerOptions as LowOptions,
} from "../dist/browser-low.js";
import { CameraScanner } from "../dist/camera.js";

export async function cameraConsumer(video: HTMLVideoElement, image: PixelImage) {
  const scanner = new LowScanner({ formats: ["EAN13", "QRCode"] });
  new LowScanner({ mode: "medium" });
  await scanLow(image, { transfer: true });
  const options: LowOptions = { formats: "1D" };
  const oneShot: LowOneShotOptions = { ...options, transfer: true };
  await scanLow(image, oneShot);
  new LowScanner(options);
  const values: string[][] = [];
  const camera = new CameraScanner(video, scanner, {
    onScan: (result) => values.push([...result.values]),
    onError: (error: Error) => error.message,
    scanOptions: { formats: "EAN13" },
    constraints: { width: { ideal: 640 } },
    autoFocus: true,
  });
  // Scanners of every entry fit.
  new CameraScanner(video, new BrowserScanner());
  const detected: string[] = [];
  new CameraScanner(video, scanner, {
    onDetect: (barcode) => detected.push(barcode.text),
    confirmations: 2,
    scanInterval: 200,
    region: { left: 0.1, top: 0.3, width: 0.8, height: 0.4 },
  });
  const started: boolean = await camera.start({ facingMode: "user" });
  const cameras: MediaDeviceInfo[] = await CameraScanner.cameras();
  await camera.start({ deviceId: cameras[0]?.deviceId });
  const torch: boolean = camera.torchAvailable && (await camera.setTorch(true));
  const focus: boolean = camera.continuousFocusAvailable && (await camera.setContinuousFocus());
  const range = camera.zoomRange;
  const zoomed: boolean = range ? await camera.setZoom(range.min) : false;
  const zoom: number | undefined = camera.zoom;
  const track: MediaStreamTrack | undefined = camera.track;
  camera.stop();
  scanner.dispose();
  return [started, torch, focus, zoomed, zoom, track, camera.running, values, detected];
}

// tapirscan/browser/retail: the same names with EAN and UPC alone.
import {
  Scanner as RetailScanner,
  scan as scanRetail,
  type OneShotOptions as RetailOneShotOptions,
  type RetailFormat,
  type ScannerOptions as RetailOptions,
  type ScanResult as RetailResult,
} from "../dist/browser-retail.js";

export async function retailConsumer(video: HTMLVideoElement, image: PixelImage) {
  const formats: RetailFormat[] = ["EAN13", "UPCA"];
  const options: RetailOptions = { mode: "low", formats, eanAddOnPolicy: "read" };
  const oneShot: RetailOneShotOptions = { ...options, transfer: true };
  const result: RetailResult = await scanRetail(image, oneShot);
  // @ts-expect-error Its WASM file has no QR Code reader.
  new RetailScanner({ formats: ["EAN13", "QRCode"] });
  // @ts-expect-error Nor one for a wider group.
  await scanRetail(image, { formats: "common" });
  const scanner = new RetailScanner({ formats: "retail" });
  await scanner.scan(image, { formats: "UPCE", transfer: true });
  // @ts-expect-error Nor for one call.
  await scanner.inspect(image, { formats: "QRCode" });
  return [result.values, new CameraScanner(video, scanner)];
}

// tapirscan/support and a worker started by the application.
import { browserSupported, wasmSupported } from "../dist/support.js";

export function workerConsumer(): boolean {
  const scanner = new LowScanner({
    wasmBaseUrl: new URL("tapirscan/", document.baseURI),
    worker: () => new Worker(new URL("./scanner.worker.js", import.meta.url), { type: "module" }),
  });
  // @ts-expect-error The worker option takes a function, not a URL.
  new LowScanner({ worker: "./scanner.worker.js" });
  scanner.dispose();
  return browserSupported() && wasmSupported();
}

// A workflow can consume camera or photo results without owning the scanner.
import { ScanSession, type ScanEntry } from "tapirscan/session";
export function sessionConsumer(barcode: import("../dist/index.js").Barcode) {
  const session = new ScanSession({ mode: "list" });
  const accepted: boolean = session.accept(barcode);
  session.accept(barcode, { repeat: true });
  const entries: readonly ScanEntry[] = session.entries;
  // @ts-expect-error Snapshot entries are immutable.
  entries[0].quantity = 2;
  // @ts-expect-error Workflows do not imply automatic physical-object counting.
  new ScanSession({ mode: "count" });
  session.undo();
  const finished: readonly ScanEntry[] = session.finish();
  session.reset();
  return { accepted, entries, finished, mode: session.mode };
}

import { CameraControls, type CameraFocusPoint } from "tapirscan/camera";
export async function ownedCameraConsumer(track: MediaStreamTrack) {
  const controls = new CameraControls(track);
  const point: CameraFocusPoint = { x: 0.25, y: 0.75 };
  if (controls.pointFocusAvailable) await controls.focusAt(point);
  await controls.setContinuousFocus();
  controls.dispose();
}

import type { RandomSceneSpec, SceneCode, SceneOptions, SceneTruth } from "tapirscan/write";
export function sceneConsumer(truth: SceneTruth) {
  const code: SceneCode = {
    format: "QRCode",
    data: "x",
    at: [100, 100],
    occluders: [{ kind: "finger", at: [0.5, 0.5], size: 2 }],
    specular: { strength: 0.3, position: 0, width: 0.3 },
    bottle: { color: "285a32", cap: "ffffff" },
    grain: 0.2,
    roughEdges: 0.2,
    fade: 0.2,
  };
  // @ts-expect-error The old name is gone.
  const old: SceneCode = { format: "QRCode", data: "x", at: [0, 0], occlude: 1 };
  // @ts-expect-error A scene draws nothing: a code needs its position.
  const floating: SceneCode = { format: "QRCode", data: "x" };
  // @ts-expect-error The random options belong to randomScene().
  const drawn: SceneCode = { format: "QRCode", data: "x", at: [0, 0], random: 0.5 };
  const spec: RandomSceneSpec = {
    width: 400,
    height: 300,
    seed: 2n ** 64n - 1n,
    random: 0.6,
    effects: { noise: [1, 3], blur: "auto", glare: { strength: 0.3, x: 0.5, y: 0.5, radius: 0.2 } },
    codes: [
      {
        format: "QRCode",
        data: "x",
        tilt: ["auto", [-20, 20]],
        curve: [0, 30],
        occluders: [1, 2],
        specular: { strength: [0.3, 0.6] },
      },
    ],
  };
  const exact: SceneOptions = {
    width: 1,
    height: 1,
    seed: "18446744073709551615",
    channels: 4,
    codes: [code],
  };
  const outline: [number, number][] = truth.outline;
  const covered: number = truth.covered;
  return { code, old, floating, drawn, spec, exact, outline, covered };
}

import type { RenderOptions, Writer } from "tapirscan/write";
export async function styleConsumer(writer: Writer): Promise<unknown> {
  const options: RenderOptions = {
    moduleShape: "dots",
    eyeShape: "circle",
    eyeColor: "#cc0000",
    logo: { image: { width: 2, height: 2, data: new Uint8Array(16) }, size: 0.2, round: true },
  };
  writer.svg("QRCode", "x", options);
  // @ts-expect-error Unknown shape.
  const bad: RenderOptions = { moduleShape: "hexagon" };
  // @ts-expect-error verify chooses the scale itself.
  await writer.verify("QRCode", "x", { moduleSize: 3 });
  const result = await writer.verify("QRCode", "x", options);
  const first: { moduleSize: number; rotate: number; blur: boolean; reason: string } | undefined =
    result.failures[0];
  return {
    bad,
    first,
    eye: result.contrast.eye,
    ok: result.ok,
    passed: result.passed,
    tried: result.tried,
  };
  return result;
}

import type { PayloadBuilders, SwissQrPayload, WifiPayload } from "tapirscan/write";
export function payloadConsumer(writer: Writer): string[] {
  const p: PayloadBuilders = writer.payload;
  const wifi: WifiPayload = { ssid: "Cafe", password: "correct horse", hidden: true };
  // @ts-expect-error Unknown security type.
  const bad: WifiPayload = { ssid: "x", security: "WPA3" };
  // @ts-expect-error The creditor is mandatory.
  const noCreditor: SwissQrPayload = { iban: "CH4431999123000889012", currency: "CHF" };
  writer.svg("QRCode", p.wifi(wifi));
  writer.svg(
    "QRCode",
    p.swissQr({
      iban: "CH4431999123000889012",
      currency: "CHF",
      creditor: {
        name: "A",
        street: "B",
        buildingNumber: "1",
        postalCode: "2501",
        town: "Biel",
        country: "CH",
      },
    }),
    { variant: "SwissQR", swissCross: true },
  );
  return [bad.ssid, noCreditor.iban, p.tel("+41446681800")];
}
