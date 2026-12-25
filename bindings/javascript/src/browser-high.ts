// tapirscan/browser/high: tapirscan/browser with High as the default mode.
import * as browser from "./browser.js";
import { withDefault } from "./browser-mode.js";

export * from "./browser.js";

const withMode = withDefault("high");

/** Like `tapirscan/browser`, with `mode: "high"` as the default. */
export class Scanner extends browser.Scanner {
  constructor(options: browser.ScannerOptions = {}) {
    super(withMode(options));
  }
}

export function scan(source: browser.ImageSource, options: browser.OneShotOptions = {}) {
  return browser.scan(source, withMode(options));
}

export function inspect(source: browser.ImageSource, options: browser.OneShotOptions = {}) {
  return browser.inspect(source, withMode(options));
}
