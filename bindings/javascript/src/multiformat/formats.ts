/** Format groups and validation of format selections. */
import { formatBits, formatGroups, type Format, type FormatGroup } from "./format-registry.js";

export { formatGroups, type Format, type FormatGroup } from "./format-registry.js";
/** Own-property check that works in Chrome 91 (`Object.hasOwn` needs Chrome 93). */
export function hasKey(object: object, key: PropertyKey): boolean {
  return Object.prototype.hasOwnProperty.call(object, key);
}
/** A format, a group of formats, or a list of both. */
export type FormatSelection = Format | FormatGroup | readonly (Format | FormatGroup)[];
export function resolveFormats(input: readonly string[] | string = "common"): Format[] {
  const names: readonly unknown[] = typeof input === "string" ? [input] : input;
  if (!Array.isArray(names) || names.length === 0)
    throw new TypeError("Choose at least one barcode format.");
  const formats = names.flatMap((name): readonly Format[] => {
    if (typeof name !== "string") throw new TypeError("Barcode format must be a string.");
    if (hasKey(formatGroups, name)) return formatGroups[name as FormatGroup];
    if (hasKey(formatBits, name)) return [name as Format];
    throw new TypeError(`Unknown barcode format or group: ${name}. ${hintFor(name)}`);
  });
  return [...new Set(formats)];
}
/** Groups that this version no longer has, and what formats are called elsewhere. */
const otherNames: Record<string, string> = {
  common1d: 'Use ["retail", "Code128", "Code39", "ITF"].',
  linear: 'Use "1D".',
  matrix: 'Use "2D".',
  gs1: 'Use ["extended", "GS1Composite"]; they read codes without GS1 data too.',
  pharmacy: 'Use "PZN" for Germany or "Code32" for Italy.',
  pharmazentralnummer: 'Did you mean "PZN"?',
  italianpharmacode: 'Did you mean "Code32"?',
  aic: 'Did you mean "Code32"?',
  code39fullascii: 'Did you mean "Code39Extended"?',
};
/** The known name that `name` most likely means: `qr`, `EAN-13` and `code_128` are common. */
function hintFor(name: string): string {
  const plain = (text: string) => text.toLowerCase().replaceAll(/[^a-z\d]/g, "");
  const wanted = plain(name);
  if (hasKey(otherNames, wanted)) return otherNames[wanted];
  const known = [...Object.keys(formatGroups), ...Object.keys(formatBits)];
  const meant =
    known.find((each) => plain(each) === wanted) ??
    (wanted && known.find((each) => plain(each).startsWith(wanted)));
  return meant
    ? `Did you mean "${meant}"?`
    : "See https://github.com/kleinicke/tapirscan/blob/main/docs/FORMATS.md#format-matrix";
}
/** Exact 64-bit mask as a number: format bits stay below 2^53, beyond 32-bit operators. */
export function maskFor(formats: readonly Format[]): number {
  let [low, high] = [0, 0];
  for (const format of formats) {
    low |= formatBits[format] % 2 ** 32;
    high |= Math.floor(formatBits[format] / 2 ** 32);
  }
  return (high >>> 0) * 2 ** 32 + (low >>> 0);
}
