// tapirscan/browser/low: tapirscan/browser with Low as the default mode.
import * as browser from "./browser.js";
import { withDefault } from "./browser-mode.js";

export * from "./browser.js";

const withMode = withDefault("low");

/** Like `tapirscan/browser`, with `mode: "low"` as the default. */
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
