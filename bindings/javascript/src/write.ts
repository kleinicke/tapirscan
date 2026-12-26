// tapirscan/write: barcode generation and synthetic test images.
//
// A separate, import-free WASM module (wasm/write.wasm); loading it never loads
// the reader. Requests cross the boundary as `key=value` lines (see
// writer/abi/src/lib.rs) and results come back as JSON plus a byte buffer.
// Only verify() loads the scanner, on demand; importing this module never does.

import type { ScannerOptions } from "./index.js"; // types only: the scanner loads in verify()
import { payloadBuilders, type PayloadBuilders } from "./write-payload.js";
import { WRITE_ABI_VERSION, type WriteErrorCode, type WriteFormat } from "./write-registry.js";

export { writeFormats, type WriteErrorCode, type WriteFormat } from "./write-registry.js";
export type * from "./write-payload.js";

/**
 * Every failure of the writer: a rejected payload or option, from the encoder
 * or from this binding's own checks, with a stable `code`.
 */
export class WriteError extends Error {
  override name = "WriteError";
  constructor(
    readonly code: WriteErrorCode,
    message: string,
  ) {
    super(message);
  }
}

/** Binding-side checks report the same code as the library's. */
const invalid = (message: string) => new WriteError("invalid_option", message);

/**
 * Application variant of a base format (case-insensitive; `"NVE18"` is an
 * alias of `"SSCC18"`). The symbol keeps the base format: ITF14, Leitcode and
 * Identcode over ITF; LOGMARS and VIN over Code39; UPUS10, DPD, SSCC18 and
 * EAN14 over Code128; HIBC over Code39, Code128, DataMatrix, QRCode, PDF417,
 * MicroPDF417 and Aztec; UPNQR, SwissQR and EPCQR over QRCode (payment
 * payloads from {@link Writer.payload}; they fix error correction level M and
 * check the size limit and the text's start); Mailmark2D over DataMatrix;
 * Truncated, Stacked and StackedOmni over DataBar; Rune over Aztec.
 */
export type WriteVariant =
  | "ITF14"
  | "Leitcode"
  | "Identcode"
  | "LOGMARS"
  | "VIN"
  | "UPUS10"
  | "HIBC"
  | "DPD"
  | "SSCC18"
  | "EAN14"
  | "UPNQR"
  | "SwissQR"
  | "EPCQR"
  | "Mailmark2D"
  | "Truncated"
  | "Stacked"
  | "StackedOmni"
  | "Rune";

/** Payload: text (encoded as UTF-8) or raw bytes. */
export type Payload = string | Uint8Array;

/**
 * Encoder options. Ranges, and for `ecc`, `rows` and `columns` the unit,
 * depend on the format; setting a field the format (or variant) does not use
 * throws instead of being ignored.
 */
export interface SymbolOptions {
  /**
   * Error correction: QR `"L"`, `"M"`, `"Q"` or `"H"` (also 0-3), Micro QR L to Q,
   * rMQR M or H, PDF417 0-8, Aztec minimum check-word percentage, Han Xin 1-4.
   */
  ecc?: number | "L" | "M" | "Q" | "H";
  /** Symbol version: QR 1-40, Micro QR 1-4, Han Xin 1-84. */
  version?: number;
  /** Aztec data layers: 1-4 compact, 1-32 full range. */
  layers?: number;
  /** PDF417 3-90 and MicroPDF417 4-44 codeword rows; Data Matrix and rMQR height in modules. */
  rows?: number;
  /**
   * PDF417 1-30 and MicroPDF417 1-4 codeword columns; Data Matrix and rMQR
   * width in modules; DotCode width in dots (5-200); DataBar Expanded
   * segments per row (stacks the symbol).
   */
  columns?: number;
  /** Mask pattern: QR 0-7, Micro QR 0-3, Han Xin 0-3, DotCode 0-7. */
  mask?: number;
  /** Extended Channel Interpretation assignment number. */
  eci?: number;
  /** Payload is GS1 element strings in bracketed form, e.g. `(01)09501101530003`. */
  gs1?: boolean;
  /** With `gs1`: also check lengths, dates and check digits of common AIs (bracketed form only). */
  gs1Strict?: boolean;
  /** Data Matrix shape. */
  shape?: "auto" | "square" | "rectangular";
  /** Allow Data Matrix rectangular extensions (DMRE). */
  dmre?: boolean;
  /** Aztec: force compact (`true`) or full-range (`false`). */
  compact?: boolean;
  /** MaxiCode mode 2-6. */
  mode?: number;
  /**
   * Optional check characters: Code 39, ITF, Codabar, Industrial/IATA/Matrix/Datalogic
   * 2 of 5 take 0 (default) or 1; Code 11 takes 0-2 (default 2).
   */
  checkDigits?: number;
  /** EAN/UPC 2- or 5-digit add-on. */
  addOn?: string;
  /** Reader initialisation (programming) symbol. */
  readerInit?: boolean;
  /**
   * Structured append position (1-based), total symbols and file id (QR
   * parity 0-255, Data Matrix/PDF417/Aztec file id; MaxiCode and DotCode: 0).
   */
  structuredAppend?: { index: number; count: number; id?: number };
  /** MaxiCode primary message (postcode, country, service). */
  primary?: string;
  /** QR, Micro QR, rMQR: Shift JIS pairs in Kanji mode; Han Xin: GB 18030 in its region modes. */
  multibyte?: boolean;
  /** GS1 Composite: 2D component element string (EAN/UPC, DataBar, GS1-128). */
  composite?: string;
  /** Composite component: 1 = CC-A, 2 = CC-B, 3 = CC-C (GS1-128 only). */
  compositeType?: number;
  /** Application variant of the format, e.g. `"ITF14"` over ITF or `"HIBC"` over QRCode. */
  variant?: WriteVariant;
  /** ITF bearer box width in modules (0 = none; ITF14 defaults to 5). */
  bearer?: number;
}

/** Shape of the data modules of a QR Code. */
export type ModuleShape = "square" | "rounded" | "dots";

/** Shape of the finder and alignment patterns of a QR Code. */
export type EyeShape = "square" | "rounded" | "circle";

/** Straight (non-premultiplied) RGBA pixels, `width * height * 4` bytes: browser `ImageData` fits. */
export interface LogoPixels {
  width: number;
  height: number;
  data: Uint8Array | Uint8ClampedArray;
}

/**
 * A logo in the middle of a QR Code. The code then has error correction level H
 * unless `ecc` is given, and the smallest version that the logo fits in unless
 * `version` is given. A logo that would touch a function pattern or use too much
 * of the error correction is `invalid_option`.
 */
export interface QrLogo {
  /** RGBA pixels; transparent parts show the code. */
  image: LogoPixels;
  /**
   * Longer side as a share of the symbol's side. A square logo fits up to about 0.3,
   * or 0.2 with `ecc: "M"` and 0.15 with `ecc: "L"`. Default 0.2.
   */
  size?: number;
  /** Modules left empty around the logo, 0-16. Default 1. */
  margin?: number;
  /** Clip the logo to an ellipse and clear the modules that touch it, instead of a rectangle. */
  round?: boolean;
}

/** Colors are hex `RRGGBB` or `RRGGBBAA`, with or without `#`. */
export interface RenderOptions {
  /** Pixels per module; fractional sizes are anti-aliased. Default 4. Must be above 0. */
  moduleSize?: number;
  /**
   * Physical size of a module in millimetres; needs `dpi` and gives a module
   * of `moduleMm / 25.4 * dpi` pixels. An error together with `moduleSize`,
   * `width` or `height`. The SVG then also gets its physical width and height
   * in millimetres (the `viewBox` stays in pixels).
   */
  moduleMm?: number;
  /** Pixels per inch for `moduleMm`; an error without it. */
  dpi?: number;
  /**
   * Exact width of the final image in pixels, after `rotate`. With only one of
   * `width` and `height`, the other follows the symbol's aspect ratio. With
   * both, a linear code at a quarter-turn rotation gets the module size from
   * `width` and bars that fill the remaining height (less text and guard bar
   * extension); any other symbol or angle is drawn as large as fits with
   * square modules and centred, and the rest of the image is `background`.
   * `padding` counts towards it. An error together with `moduleSize`,
   * `moduleMm` or `barHeight`, and when the module size would be under 1 pixel
   * (turn a tall, narrow request with `rotate`).
   */
  width?: number;
  /** Exact height of the final image in pixels; see `width`. */
  height?: number;
  /** With `width` or `height`: use a whole number of pixels per module (rounded down, from 1). */
  snap?: boolean;
  /**
   * Pixels of background colour around the finished image, one value or
   * `[left, right, top, bottom]` (whole numbers): outside the quiet zone,
   * which is in modules, and after `rotate`, so left is the left of the
   * image. `width` and `height` include it.
   */
  padding?: number | [number, number, number, number];
  /** Quiet zone in modules: one value or `[left, right, top, bottom]`. Default: the format's. */
  quietZone?: number | [number, number, number, number];
  /** Bar height in modules for linear codes. */
  barHeight?: number;
  /**
   * Draw the human-readable text, `EncodedSymbol.printed`: the retail layout
   * for EAN, UPC and their add-ons, one line below the bars for other linear
   * codes. Other symbols have none. The quiet zone grows to hold the text.
   */
  humanReadable?: boolean;
  /** Longer guard bars on EAN and UPC codes. Default: `true`. */
  guardBars?: boolean;
  /** Print Code 39 (and Code 32) text between its start and stop asterisks. */
  asterisks?: boolean;
  /** Clockwise rotation in degrees; the canvas grows to fit and the corners use `background`. */
  rotate?: number;
  foreground?: string;
  /** With an alpha below `ff` (for example `"#00000000"`) the image and the SVG are transparent there. */
  background?: string;
  /**
   * QR Code only (every other format, Micro QR and rMQR included, rejects the
   * style options as `invalid_option`): shape of the data modules. Default
   * `"square"`. Which modules are dark never changes.
   */
  moduleShape?: ModuleShape;
  /**
   * QR Code only: shape of the finder and alignment patterns. Default
   * `"square"`, the only shape every reader handles. `"rounded"` and
   * `"circle"` are read by Tapirscan, zxing-cpp and zbar but not by OpenCV's
   * detectors: use them only when you know the readers.
   */
  eyeShape?: EyeShape;
  /**
   * QR Code only: color of the finder and alignment patterns, like `foreground`.
   * Default the foreground. Needs a contrast of 3:1 against the background (a transparent color is
   * composited over the background, which is composited over white).
   */
  eyeColor?: string;
  /** QR Code only: a logo in the middle; see {@link QrLogo}. */
  logo?: QrLogo;
  /**
   * QR Code of variant `"SwissQR"` only: the Swiss cross, 7 mm on a 46 mm code
   * (7/46 of its side), with the modules around it kept clear. Not with a logo.
   */
  swissCross?: boolean;
}

/** Module grid of an encoded symbol, without the quiet zone. */
export interface EncodedSymbol {
  format: WriteFormat;
  /** What a reader returns (retail codes include the check digit). */
  text: string;
  /**
   * The text printed with the symbol when `humanReadable` is set, which can
   * differ from `text`: GS1 application identifiers in parentheses, groups
   * separated by spaces. Empty for symbols without a printed line.
   */
  printed: string;
  kind: "matrix" | "linear" | "four_state" | "hexagonal" | "dots";
  /** Variant the symbol was encoded with, if any. */
  variant?: WriteVariant;
  /** Size of the `modules` grid in modules, without the quiet zone (not the `rows`/`columns` options). */
  gridWidth: number;
  gridHeight: number;
  /** Symbol size in modules (MaxiCode hexagons make it fractional). */
  modulesWide: number;
  modulesHigh: number;
  /** The format's quiet zone `[left, right, top, bottom]` in modules, without printed text. */
  quietZone: [number, number, number, number];
  /** `gridWidth * gridHeight` bytes, row by row; 1 is dark. */
  modules: Uint8Array;
}

/** Gray (1 channel) or RGBA (4 channels) pixels, row by row. */
export interface WriterImage {
  width: number;
  height: number;
  channels: 1 | 4;
  data: Uint8Array;
  /** The option `dpi`: pixels per inch, which the PNG file states for printing. */
  dpi?: number;
}

/**
 * Scene background. Colors are `RRGGBB` or `RRGGBBAA`; omitted, the canvas is
 * white. An alpha below `ff` makes the canvas partly transparent, which needs
 * `channels: 4`.
 */
export type SceneBackground =
  | { type: "solid"; color: string }
  /** Linear blend; `angle` is the direction in degrees, 0 (default) from the left edge to the right, 90 from top to bottom. */
  | { type: "gradient"; from: string; to: string; angle?: number }
  | { type: "texture"; color: string; amount?: number }
  | { type: "clutter" }
  /** No background: an RGBA image with a real alpha channel, also for gray scenes. */
  | { type: "transparent" }
  /** A photo to draw on: gray/RGBA `WriterImage` or canvas `ImageData`, scaled to cover. */
  | { type: "image"; image: WriterImage | ImageData };

/**
 * What print damage looks like: `"mixed"` (default; a worn label, tears rarely),
 * thin scratches, rubbed-off scuffs, ink voids, ink blots, printhead dropout
 * lines, torn-off label pieces, or `"cells"` (independent module flips).
 */
export type DamageKind =
  "mixed" | "scratches" | "scuffs" | "voids" | "blots" | "dropout" | "tears" | "cells";

/**
 * What covers a code: `"mixed"` (default), opaque stickers, translucent tape,
 * fingertips or clusters of dirt.
 */
export type OccluderKind = "sticker" | "tape" | "finger" | "dirt";

/** One occluder in front of a code, placed exactly. */
export interface SceneOccluder {
  kind: OccluderKind;
  /**
   * Where it sits, in shares of the symbol ([0, 0] its top left, [1, 1] its
   * bottom right), each -5 to 5: sticker, tape and dirt are centred there, a
   * finger reaches in from the nearest label edge with its tip there.
   */
  at: [number, number];
  /** 0.1-5: size factor on its usual size (default 1). */
  size?: number;
}

/** Specular glare spot of the whole image: one soft spot that whitens what lies under it. */
export interface SceneGlare {
  /** 0-1: share of the way each pixel at the spot's centre goes to white. */
  strength: number;
  /** 0-1: centre across the canvas width (0 left edge, 1 right edge). */
  x: number;
  /** 0-1: centre down the canvas height (0 top edge, 1 bottom edge). */
  y: number;
  /** 0.01-1: radius where the spot has fallen to 1/e of its strength, as a share of the canvas's shorter side. */
  radius: number;
}

/** Glossy label: one specular stripe along the label (along the bottle when curved). */
export interface SceneSpecular {
  /** 0-1: how far the stripe washes ink out towards white. */
  strength: number;
  /**
   * -1 to 1: where it sits across the label. On a flat label, a share of the
   * half label width from the middle (-1 the left edge, 1 the right edge): a
   * straight band. On a curved label (`curve`), the same share of the surface
   * angle `curve`, so the stripe runs along the bottle that far round. Tilt
   * yaw turns a curved label and moves the stripe with it.
   */
  position: number;
  /** 0.01-2: half width where the stripe has fallen to 1/e, in the units of `position`. */
  width: number;
}

/** A bottle drawn around a curved label; omitted proportions use the defaults. */
export interface SceneBottle {
  /** Opaque body color `RRGGBB`. */
  color: string;
  /** Cap color (default `ebebe6`). */
  cap?: string;
  /** 0-3: body above the label's top edge, in label heights (default 0.4). */
  top?: number;
  /** 0-5: body below the label's bottom edge, in label heights (default 1.05). */
  bottom?: number;
  /** 0.05-3: length of the shoulder to the neck (default 0.7). */
  shoulder?: number;
  /** 0.1-0.95: neck radius as a share of the body's (default 0.375). */
  neck?: number;
  /** 0-3: length of the neck (default 0.6). */
  neckLength?: number;
  /** 0.05-2: length of the cap (default 0.35). */
  capLength?: number;
}

/**
 * Whole-image camera and print effects; 0 or absent means off. Ranges are
 * inclusive; `scene()` rejects values outside them with `invalid_option`.
 */
export interface SceneEffects {
  /**
   * 0-1: uneven illumination, a linear brightness ramp: the light changes by
   * this share across half the canvas diagonal, brighter on one side and
   * darker on the other by as much, so the mean brightness stays.
   */
  gradient?: number;
  /** Direction in degrees in which the gradient gets brighter: 0 towards the right, 90 towards the bottom (default 0). */
  gradientAngle?: number;
  /** 0-1: darkening towards the corners. */
  vignette?: number;
  /** 0-1: a soft-edged shadow across part of the image. */
  shadow?: number;
  /** Direction in degrees in which the shadow lies: 0 the right side is dark, 90 the bottom (default 0). */
  shadowAngle?: number;
  /** -0.5 to 0.5: the shadow's edge from the canvas centre along `shadowAngle`, as a share of the shorter side (default 0). */
  shadowOffset?: number;
  /** 0.001-1: width of the shadow's edge as a share of the shorter side (default 0.08). */
  shadowSoftness?: number;
  /** One specular glare spot; absent means none. */
  glare?: SceneGlare;
  /** 0-50: defocus blur radius in pixels. */
  defocus?: number;
  /** 0-50: Gaussian blur sigma in pixels. */
  blur?: number;
  /** 0-200: linear motion blur length in pixels. */
  motionBlur?: number;
  /** Direction of the motion blur in degrees (any finite angle). */
  motionAngle?: number;
  /** 0, or 1-16: resolution is divided by this factor and scaled back up. */
  downsample?: number;
  /** 0-255: Gaussian sensor noise sigma in 8-bit levels. */
  noise?: number;
  /** 0-100: signal-dependent noise sigma at full white in 8-bit levels. */
  shotNoise?: number;
  /** 0-1: share of pixels hit by impulse noise, one channel towards black or white. */
  saltPepper?: number;
  /** 0 (off), or 0.1-10: gamma applied to the final tones (above 1 darkens). */
  gamma?: number;
  /**
   * A whole number, 1-100, or 0 for none: JPEG-like block quantisation. Color
   * images also lose chroma resolution (4:2:0).
   */
  jpegQuality?: number;
  /** 0-50: red/blue shift in pixels at the corners (color scenes only). */
  chromatic?: number;
  /** -1 to 1: white balance warmth, red gains and blue loses 0.3 x warmth of its level (negative: cool; color scenes only). */
  warmth?: number;
  /** -1 to 1: white balance tint, green gains 0.1 x tint of its level (negative: magenta; color scenes only). */
  tint?: number;
}

/**
 * One code placed in a scene. Ranges are inclusive; `scene()` rejects values
 * outside them with `invalid_option`.
 */
export interface SceneCode extends SymbolOptions {
  format: WriteFormat;
  data: Payload;
  /** Centre of the label in pixels. */
  at: [number, number];
  /**
   * Seed of this code's textures (noise, grain, warp waves, crumple creases,
   * damage marks, occluder shapes). Omitted: the scene `seed` mixed with a key
   * of the code's format and text, so inserting or reordering codes leaves the
   * others unchanged (identical codes are numbered in order).
   */
  seed?: Seed;
  /** Smallest module size in pixels after distortion, above 0 to 1000 (default 3). */
  moduleSize?: number;
  /** Clockwise rotation in degrees. */
  rotate?: number;
  /** Perspective yaw and pitch in degrees, each -85 to 85. */
  tilt?: [number, number];
  /** Camera distance in label diagonals, 0.5-100 (default 2.5); smaller is a stronger perspective. */
  distance?: number;
  /** 0-80: wrap around a bottle, in degrees the label's half width covers (0 = flat). */
  curve?: number;
  /** 0-10: smooth paper warp amplitude in modules. */
  warp?: number;
  /** 0-5: crumpled paper, the height scale of sharp folds in modules (typically 0.5-3). */
  crumple?: number;
  /** Mirror the code left to right. */
  mirror?: boolean;
  /** Swap dark and light. */
  invert?: boolean;
  /** Ink color `RRGGBB` or `RRGGBBAA`: with an alpha below `ff` the label or the scene shows through the ink. */
  foreground?: string;
  /**
   * Label color `RRGGBB` or `RRGGBBAA` (translucent below `ff`), or
   * `"transparent"` for ink straight on the scene's background.
   */
  background?: string;
  /** 0-1: contrast between ink and label (default 1, the colors as given). */
  contrast?: number;
  /** -1 to 1: print gain (positive) or loss in modules. */
  printGrowth?: number;
  quietZone?: number | [number, number, number, number];
  /** Bar height in modules for linear codes, a whole number 1-65535. */
  barHeight?: number;
  /** Print the human-readable text; distortions apply to it too. See `RenderOptions`. */
  humanReadable?: boolean;
  /** Longer guard bars on EAN and UPC codes. Default: `true`. */
  guardBars?: boolean;
  /** Print Code 39 (and Code 32) text between its start and stop asterisks. */
  asterisks?: boolean;
  /** Share (0-1) of the symbol area damaged; for `damageKind: "cells"` the share of cells flipped. */
  damage?: number;
  /** What the damage looks like; `"dropout"` gives thermal printhead streaks. */
  damageKind?: DamageKind;
  /** Things in front of the code, placed exactly. */
  occluders?: SceneOccluder[];
  /**
   * Weights of the kinds of `damageKind: "mixed"` damage, six numbers >= 0 that
   * are not all zero: scratches, scuffs, voids, blots, dropout and tears
   * (default 3, 2, 2.6, 1.4, 0.7, 0.3; tears only appear with `damage` of 0.08
   * or more).
   */
  damageMix?: [number, number, number, number, number, number];
  /** 0-10: halftone screen period in modules (0 = solid ink). */
  halftone?: number;
  /** Screen angles in degrees of the halftone's black, cyan, magenta and yellow screens (default 15, 75, 0, 45). */
  halftoneAngles?: [number, number, number, number];
  /** 0-10: shown on a display with this pixel pitch in modules (0 = printed). */
  screen?: number;
  /** Glossy surface with a specular stripe; omitted, the label is matte. */
  specular?: SceneSpecular;
  /** 0-1: how much the dark sides of a curved label are shaded (default 0.3). */
  sideShade?: number;
  /** 1-8: samples per pixel and side for anti-aliasing (default 3). */
  samples?: number;
  /** 0-1: paper grain, mottling and fibres of the label (needs a label). */
  grain?: number;
  /** 0-1: ragged ink edges, ink bleeding and breaking along the paper's fibres. */
  roughEdges?: number;
  /** 0-1: faded, uneven ink in soft patches and mottles. */
  fade?: number;
  /**
   * A bottle drawn around the label; needs a `curve` of at least 1. A color
   * `RRGGBB` alone uses the default proportions.
   */
  bottle?: string | SceneBottle;
}

/** A seed: a whole number 0 to 2^64 - 1, as a number (up to 2^53 - 1), a bigint or a decimal string. */
export type Seed = number | bigint | string;

/**
 * An option of a random scene: a number, used as it is; `"auto"` (the
 * default), drawn at the strength of the code from the option's usual
 * range; or `[lo, hi]`, drawn uniformly from that range at any strength.
 */
export type Draw = number | "auto" | [number, number];

export interface SceneOptions {
  width: number;
  height: number;
  /** Same seed, options and writer build, same image. */
  seed?: Seed;
  /** 1 (gray, default) or 4 (RGBA; a transparent background needs it). */
  channels?: 1 | 4;
  background?: SceneBackground;
  effects?: SceneEffects;
  codes: SceneCode[];
  /**
   * Up to this many barcode-like patches that are not codes (bars, stripes,
   * cells, rings), a whole number 0-255; only as many as find room are placed,
   * and `Scene.decoys` lists them.
   */
  decoys?: number;
}

/** A code of a random scene: the options of the random layer are open. */
export interface RandomSceneCode extends Omit<
  SceneCode,
  | "at"
  | "tilt"
  | "curve"
  | "warp"
  | "crumple"
  | "contrast"
  | "printGrowth"
  | "damage"
  | "specular"
  | "occluders"
> {
  /** Centre of the label in pixels. Omitted, it is placed where it fits and overlaps no other code (see `offCanvas`). */
  at?: [number, number];
  /** Yaw and pitch in degrees; auto: 70 % of the codes get -40 to 40 each. */
  tilt?: [Draw, Draw];
  /** Auto: 30 % of the codes get 0 to 60. */
  curve?: Draw;
  /** Auto: 30 %: 0 to 1.5. */
  warp?: Draw;
  /** Auto: 15 %: 0.3 to 2. */
  crumple?: Draw;
  /** Auto: 50 %: 1 minus 0 to 0.6. */
  contrast?: Draw;
  /** Auto: 50 %: -0.25 to 0.25. */
  printGrowth?: Draw;
  /** Auto: 20 %: 0 to 0.06. */
  damage?: Draw;
  /** Auto: 30 % get a stripe of strength 0.3 to 0.9, position -0.6 to 0.6, width 0.16 to 0.4. */
  specular?: { strength?: Draw; position?: Draw; width?: Draw };
  /**
   * Occluders: a list placed exactly (nothing more is drawn), or a number 0-20
   * of random ones (a range includes both ends); auto draws one with 15 %.
   */
  occluders?: Draw | SceneOccluder[];
  /** Kind of the drawn occluders; mixed when omitted. */
  occluderKind?: OccluderKind;
  /** 0.1-5: size factor of the drawn occluders (default 1). */
  occluderSize?: number;
  /** Share (0-1) of a randomly placed code's width and height that may lie off the canvas (default 0). */
  offCanvas?: number;
  /** 0-1: strength of this code's auto draws (default: the spec's `random`, else 0.5); 0 draws nothing. */
  random?: number;
}

/** A scene whose open options are drawn by `randomScene()`. */
export interface RandomSceneSpec extends Omit<SceneOptions, "codes" | "effects"> {
  /** 0-1: default strength of the codes' auto draws (default 0.5). */
  random?: number;
  /** 0-1: strength of the drawn whole-image effects (default `random`); 0 draws none. Effects you give win. */
  randomEffects?: number;
  /** Effects as numbers, `"auto"` or `[lo, hi]` ranges; omitted ones are drawn at `randomEffects`. */
  effects?: { [K in keyof SceneEffects]: K extends "glare" ? SceneGlare : Draw };
  codes: RandomSceneCode[];
}

/** Ground truth of one code in a scene. */
export interface SceneTruth {
  format: WriteFormat;
  text: string;
  /** The printed line, as `EncodedSymbol.printed`; empty without `humanReadable`. */
  printed: string;
  /**
   * Corners of the bars or modules at their nominal size (top-left, top-right,
   * bottom-right, bottom-left) in pixels. Printed text and longer guard bars
   * lie outside them.
   */
  corners: [number, number][];
  /**
   * Symbol outline in pixels, following curve, warp and crumple: 64 points
   * clockwise from the top-left corner, 16 per edge (the corners are points
   * 0, 16, 32 and 48).
   */
  outline: [number, number][];
  /**
   * Share (0-1) of the symbol under occluders, where they are at least half
   * opaque: stickers, fingers, dirt and the dense parts of tape. Also set when
   * `errors` stays 0 because a linear code still has a clean scan line.
   */
  covered: number;
  /** Smallest effective module size in pixels after perspective. */
  moduleSize: number;
  /** Smallest bar or space in pixels (linear codes). */
  elementPx: number;
  mirrored: boolean;
  inverted: boolean;
  /**
   * Readability margin of the weakest intact module, sampled on the final
   * image at the module centre: 1 is as clean as its neighbours, 0 sits on the
   * light/dark threshold, negative is on the wrong side. Linear codes: best of
   * five scan lines. -1 when nothing is visible.
   */
  margin: number;
  /** 5th percentile of the module margins. */
  marginP5: number;
  /** Share (0-1) of module centres on the wrong side, damage and occlusion included. */
  errors: number;
  /** Mean light minus mean dark module level, in 8-bit levels. */
  contrast: number;
  /** Share (0-1) of module centres on the canvas and facing the camera. */
  visible: number;
}

export interface Scene {
  /** RGBA with a real alpha channel on a transparent background; see {@link flatten}. */
  image: WriterImage;
  codes: SceneTruth[];
  /** Corners of each decoy patch: places where a reader should find nothing. */
  decoys: [number, number][][];
}

export interface Writer {
  /**
   * Builders of QR payload text (Wi-Fi, contact, email, EPC, Swiss QR bill and
   * so on) to pass as the data of a `QRCode`.
   *
   * @example
   * const text = writer.payload.wifi({ ssid: "Cafe", password: "correct horse", security: "WPA" });
   * const svg = writer.svg("QRCode", text);
   */
  readonly payload: PayloadBuilders;
  /** Encode to a module grid. */
  encode(format: WriteFormat, data: Payload, options?: SymbolOptions): EncodedSymbol;
  /**
   * Encode and draw: gray, or RGBA if a color isn't gray or is transparent, or if
   * there is a logo. `channels` fixes it: 1 (the luma of the colors) or 4.
   */
  image(
    format: WriteFormat,
    data: Payload,
    options?: SymbolOptions & RenderOptions & { channels?: 1 | 4 },
  ): WriterImage;
  /** Encode to an SVG document. `moduleSize` is the user-unit size of a module. */
  svg(format: WriteFormat, data: Payload, options?: SymbolOptions & RenderOptions): string;
  /** Draw codes exactly as given onto a canvas with distortions, repeatable by seed. Nothing is drawn at random. */
  scene(options: SceneOptions): Scene;
  /**
   * Draw the open options of a random scene from its seed and return the
   * exact scene: every position, seed, tilt, effect and so on as a value you
   * can store, edit and pass to `scene()`. The same spec and seed give the
   * same scene.
   */
  randomScene(spec: RandomSceneSpec): SceneOptions;
  /** Lossless PNG file of an image from `image()` or `scene()`. */
  png(image: WriterImage): Uint8Array;
  /**
   * Self-check: draw the code at module sizes 2.5, 3 and 4 px, upright and
   * turned 15 degrees, each also with a mild 3x3 box blur, and read the 12
   * images back with the Tapirscan scanner (restricted to the format, loaded
   * on demand). A try passes when the decoded text equals the encoded text.
   * Not a replacement for testing on the phones that will scan the code.
   * Options are those of {@link Writer.svg}, except the ones that fix the size
   * or angle (`moduleSize`, `moduleMm`, `dpi`, `width`, `height`, `snap`,
   * `rotate`), plus `scanner` for the scanner (mode, WASM location).
   */
  verify(format: WriteFormat, data: Payload, options?: VerifyOptions): Promise<VerifyResult>;
}

/** Options of {@link Writer.verify}. */
export type VerifyOptions = SymbolOptions &
  Omit<
    RenderOptions,
    "moduleSize" | "moduleMm" | "dpi" | "width" | "height" | "snap" | "rotate"
  > & {
    /** Scanner settings; `formats` is always the code's format. Default mode `"medium"`. */
    scanner?: Omit<ScannerOptions, "formats">;
  };

/** One try of {@link Writer.verify} that did not read back as the encoded text. */
export interface VerifyFailure {
  moduleSize: number;
  /** Degrees. */
  rotate: number;
  blur: boolean;
  /** `"not decoded"`, or the text that was read instead. */
  reason: string;
}

/** Result of {@link Writer.verify}. */
export interface VerifyResult {
  /** Every try passed. */
  ok: boolean;
  passed: number;
  tried: number;
  failures: VerifyFailure[];
  /**
   * WCAG contrast ratios (1 to 21) against the background, which is composited
   * over white where it is transparent: of the foreground, and of the eye
   * color (the foreground if none is set). The styled QR Code needs 3 or more.
   */
  contrast: { foreground: number; eye: number };
  /**
   * Things a pass does not prove. verify() only tries the Tapirscan scanner,
   * so a code with rounded or circle eyes carries a warning: OpenCV-based
   * readers do not read those.
   */
  warnings: string[];
}

export interface WriterOptions {
  /** Directory (or URL prefix) holding write.wasm; defaults to the package's wasm/. */
  wasmBaseUrl?: string | URL;
  /** The module's bytes, if you load them yourself. */
  wasmBinary?: ArrayBuffer | Uint8Array;
}

interface Exports {
  memory: WebAssembly.Memory;
  tw_abi_version(): number;
  tw_alloc(len: number): number;
  tw_free(ptr: number, len: number): void;
  tw_run(req: number, reqLen: number, px: number, pxLen: number): number;
  tw_meta_ptr(): number;
  tw_meta_len(): number;
  tw_data_ptr(): number;
  tw_data_len(): number;
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();

let defaultWriter: Promise<Writer> | undefined;

/**
 * Load the writer. Calls without options share one instance.
 *
 * @example
 * const writer = await createWriter();
 * const svg = writer.svg("QRCode", "https://example.com", { ecc: "Q" });
 */
export function createWriter(options: WriterOptions = {}): Promise<Writer> {
  if (options.wasmBaseUrl === undefined && options.wasmBinary === undefined) {
    defaultWriter ??= instantiate(options).catch((error: unknown) => {
      defaultWriter = undefined;
      throw error;
    });
    return defaultWriter;
  }
  return instantiate(options);
}

async function instantiate(options: WriterOptions): Promise<Writer> {
  const bytes = options.wasmBinary ?? (await readWasm(wasmUrl(options.wasmBaseUrl)));
  const source = bytes instanceof Uint8Array ? new Uint8Array(bytes) : bytes;
  const { instance } = await WebAssembly.instantiate(source, {});
  const exports = instance.exports as unknown as Exports;
  if (exports.tw_abi_version() !== WRITE_ABI_VERSION)
    throw new Error(
      `write.wasm ABI ${String(exports.tw_abi_version())}, expected ${String(WRITE_ABI_VERSION)}`,
    );
  return new WasmWriter(exports);
}

function wasmUrl(base: string | URL | undefined): URL {
  if (base !== undefined) {
    const url = new URL(base, typeof location === "undefined" ? undefined : location.href);
    if (!url.pathname.endsWith("/")) url.pathname += "/";
    return new URL("write.wasm", url);
  }
  // Literal URL so bundlers emit the asset.
  return new URL("../wasm/write.wasm", import.meta.url);
}

async function readWasm(url: URL): Promise<ArrayBuffer> {
  if (url.protocol === "file:") {
    const nodeFs = "node:fs/promises";
    const fs = (await import(/* @vite-ignore */ nodeFs)) as {
      readFile: (url: URL) => Promise<Uint8Array>;
    };
    return new Uint8Array(await fs.readFile(url)).buffer;
  }
  const response = await fetch(url);
  if (!response.ok) throw new Error(`write.wasm load failed: ${String(response.status)}`);
  return response.arrayBuffer();
}

class WasmWriter implements Writer {
  readonly payload: PayloadBuilders;

  constructor(private readonly wasm: Exports) {
    this.payload = payloadBuilders((lines) => decoder.decode(this.run(lines).bytes));
  }

  encode(format: WriteFormat, data: Payload, options: SymbolOptions = {}): EncodedSymbol {
    known(options, "option", SYMBOL);
    const lines = ["op=encode", ...symbolLines(format, data, options)];
    const { meta, bytes } = this.run(lines);
    return {
      format: meta.format as WriteFormat,
      text: meta.text as string,
      printed: meta.printed as string,
      kind: meta.kind as EncodedSymbol["kind"],
      ...(meta.variant === undefined ? {} : { variant: meta.variant as WriteVariant }),
      gridWidth: meta.grid_width as number,
      gridHeight: meta.grid_height as number,
      modulesWide: meta.modules_wide as number,
      modulesHigh: meta.modules_high as number,
      quietZone: meta.quiet_zone as EncodedSymbol["quietZone"],
      modules: bytes,
    };
  }

  image(
    format: WriteFormat,
    data: Payload,
    options: SymbolOptions & RenderOptions & { channels?: 1 | 4 } = {},
  ): WriterImage {
    known(options, "option", SYMBOL, RENDER, { channels: true });
    const channels: unknown = options.channels;
    if (channels !== undefined && channels !== 1 && channels !== 4)
      throw invalid("channels must be 1 or 4");
    const op = channels === undefined ? "image" : channels === 4 ? "rgba" : "gray";
    const style = styleLines(options);
    const lines = [
      `op=${op}`,
      ...symbolLines(format, data, options),
      ...renderLines(options),
      ...style.lines,
    ];
    const { meta, bytes } = this.run(lines, style.pixels);
    const { dpi } = options;
    return { ...image(meta, bytes), ...(dpi === undefined ? {} : { dpi }) };
  }

  svg(format: WriteFormat, data: Payload, options: SymbolOptions & RenderOptions = {}): string {
    known(options, "option", SYMBOL, RENDER);
    const style = styleLines(options);
    const lines = [
      "op=svg",
      ...symbolLines(format, data, options),
      ...renderLines(options),
      ...style.lines,
    ];
    return decoder.decode(this.run(lines, style.pixels).bytes);
  }

  async verify(
    format: WriteFormat,
    data: Payload,
    options: VerifyOptions = {},
  ): Promise<VerifyResult> {
    known(options, "option", SYMBOL, RENDER, { scanner: true });
    for (const key of FIXED_BY_VERIFY)
      if ((options as Record<string, unknown>)[key] !== undefined)
        throw invalid(`\`${key}\` is set by verify`);
    const { scanner: scannerOptions, ...drawing } = options;
    const { format: name, text: expected } = this.encode(format, data, symbolOnly(drawing));
    if (name === "DXFilmEdge")
      throw new WriteError("unsupported", `Tapirscan doesn't read ${name}`);
    const tries = VERIFY_SIZES.flatMap((moduleSize) =>
      VERIFY_ROTATIONS.flatMap((rotate) =>
        [false, true].map((blur) => ({ moduleSize, rotate, blur })),
      ),
    );
    // Draw everything first: a rejected option throws before the scanner loads.
    const images = tries.map((t) => {
      const img = flatten(
        this.image(format, data, {
          ...drawing,
          moduleSize: t.moduleSize,
          rotate: t.rotate,
          channels: 4,
        }),
      );
      return t.blur ? boxBlur(img) : img;
    });
    const contrast = {
      foreground: contrastRatio(drawing.foreground ?? "000000", drawing.background ?? "ffffff"),
      eye: contrastRatio(
        drawing.eyeColor ?? drawing.foreground ?? "000000",
        drawing.background ?? "ffffff",
      ),
    };
    const { Scanner } = await import("tapirscan");
    const scanner = await Scanner.create({
      mode: "medium",
      ...scannerOptions,
      formats: [name],
    });
    const failures: VerifyFailure[] = [];
    try {
      tries.forEach((t, i) => {
        const { barcodes } = scanner.scan(images[i]);
        const read = barcodes.some(
          (b) =>
            b.text === expected ||
            (typeof data !== "string" && b.payloadBytes?.join() === data.join()),
        );
        if (!read)
          failures.push({
            ...t,
            reason:
              barcodes.length === 0 ? "not decoded" : `read ${JSON.stringify(barcodes[0].text)}`,
          });
      });
    } finally {
      scanner.dispose();
    }
    return {
      ok: failures.length === 0,
      passed: tries.length - failures.length,
      tried: tries.length,
      failures,
      contrast,
      warnings:
        name === "QRCode" && drawing.eyeShape !== undefined && drawing.eyeShape !== "square"
          ? [
              "verify only tests the Tapirscan scanner; OpenCV-based readers will not read rounded or circle eyes",
            ]
          : [],
    };
  }

  scene(options: SceneOptions): Scene {
    known(options, "scene option", SCENE);
    known(options.effects ?? {}, "effect", EFFECTS);
    const { lines, pixels } = this.sceneLines("scene", options, false);
    for (const code of options.codes) lines.push("code", ...codeLines(code, false));
    const { meta, bytes } = this.run(lines, pixels);
    const codes = (meta.codes as Record<string, unknown>[]).map((c): SceneTruth => ({
      format: c.format as WriteFormat,
      text: c.text as string,
      printed: c.printed as string,
      corners: c.corners as [number, number][],
      outline: c.outline as [number, number][],
      covered: c.covered as number,
      moduleSize: c.module_size as number,
      elementPx: c.element_px as number,
      mirrored: c.mirrored as boolean,
      inverted: c.inverted as boolean,
      margin: c.margin as number,
      marginP5: c.margin_p5 as number,
      errors: c.errors as number,
      contrast: c.contrast as number,
      visible: c.visible as number,
    }));
    return { image: image(meta, bytes), codes, decoys: meta.decoys as [number, number][][] };
  }

  randomScene(spec: RandomSceneSpec): SceneOptions {
    known(spec, "scene option", SCENE, { random: true, randomEffects: true });
    known(spec.effects ?? {}, "effect", EFFECTS);
    const { lines, pixels } = this.sceneLines("random_scene", spec, true);
    const strength = spec.random ?? 0.5;
    lines.push(`random_effects=${num(spec.randomEffects ?? strength)}`);
    for (const code of spec.codes)
      lines.push("code", ...codeLines({ random: strength, ...code }, true));
    const { meta } = this.run(lines, pixels);
    const drawn = camelKeys(meta) as {
      seed: string;
      effects: SceneEffects;
      codes: Record<string, unknown>[];
    };
    const codes = spec.codes.map((code, i): SceneCode => {
      const dropped = new Set(["random", "offCanvas", "occluderKind", "occluderSize"]);
      const kept = Object.fromEntries(Object.entries(code).filter(([key]) => !dropped.has(key)));
      return { ...kept, ...drawn.codes[i] } as unknown as SceneCode;
    });
    const out: SceneOptions = {
      width: spec.width,
      height: spec.height,
      seed: drawn.seed,
      effects: drawn.effects,
      codes,
    };
    if (spec.channels !== undefined) out.channels = spec.channels;
    if (spec.background !== undefined) out.background = spec.background;
    if (spec.decoys !== undefined) out.decoys = spec.decoys;
    return out;
  }

  private sceneLines(
    op: string,
    options: SceneOptions | RandomSceneSpec,
    random: boolean,
  ): { lines: string[]; pixels: Uint8Array | undefined } {
    const lines = [`op=${op}`, `width=${num(options.width)}`, `height=${num(options.height)}`];
    if (options.seed !== undefined) lines.push(`seed=${seedText(options.seed)}`);
    if (options.channels !== undefined) {
      const channels: unknown = options.channels;
      if (channels !== 1 && channels !== 4) throw invalid("channels must be 1 or 4");
      lines.push(`channels=${String(channels)}`);
    }
    if (options.decoys !== undefined) lines.push(`decoys=${num(options.decoys)}`);
    let pixels: Uint8Array | undefined;
    const bg = options.background;
    if (bg !== undefined) {
      // Untyped callers can name any type.
      const type: string = bg.type;
      const keys = (BACKGROUNDS as Partial<Record<string, Record<string, true>>>)[type];
      if (keys === undefined) throw invalid(`unknown background: ${type}`);
      known(bg, "background option", { type: true }, keys);
    }
    if (bg?.type === "solid") lines.push(`background=solid:${color(bg.color)}`);
    else if (bg?.type === "gradient")
      lines.push(`background=gradient:${color(bg.from)},${color(bg.to)},${num(bg.angle ?? 0)}`);
    else if (bg?.type === "texture")
      lines.push(`background=texture:${color(bg.color)},${num(bg.amount ?? 0.3)}`);
    else if (bg?.type === "clutter") lines.push("background=clutter");
    else if (bg?.type === "transparent") lines.push("background=transparent");
    else if (bg?.type === "image") {
      const img = bg.image;
      const { width, height, data } = img;
      const channels = "channels" in img ? img.channels : 4;
      lines.push(
        "background=image",
        `image_width=${num(width)}`,
        `image_height=${num(height)}`,
        `image_channels=${num(channels)}`,
      );
      pixels = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    }
    for (const [key, value] of Object.entries(options.effects ?? {})) {
      // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- plain JS callers may pass undefined
      if (value === undefined) continue;
      if (key === "glare") {
        lines.push(`glare=${parts(value as SceneGlare, "glare", GLARE).join(",")}`);
      } else lines.push(`${snake(key)}=${draw(value as Draw, random)}`);
    }
    return { lines, pixels };
  }

  png(img: WriterImage): Uint8Array {
    const lines = [
      "op=png",
      `width=${num(img.width)}`,
      `height=${num(img.height)}`,
      `channels=${num(img.channels)}`,
    ];
    if (img.dpi !== undefined) lines.push(`dpi=${num(img.dpi)}`);
    return this.run(lines, img.data).bytes;
  }

  private run(
    lines: string[],
    pixels?: Uint8Array,
  ): { meta: Record<string, unknown>; bytes: Uint8Array } {
    const w = this.wasm;
    const request = encoder.encode(lines.join("\n"));
    const px = pixels ?? new Uint8Array(0);
    const reqPtr = w.tw_alloc(request.length);
    const pxPtr = w.tw_alloc(px.length);
    try {
      new Uint8Array(w.memory.buffer, reqPtr, request.length).set(request);
      new Uint8Array(w.memory.buffer, pxPtr, px.length).set(px);
      const status = w.tw_run(reqPtr, request.length, pxPtr, px.length);
      const meta = decoder.decode(
        new Uint8Array(w.memory.buffer, w.tw_meta_ptr(), w.tw_meta_len()),
      );
      if (status !== 0) {
        const { code, message } = JSON.parse(meta) as { code: WriteErrorCode; message: string };
        throw new WriteError(code, camelNames(message));
      }
      const bytes = new Uint8Array(w.memory.buffer, w.tw_data_ptr(), w.tw_data_len()).slice();
      return { meta: JSON.parse(meta) as Record<string, unknown>, bytes };
    } finally {
      w.tw_free(reqPtr, request.length);
      w.tw_free(pxPtr, px.length);
    }
  }
}

/**
 * Browser `ImageData` (RGBA) of an image, for `CanvasRenderingContext2D.putImageData`
 * or `createImageBitmap`. Gray images are expanded to RGBA.
 */
export function toImageData(img: WriterImage): ImageData {
  const rgba = new Uint8ClampedArray(img.width * img.height * 4);
  if (img.channels === 4) rgba.set(img.data);
  else
    for (let i = 0; i < img.data.length; i++) {
      const v = img.data[i];
      rgba[4 * i] = v;
      rgba[4 * i + 1] = v;
      rgba[4 * i + 2] = v;
      rgba[4 * i + 3] = 255;
    }
  return new ImageData(rgba, img.width, img.height);
}

/**
 * The image composited over an opaque `background` (`RRGGBB`), with alpha 255.
 * The scanner ignores alpha, so flatten a transparent render (a transparent
 * scene, or a `background` with alpha) before reading it. Gray images have no
 * alpha and are returned as they are.
 */
export function flatten(img: WriterImage, background = "ffffff"): WriterImage {
  const hexColor = color(background);
  if (hexColor.length === 8 && !/ff$/i.test(hexColor))
    throw invalid(`flatten needs an opaque color: ${background}`);
  if (img.channels !== 4) return img;
  const rgb = [0, 2, 4].map((i) => Number.parseInt(hexColor.slice(i, i + 2), 16));
  const data = new Uint8Array(img.data);
  for (let i = 0; i < data.length; i += 4) {
    const a = data[i + 3];
    for (let k = 0; k < 3; k++)
      data[i + k] = Math.floor((data[i + k] * a + rgb[k] * (255 - a) + 127) / 255);
    data[i + 3] = 255;
  }
  return { ...img, data };
}

function image(meta: Record<string, unknown>, data: Uint8Array): WriterImage {
  return {
    width: meta.width as number,
    height: meta.height as number,
    channels: meta.channels as 1 | 4,
    data,
  };
}

function num(value: number): string {
  // Untyped callers can pass anything; "3" or true must not pass as numbers.
  if (typeof value !== "number" || !Number.isFinite(value))
    throw invalid(`not a finite number: ${String(value)}`);
  return String(value);
}

const U64_MAX = (1n << 64n) - 1n;

/** A seed as decimal digits; JSON and doubles lose the low bits above 2^53. */
function seedText(value: Seed): string {
  let n: bigint;
  if (typeof value === "bigint") n = value;
  else if (typeof value === "number") {
    if (!Number.isSafeInteger(value) || value < 0)
      throw invalid(
        `seed must be a whole number from 0 up to 2^53 - 1 as a number: ${String(value)}`,
      );
    n = BigInt(value);
  } else if (typeof value === "string" && /^\d+$/.test(value)) n = BigInt(value);
  else throw invalid(`seed must be a number, a bigint or decimal digits: ${value}`);
  if (n < 0n || n > U64_MAX) throw invalid(`seed must be between 0 and 2^64 - 1: ${String(value)}`);
  return n.toString();
}

/** The value of an open option: a number, or in a random scene `"auto"` or `[lo, hi]`. */
function draw(value: Draw, random: boolean): string {
  if (!random) return num(value as number);
  if (value === "auto") return "auto";
  if (Array.isArray(value)) {
    // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- plain JS callers may pass any length
    if (value.length !== 2) throw invalid("a range takes two numbers [lo, hi]");
    return `${num(value[0])}:${num(value[1])}`;
  }
  return num(value);
}

/** The keys of drawn JSON in the spelling of the options. */
function camelKeys(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(camelKeys);
  if (typeof value !== "object" || value === null) return value;
  return Object.fromEntries(
    Object.entries(value).map(([k, v]) => [
      k.replace(/_([a-z0-9])/g, (_, c: string) => c.toUpperCase()),
      camelKeys(v),
    ]),
  );
}

function text(value: string): string {
  if (typeof value !== "string") throw invalid(`not a string: ${String(value)}`);
  if (/[\r\n]/.test(value)) throw invalid("option values cannot contain line breaks");
  return value;
}

function color(value: string): string {
  if (typeof value !== "string" || !/^#?[0-9a-fA-F]{6}([0-9a-fA-F]{2})?$/.test(value))
    throw invalid(`color must be RRGGBB or RRGGBBAA: ${value}`);
  return value.replace("#", "");
}

/** A flag is `true`, `false` or absent; anything else is a mistake. */
function flag(value: boolean | undefined, name: string): boolean {
  if (value !== undefined && typeof value !== "boolean")
    throw invalid(`\`${name}\` must be a boolean: ${String(value)}`);
  return value === true;
}

function hex(data: Payload): string {
  if (typeof data !== "string" && !(data instanceof Uint8Array))
    throw invalid("data must be a string or a Uint8Array");
  const bytes = typeof data === "string" ? encoder.encode(data) : data;
  let out = "";
  for (const b of bytes) out += b.toString(16).padStart(2, "0");
  return out;
}

/** The keys of each option object; the types keep these lists complete. */
type Keys<T> = Record<keyof T, true>;

const SYMBOL: Keys<SymbolOptions> = {
  ecc: true,
  version: true,
  layers: true,
  rows: true,
  columns: true,
  mask: true,
  eci: true,
  gs1: true,
  gs1Strict: true,
  shape: true,
  dmre: true,
  compact: true,
  mode: true,
  checkDigits: true,
  addOn: true,
  readerInit: true,
  structuredAppend: true,
  primary: true,
  multibyte: true,
  composite: true,
  compositeType: true,
  variant: true,
  bearer: true,
};

const RENDER: Keys<RenderOptions> = {
  moduleSize: true,
  moduleMm: true,
  dpi: true,
  width: true,
  height: true,
  snap: true,
  padding: true,
  quietZone: true,
  barHeight: true,
  humanReadable: true,
  guardBars: true,
  asterisks: true,
  rotate: true,
  foreground: true,
  background: true,
  moduleShape: true,
  eyeShape: true,
  eyeColor: true,
  logo: true,
  swissCross: true,
};

const CODE: Keys<Omit<SceneCode, keyof SymbolOptions>> = {
  format: true,
  data: true,
  at: true,
  seed: true,
  moduleSize: true,
  rotate: true,
  tilt: true,
  distance: true,
  curve: true,
  warp: true,
  crumple: true,
  mirror: true,
  invert: true,
  foreground: true,
  background: true,
  contrast: true,
  printGrowth: true,
  quietZone: true,
  barHeight: true,
  humanReadable: true,
  guardBars: true,
  asterisks: true,
  damage: true,
  damageKind: true,
  occluders: true,
  damageMix: true,
  halftone: true,
  halftoneAngles: true,
  screen: true,
  specular: true,
  sideShade: true,
  samples: true,
  grain: true,
  roughEdges: true,
  fade: true,
  bottle: true,
};

const RANDOM_CODE: Keys<Omit<RandomSceneCode, keyof SymbolOptions>> = {
  ...CODE,
  occluderKind: true,
  occluderSize: true,
  offCanvas: true,
  random: true,
};

const BOTTLE: Keys<SceneBottle> = {
  color: true,
  cap: true,
  top: true,
  bottom: true,
  shoulder: true,
  neck: true,
  neckLength: true,
  capLength: true,
};

const SCENE: Keys<SceneOptions> = {
  width: true,
  height: true,
  seed: true,
  channels: true,
  background: true,
  effects: true,
  codes: true,
  decoys: true,
};

const EFFECTS: Keys<SceneEffects> = {
  gradient: true,
  gradientAngle: true,
  vignette: true,
  shadow: true,
  shadowAngle: true,
  shadowOffset: true,
  shadowSoftness: true,
  glare: true,
  defocus: true,
  blur: true,
  motionBlur: true,
  motionAngle: true,
  downsample: true,
  noise: true,
  shotNoise: true,
  saltPepper: true,
  gamma: true,
  jpegQuality: true,
  chromatic: true,
  warmth: true,
  tint: true,
};

const GLARE = ["strength", "x", "y", "radius"] as const;
const SPECULAR = ["strength", "position", "width"] as const;

/** The numbers of an object whose fields are all required, in the order of `names`. */
function parts(o: object, what: string, names: readonly string[]): string[] {
  // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- plain JS callers may pass anything
  if (typeof o !== "object" || o === null) throw invalid(`\`${what}\` must be an object`);
  known(o, `${what} option`, Object.fromEntries(names.map((n) => [n, true as const])));
  return names.map((n) => {
    const v = (o as Record<string, unknown>)[n];
    if (v === undefined) throw invalid(`\`${what}\` needs \`${n}\``);
    return num(v as number);
  });
}

const BACKGROUNDS: Record<SceneBackground["type"], Record<string, true>> = {
  solid: { color: true },
  gradient: { from: true, to: true, angle: true },
  texture: { color: true, amount: true },
  clutter: {},
  transparent: {},
  image: { image: true },
};

/** A misspelt option would otherwise be ignored without a trace. */
function known(options: object, what: string, ...allowed: Record<string, true>[]): void {
  for (const [key, value] of Object.entries(options))
    if (value !== undefined && !allowed.some((keys) => Object.hasOwn(keys, key)))
      throw invalid(`unknown ${what}: ${key}`);
}

const snake = (key: string) => key.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);

/** Error messages quote option names in backticks; show the JS spelling. */
const camelNames = (message: string) =>
  message.replace(
    /`([a-z0-9]+(?:_[a-z0-9]+)+)`/g,
    (_, name: string) =>
      `\`${name.replace(/_([a-z0-9])/g, (_c, ch: string) => ch.toUpperCase())}\``,
  );

function symbolLines(format: WriteFormat, data: Payload, o: SymbolOptions): string[] {
  const lines = [`format=${text(format)}`, `data=${hex(data)}`];
  // Text, not bytes: the writer adds ECI 26 (or Latin-1 for Code 128) as needed.
  if (typeof data === "string") lines.push("text=1");
  const { ecc } = o;
  if (typeof ecc === "string") {
    if (!/^[LMQH]$/.test(ecc)) throw invalid(`\`ecc\` must be L, M, Q or H: ${ecc}`);
    lines.push(`ecc=${ecc}`);
  } else if (ecc !== undefined) lines.push(`ecc=${num(ecc)}`);
  for (const key of [
    "version",
    "layers",
    "rows",
    "columns",
    "mask",
    "checkDigits",
    "eci",
    "mode",
    "compositeType",
    "bearer",
  ] as const) {
    const value = o[key];
    if (value !== undefined) lines.push(`${snake(key)}=${num(value)}`);
  }
  for (const key of ["gs1", "gs1Strict", "dmre", "readerInit", "multibyte"] as const)
    if (flag(o[key], key)) lines.push(`${snake(key)}=1`);
  if (o.compact !== undefined) lines.push(flag(o.compact, "compact") ? "compact=1" : "compact=0");
  if (o.shape !== undefined) lines.push(`shape=${text(o.shape)}`);
  if (o.addOn !== undefined) lines.push(`add_on=${text(o.addOn)}`);
  if (o.primary !== undefined) lines.push(`primary=${text(o.primary)}`);
  if (o.composite !== undefined) lines.push(`composite=${text(o.composite)}`);
  if (o.variant !== undefined) lines.push(`variant=${text(o.variant)}`);
  if (o.structuredAppend) {
    const { index, count, id = 0 } = o.structuredAppend;
    lines.push(`structured_append=${num(index)},${num(count)},${num(id)}`);
  }
  return lines;
}

function list(values: number[], length: number, name: string): string {
  if (!Array.isArray(values) || values.length !== length)
    throw invalid(`\`${name}\` takes ${String(length)} numbers`);
  return values.map(num).join(",");
}

function quietZone(q: number | [number, number, number, number]): string {
  return `quiet_zone=${(typeof q === "number" ? [q] : q).map(num).join(",")}`;
}

function padding(p: number | [number, number, number, number]): string {
  return `padding=${(typeof p === "number" ? [p] : p).map(num).join(",")}`;
}

function renderLines(o: RenderOptions): string[] {
  const lines: string[] = [];
  if (o.moduleSize !== undefined) lines.push(`module_size=${num(o.moduleSize)}`);
  if (o.moduleMm !== undefined) lines.push(`module_mm=${num(o.moduleMm)}`);
  if (o.dpi !== undefined) lines.push(`dpi=${num(o.dpi)}`);
  if (o.width !== undefined) lines.push(`width=${num(o.width)}`);
  if (o.height !== undefined) lines.push(`height=${num(o.height)}`);
  if (flag(o.snap, "snap")) lines.push("snap=1");
  if (o.padding !== undefined) lines.push(padding(o.padding));
  if (o.quietZone !== undefined) lines.push(quietZone(o.quietZone));
  if (o.barHeight !== undefined) lines.push(`bar_height=${num(o.barHeight)}`);
  lines.push(...printLines(o));
  if (o.rotate !== undefined) lines.push(`rotate=${num(o.rotate)}`);
  if (o.foreground !== undefined) lines.push(`foreground=${color(o.foreground)}`);
  if (o.background !== undefined) lines.push(`background=${color(o.background)}`);
  return lines;
}

const MODULE_SHAPES: readonly ModuleShape[] = ["square", "rounded", "dots"];
const EYE_SHAPES: readonly EyeShape[] = ["square", "rounded", "circle"];
const LOGO: Keys<QrLogo> = { image: true, size: true, margin: true, round: true };

function oneOf(value: string, name: string, allowed: readonly string[]): string {
  if (typeof value !== "string" || !allowed.includes(value))
    throw invalid(`\`${name}\` must be ${allowed.map((a) => `"${a}"`).join(", ")}: ${value}`);
  return value;
}

/** The style options of a QR Code; a logo's pixels travel beside the request. */
function styleLines(o: RenderOptions): { lines: string[]; pixels: Uint8Array | undefined } {
  const lines: string[] = [];
  if (o.moduleShape !== undefined)
    lines.push(`module_shape=${oneOf(o.moduleShape, "moduleShape", MODULE_SHAPES)}`);
  if (o.eyeShape !== undefined)
    lines.push(`eye_shape=${oneOf(o.eyeShape, "eyeShape", EYE_SHAPES)}`);
  if (o.eyeColor !== undefined) lines.push(`eye_color=${color(o.eyeColor)}`);
  if (flag(o.swissCross, "swissCross")) lines.push("swiss_cross=1");
  const logo = o.logo;
  if (logo === undefined) return { lines, pixels: undefined };
  // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- plain JS callers may pass anything
  if (typeof logo !== "object" || logo === null) throw invalid("`logo` must be an object");
  known(logo, "logo option", LOGO);
  const img = logo.image as LogoPixels | undefined;
  // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- plain JS callers may pass anything
  if (typeof img !== "object" || img === null) throw invalid("`logo` needs an `image`");
  const { width, height, data } = img;
  if (!Number.isInteger(width) || !Number.isInteger(height) || width < 1 || height < 1)
    throw invalid("logo image width and height must be whole numbers above 0");
  if (
    !ArrayBuffer.isView(data) ||
    data.BYTES_PER_ELEMENT !== 1 ||
    data.byteLength !== width * height * 4
  )
    throw invalid("logo image data must be width * height * 4 bytes of RGBA");
  if ("channels" in img && img.channels !== 4) throw invalid("logo image must be RGBA");
  lines.push(`logo_width=${num(width)}`, `logo_height=${num(height)}`);
  if (logo.size !== undefined) lines.push(`logo_size=${num(logo.size)}`);
  if (logo.margin !== undefined) lines.push(`logo_margin=${num(logo.margin)}`);
  if (flag(logo.round, "logo.round")) lines.push("logo_round=1");
  return { lines, pixels: new Uint8Array(data.buffer, data.byteOffset, data.byteLength) };
}

const VERIFY_SIZES = [2.5, 3, 4];
const VERIFY_ROTATIONS = [0, 15];
const FIXED_BY_VERIFY = ["moduleSize", "moduleMm", "dpi", "width", "height", "snap", "rotate"];

/** The encoder options of a mixed option object. */
function symbolOnly(o: object): SymbolOptions {
  return Object.fromEntries(Object.entries(o).filter(([key]) => Object.hasOwn(SYMBOL, key)));
}

/** A mild blur: the mean of each pixel's 3x3 neighbourhood (edges repeat), per channel but alpha. */
function boxBlur(img: WriterImage): WriterImage {
  const { width, height, channels } = img;
  const out = new Uint8Array(img.data.length);
  const colorChannels = channels === 4 ? 3 : channels;
  for (let y = 0; y < height; y++)
    for (let x = 0; x < width; x++)
      for (let k = 0; k < channels; k++) {
        const at = (y * width + x) * channels + k;
        if (k >= colorChannels) {
          out[at] = img.data[at];
          continue;
        }
        let sum = 0;
        for (let dy = -1; dy <= 1; dy++)
          for (let dx = -1; dx <= 1; dx++) {
            const sy = Math.min(height - 1, Math.max(0, y + dy));
            const sx = Math.min(width - 1, Math.max(0, x + dx));
            sum += img.data[(sy * width + sx) * channels + k];
          }
        out[at] = Math.round(sum / 9);
      }
  return { width, height, channels, data: out };
}

/** RGB of a color over `base`, as 0-255 numbers (alpha composited). */
function rgbOver(value: string, base: number[]): number[] {
  const hexColor = color(value);
  const [r, g, b, a = 255] = [0, 2, 4, 6]
    .slice(0, hexColor.length / 2)
    .map((i) => Number.parseInt(hexColor.slice(i, i + 2), 16));
  return [r, g, b].map((v, i) => (v * a + base[i] * (255 - a)) / 255);
}

/**
 * WCAG contrast ratio of ink `a` on paper `b`, to two decimals. Like the
 * writer, the paper is composited over white and the ink over the paper.
 */
function contrastRatio(a: string, b: string): number {
  const luminance = (rgb: number[]) => {
    const [r, g, bl] = rgb.map((v) => {
      const c = v / 255;
      return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * r + 0.7152 * g + 0.0722 * bl;
  };
  const page = rgbOver(b, [255, 255, 255]);
  const [la, lb] = [luminance(rgbOver(a, page)), luminance(page)];
  return Math.round(((Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05)) * 100) / 100;
}

function printLines(o: Pick<RenderOptions, "humanReadable" | "guardBars" | "asterisks">): string[] {
  const lines: string[] = [];
  if (flag(o.humanReadable, "humanReadable")) lines.push("human_readable=1");
  // Unset follows `humanReadable`, so false is said too.
  if (o.guardBars !== undefined)
    lines.push(flag(o.guardBars, "guardBars") ? "guard_bars=1" : "guard_bars=0");
  if (flag(o.asterisks, "asterisks")) lines.push("asterisks=1");
  return lines;
}

function codeLines(c: SceneCode | RandomSceneCode, random: boolean): string[] {
  known(c, "code option", SYMBOL, random ? RANDOM_CODE : CODE);
  const lines = symbolLines(c.format, c.data, c);
  const at: unknown = c.at;
  if (at !== undefined) lines.push(`at=${list(at as number[], 2, "at")}`);
  else if (!random) throw invalid("a code in a scene needs `at`; randomScene() places it");
  if (c.tilt) {
    // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- plain JS callers may pass any length
    if (!Array.isArray(c.tilt) || c.tilt.length !== 2) throw invalid("`tilt` takes 2 values");
    lines.push(`tilt=${(c.tilt as Draw[]).map((v) => draw(v, random)).join(",")}`);
  }
  if (c.damageMix) lines.push(`damage_mix=${list(c.damageMix, 6, "damageMix")}`);
  if (c.halftoneAngles)
    lines.push(`halftone_angles=${list(c.halftoneAngles, 4, "halftoneAngles")}`);
  if (c.specular) {
    if (random) {
      const sp = c.specular as Record<string, Draw | undefined>;
      known(sp, "specular option", Object.fromEntries(SPECULAR.map((n) => [n, true as const])));
      lines.push(`specular=${SPECULAR.map((n) => draw(sp[n] ?? "auto", true)).join(",")}`);
    } else lines.push(`specular=${parts(c.specular, "specular", SPECULAR).join(",")}`);
  }
  const occluders: unknown = c.occluders;
  if (Array.isArray(occluders) && occluders.every((o) => typeof o === "object" && o !== null)) {
    for (const o of occluders as SceneOccluder[]) {
      // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- plain JS callers may omit `at`
      const [x, y] = o.at ?? [];
      lines.push(`occluder=${text(o.kind)},${num(x)},${num(y)},${num(o.size ?? 1)}`);
    }
    if (random && occluders.length === 0) lines.push("occluders=0");
  } else if (occluders !== undefined) {
    if (!random) throw invalid("`occluders` must be a list; use randomScene() to draw them");
    lines.push(`occluders=${draw(occluders as Draw, true)}`);
  }
  for (const key of ["curve", "warp", "crumple", "contrast", "printGrowth", "damage"] as const) {
    const value = c[key];
    if (value !== undefined) lines.push(`${snake(key)}=${draw(value, random)}`);
  }
  for (const key of [
    "moduleSize",
    "rotate",
    "distance",
    "barHeight",
    "halftone",
    "screen",
    "sideShade",
    "samples",
    "grain",
    "roughEdges",
    "fade",
  ] as const) {
    const value = c[key];
    if (value !== undefined) lines.push(`${snake(key)}=${num(value)}`);
  }
  if (c.seed !== undefined) lines.push(`seed=${seedText(c.seed)}`);
  if (random) {
    const r = c as RandomSceneCode;
    for (const key of ["occluderSize", "offCanvas", "random"] as const) {
      const value = r[key];
      if (value !== undefined) lines.push(`${snake(key)}=${num(value)}`);
    }
    if (r.occluderKind !== undefined) lines.push(`occluder_kind=${text(r.occluderKind)}`);
  }
  lines.push(...printLines(c));
  if (flag(c.mirror, "mirror")) lines.push("mirror=1");
  if (flag(c.invert, "invert")) lines.push("invert=1");
  if (c.foreground !== undefined) lines.push(`foreground=${color(c.foreground)}`);
  if (c.background !== undefined)
    lines.push(
      `background=${c.background === "transparent" ? "transparent" : color(c.background)}`,
    );
  if (typeof c.bottle === "string") lines.push(`bottle=${color(c.bottle)}`);
  else if (c.bottle !== undefined) {
    const b = c.bottle;
    known(b, "bottle option", BOTTLE);
    lines.push(`bottle=${color(b.color)}`);
    if (b.cap !== undefined) lines.push(`cap=${color(b.cap)}`);
    for (const [key, name] of [
      ["top", "bottle_top"],
      ["bottom", "bottle_bottom"],
      ["shoulder", "shoulder"],
      ["neck", "neck"],
      ["neckLength", "neck_length"],
      ["capLength", "cap_length"],
    ] as const)
      if (b[key] !== undefined) lines.push(`${name}=${num(b[key])}`);
  }
  if (c.damageKind !== undefined) lines.push(`damage_kind=${text(c.damageKind)}`);
  if (c.quietZone !== undefined) lines.push(quietZone(c.quietZone));
  return lines;
}
