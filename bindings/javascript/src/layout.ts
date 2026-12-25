// Pixel layout rules shared by the core and the browser entry. No WASM imports, so
// the browser entry can validate on the page without loading the core.

/** Decoded pixels: `ImageData`, or 8-bit gray, RGB or RGBA values row by row. */
export type PixelImage =
  | Pick<ImageData, "data" | "width" | "height">
  | {
      readonly data: Uint8Array | Uint8ClampedArray;
      readonly width: number;
      readonly height: number;
      /** Values per pixel; alpha is ignored. */
      readonly channels: 1 | 3 | 4;
      /** Values from one row to the next; defaults to `width * channels`. */
      readonly stride?: number;
    };

/** A validated layout; `addressed` bytes from the start of `data` hold the image. */
export interface PixelLayout {
  readonly data: Uint8Array | Uint8ClampedArray;
  readonly width: number;
  readonly height: number;
  readonly channels: 1 | 3 | 4;
  readonly stride: number;
  readonly addressed: number;
}

/**
 * Whether an image size is within the scanner limits: 3 to 65,535 pixels per
 * side and at most 256 megapixels.
 */
export function validSize(width: number, height: number): boolean {
  return (
    Number.isSafeInteger(width) &&
    Number.isSafeInteger(height) &&
    width >= 3 &&
    height >= 3 &&
    Math.max(width, height) <= 65_535 &&
    width * height <= 256 * 1024 * 1024
  );
}

function check(valid: boolean, rule: string, ...found: number[]): void {
  if (!valid) throw new TypeError(`${rule}, not ${found.join(" x ")}`);
}

/** Validate decoded pixels against the scanner limits without copying them. */
export function pixelLayout(image: unknown): PixelLayout {
  if (image === null || typeof image !== "object" || !("data" in image))
    throw new TypeError("Expected ImageData or decoded pixels");
  const pixels = image as PixelImage;
  const { data, width, height } = pixels;
  if (!("channels" in pixels) && !(data instanceof Uint8ClampedArray))
    throw new TypeError("Use ImageData or an explicit buffer with channels");
  const { channels, stride = width * channels } =
    "channels" in pixels ? pixels : { channels: 4 as const };
  const addressed = (height - 1) * stride + width * channels;
  if (!(data instanceof Uint8Array || data instanceof Uint8ClampedArray))
    throw new TypeError("data must be a Uint8Array or Uint8ClampedArray");
  check(
    validSize(width, height),
    "width and height must be integers from 3 to 65,535 with at most 256 megapixels",
    width,
    height,
  );
  check([1, 3, 4].includes(channels), "channels must be 1, 3 or 4", channels);
  check(
    Number.isSafeInteger(stride) && stride >= width * channels,
    "stride must be an integer of at least width * channels",
    stride,
  );
  check(addressed <= 1024 * 1024 * 1024, "The pixels must take at most 1 GiB", addressed);
  check(data.byteLength >= addressed, `data must have ${String(addressed)} bytes`, data.byteLength);
  return { data, width, height, channels, stride, addressed };
}
