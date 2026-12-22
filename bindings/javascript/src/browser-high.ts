// tapirscan/browser/high: tapirscan/browser in high mode with only its WASM bundled.
import { BrowserScanner, oneShot, type SingleModeOptions } from "./browser-scanner.js";

export * from "./browser-types.js";
export type {
  SingleModeOptions as ScannerOptions,
  SingleModeOneShotOptions as OneShotOptions,
} from "./browser-scanner.js";

/** tapirscan/browser's Scanner in high mode; bundlers emit only its WASM file. */
export class Scanner extends BrowserScanner {
  constructor(options: SingleModeOptions = {}) {
    super(
      options,
      () => new Worker(new URL("./browser-worker-high.js", import.meta.url), { type: "module" }),
      "high",
    );
  }
}

/** Scan or inspect one image with a temporary scanner. Reuse a Scanner for several images. */
export const { scan, inspect } = oneShot(Scanner);
