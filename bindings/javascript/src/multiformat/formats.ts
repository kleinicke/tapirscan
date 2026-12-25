/** Format presets and validation of format selections. */
import {
  commonFormats,
  commonLinearFormats,
  formatBits,
  gs1Formats,
  linearFormats,
  matrixFormats,
  retailFormats,
  type Format,
} from "./format-registry.js";

export {
  commonFormats,
  commonLinearFormats,
  formatBits,
  gs1Formats,
  linearFormats,
  matrixFormats,
  retailFormats,
  type Format,
};
/** Own-property check that works in Chrome 91 (`Object.hasOwn` needs Chrome 93). */
export function hasKey(object: object, key: PropertyKey): boolean {
  return Object.prototype.hasOwnProperty.call(object, key);
}
export type FormatGroup = "retail" | "common1D" | "common" | "1D" | "2D" | "gs1" | "all";
/** A format, a group of formats, or a list of both. */
export type FormatSelection = Format | FormatGroup | readonly (Format | FormatGroup)[];
const formatGroups: Record<FormatGroup, readonly Format[]> = {
  retail: retailFormats,
  common1D: commonLinearFormats,
  common: commonFormats,
  "1D": linearFormats,
  "2D": matrixFormats,
  gs1: gs1Formats,
  all: [...linearFormats, ...matrixFormats],
};
export function resolveFormats(input: readonly string[] | string = "common"): Format[] {
  const names: readonly unknown[] = typeof input === "string" ? [input] : input;
  if (!Array.isArray(names) || names.length === 0)
    throw new TypeError("Choose at least one barcode format.");
  const formats = names.flatMap((name): readonly Format[] => {
    if (typeof name !== "string") throw new TypeError("Barcode format must be a string.");
    if (hasKey(formatGroups, name)) return formatGroups[name as FormatGroup];
    if (hasKey(formatBits, name)) return [name as Format];
    throw new TypeError(`Unsupported barcode format or preset: ${name}`);
  });
  return [...new Set(formats)];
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
