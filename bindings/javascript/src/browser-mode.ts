// The one difference of tapirscan/browser/low and /high from tapirscan/browser.
import type { Mode, ScannerOptions } from "./browser.js";

/** Fills in `mode` where the caller gave none; leaves invalid options for the scanner to refuse. */
export const withDefault =
  (mode: Mode) =>
  <O extends ScannerOptions>(options: O): O => {
    const input: unknown = options;
    const valid = input !== null && typeof input === "object" && !Array.isArray(input);
    return valid && options.mode === undefined ? { ...options, mode } : options;
  };
