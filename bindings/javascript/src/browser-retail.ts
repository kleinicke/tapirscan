// tapirscan/browser/retail: tapirscan/browser for EAN and UPC alone, with a third of the download.
import { BrowserScanner, oneShot, withDefault } from "./browser-scanner.js";
import type * as browser from "./browser-types.js";

export * from "./browser-types.js";

export type RetailFormat = "EAN13" | "EAN8" | "UPCA" | "UPCE";
export type RetailSelection = "retail" | RetailFormat | readonly RetailFormat[];

export interface ScannerOptions extends Omit<browser.ScannerOptions, "formats"> {
  /** The formats to read; defaults to all four, "retail". Others need `tapirscan/browser`. */
  formats?: RetailSelection;
}
export interface ScanOptions extends Omit<browser.ScanOptions, "formats"> {
  /** Formats for this call only; defaults to the scanner's formats. */
  formats?: RetailSelection;
}
export type OneShotOptions = browser.OneShotOptions<ScannerOptions>;

/** The `Scanner` of `tapirscan/browser` for EAN and UPC alone. */
export class Scanner extends BrowserScanner<ScanOptions> {
  constructor(options: ScannerOptions = {}) {
    super(
      withDefault(options, "formats", "retail"),
      // Bundlers emit the worker only for this literal `new Worker(new URL(...), ...)`.
      () => new Worker(new URL("./browser-worker-retail.js", import.meta.url), { type: "module" }),
    );
  }
}

/** Scan one image with a temporary scanner. Reuse a Scanner for several images. */
export const scan = oneShot(Scanner, "scan");

/** Inspect one image with a temporary scanner. Reuse a Scanner for several images. */
export const inspect = oneShot(Scanner, "inspect");
