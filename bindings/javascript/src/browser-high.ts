// tapirscan/browser/high: tapirscan/browser with High as the default mode.
import * as browser from "./browser.js";
import { oneShot, withDefault } from "./browser-scanner.js";

export * from "./browser.js";

/** Like `tapirscan/browser`, with `mode: "high"` as the default. */
export class Scanner extends browser.Scanner {
  constructor(options: browser.ScannerOptions = {}) {
    super(withDefault(options, "mode", "high"));
  }
}

/** Scan one image with a temporary scanner. Reuse a Scanner for several images. */
export const scan = oneShot(Scanner, "scan");

/** Inspect one image with a temporary scanner. Reuse a Scanner for several images. */
export const inspect = oneShot(Scanner, "inspect");
