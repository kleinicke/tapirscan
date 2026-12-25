// tapirscan/browser: the core API, run in a bundled worker, for browser image sources.
import { BrowserScanner, oneShot, type ScannerOptions } from "./browser-scanner.js";

export * from "./browser-types.js";
export { formatGroups } from "./multiformat/formats.js";

/**
 * A reusable scanner running in a dedicated worker, so scanning never blocks the
 * page. Construction is synchronous and starts loading in the background; during
 * server rendering it does nothing. Inputs and options are captured when a call
 * starts, and calls reach the worker in call order. Results are deeply frozen and
 * survive disposal. Call dispose() when done to stop the worker.
 */
export class Scanner extends BrowserScanner {
  constructor(options: ScannerOptions = {}) {
    super(
      options,
      // Bundlers emit the worker only for this literal `new Worker(new URL(...), ...)`.
      () => new Worker(new URL("./browser-worker.js", import.meta.url), { type: "module" }),
    );
  }
}

/** Scan one image with a temporary scanner. Reuse a Scanner for several images. */
export const scan = oneShot(Scanner, "scan");

/** Inspect one image with a temporary scanner. Reuse a Scanner for several images. */
export const inspect = oneShot(Scanner, "inspect");
