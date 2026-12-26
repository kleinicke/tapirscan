# Generating barcodes

Tapirscan includes a barcode writer for all formats the scanner reads,
including GS1 Composite, plus application variants and one format it does not
read (`DXFilmEdge`). It can
also build test scenes: one or more codes, in any mix of formats, placed on a
synthetic photo with seeded distortions, plus ground truth for every code.

The writer is a separate library (`writer/` in the repository). The scanner's
WASM and native library do not contain it; the npm package and the wheels ship
it as a separate file, loaded only when you import it.

| Language   | Import                                | Library                          |
| ---------- | ------------------------------------- | -------------------------------- |
| JavaScript | `tapirscan/write`                     | `wasm/write.wasm`, loaded lazily |
| Python     | `tapirscan.write`                     | `libtapirscan_write`, in wheels  |
| Rust       | `tapirscan-write` (feature `augment`) | the crate itself                 |

## Draw one code

```js
import { createWriter } from "tapirscan/write";

const writer = await createWriter();
const svg = writer.svg("QRCode", "https://example.com", { moduleSize: 4 });
const img = writer.image("EAN13", "400638133393", { moduleSize: 2.5 });
const grid = writer.encode("DataMatrix", "Tapirscan", { shape: "rectangular" });
```

```python
from tapirscan import write

doc = write.svg("QRCode", "https://example.com", module_size=4)
img = write.image("EAN13", "400638133393", module_size=2.5)
grid = write.encode("DataMatrix", "Tapirscan", shape="rectangular")
```

```rust
use tapirscan_write::{encode, render, Format, Options, RenderOptions};

let symbol = encode(Format::QrCode, b"https://example.com", &Options::default())?;
let img = render::rgba(&symbol, &RenderOptions { module_size: Some(2.5), ..RenderOptions::default() });
```

- `encode` returns the module grid (one byte per module, 1 = dark), the
  scanned `text` (with check digits), the [`printed` line](#printed-text-and-guard-bars),
  the symbol kind (`matrix`, `linear`,
  `four_state`, `hexagonal`, `dots`), the variant if one was set and the quiet
  zone the format needs. Its grid is `gridWidth` x `gridHeight` modules (Python `grid_width` and
  `grid_height`); Python `grid()` splits the bytes into rows. `modulesWide`/`modulesHigh` give the
  symbol size, fractional for MaxiCode hexagons. They are not the `rows`/`columns`
  options. Only images have a `width` and `height`, always in
  pixels.
- `image` returns gray pixels (1 channel), or RGBA (4 channels) if a color isn't
  gray or is transparent, or if there is a logo. `channels` fixes it to 1 or 4.
  The module size may be fractional; edges are anti-aliased by exact area coverage.
- `svg` returns a standalone SVG document.
- `rotate` (clockwise degrees) works for `image` and `svg`. The canvas grows to
  the rotated bounding box and the corners take the background color.
  Multiples of 90° are exact pixel rotations.
- Output is deterministic: the same symbol and options give the same pixels, and
  `image` and `svg` agree on the size for any module size and angle.

### Exact output size

`moduleSize` / `module_size` sets the pixels per module and the image size
follows from it. To fix the image size instead, give `width` and/or `height`
(pixels, of the final image, after `rotate`). They are an error together with
`moduleSize` or `barHeight`, and `moduleSize` must be above 0.

| Given                                         | Result                                                                                                                                                                         |
| --------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `width` only                                  | that width; the height follows the symbol's aspect ratio                                                                                                                       |
| `height` only                                 | that height; the width follows the symbol's aspect ratio                                                                                                                       |
| both, linear code, rotation 0, 90, 180 or 270 | `width` fixes the module size and the bars fill the remaining height (less text and guard bar extension; fractional bar heights are anti-aliased). An error if nothing is left |
| both, anything else                           | the largest symbol that fits with square modules, centred on padding                                                                                                           |

The extra area is `background`. A linear code with both given at a rotation that
is not a multiple of 90 is an error, because the bars cannot fill a turned
image. A module size under 1 pixel is an error too, as the bars would not
resolve: an `EAN13` at 1000 x 100 works, but the same code at 100 x 1000 would
need modules narrower than a pixel at rotation 0 (it works with `rotate: 90`).
A QR code at 100 x 1000 is drawn as a 100 x 100 symbol centred in the image.

`snap` (default `false`) rounds the module size down to a whole number of
pixels, from 1, when `width` or `height` is given; it needs one of them.

**Physical size.** `moduleMm` and `dpi` (Python `module_mm`, `dpi`) give the
module size in millimetres at a print resolution: a module is
`moduleMm / 25.4 * dpi` pixels (0.5 mm at 254 dpi is 5 px). Give both or
neither. They replace `moduleSize`, `width` and `height` and are an error
together with them; `barHeight` still works. For `image` they set the module size,
with the usual rounding of the image to whole pixels, and the PNG file states the
`dpi`, so that programs print it in its real size. An `svg`
with `dpi` gets a physical `width` and `height` in `mm` (its `viewBox` stays in
pixels); without `dpi` the SVG size is in pixels.

**Pixel padding.** `padding` (one value, or `[left, right, top, bottom]` in
JavaScript and a 4-tuple in Python, whole pixels) adds a border of `background`
colour around the finished image, outside the quiet zone. `quietZone` is part of
the symbol and counts in modules; `padding` is not and counts in pixels. It is
added after `rotate`, so left, right, top and bottom refer to the final image,
and it counts towards `width` and `height`: `width: 300, padding: 10` gives a
300 px wide image with a 280 px wide symbol area. An error if nothing is left.

```js
writer.image("QRCode", "https://example.com", { moduleMm: 0.5, dpi: 254, padding: 10 });
```

```python
write.image("QRCode", "https://example.com", module_mm=0.5, dpi=254, padding=10)
```

```js
writer.image("EAN13", "400638133393", { width: 1000, height: 100 });
writer.image("QRCode", "https://example.com", { width: 300, snap: true });
```

```python
write.image("EAN13", "400638133393", width=1000, height=100)
write.image("QRCode", "https://example.com", width=300, snap=True)
```

Sizes above 16384 pixels a side are an error, as are non-finite sizes and
angles; the Rust core checks all of this, so every binding reports the same
`invalid_option` error.

### Save or show

PNG output is built in: lossless, gray or RGBA, no extra package.

```js
import { createWriter, toImageData } from "tapirscan/write";

const writer = await createWriter();
const img = writer.image("QRCode", "https://example.com", { moduleSize: 4, rotate: 30 });
const png = writer.png(img); // Uint8Array, also works for scene().image

// Node: save it
await fs.promises.writeFile("code.png", png);
// Browser: show it without saving
document.querySelector("img").src = URL.createObjectURL(new Blob([png], { type: "image/png" }));
// or draw it on a canvas
canvas.getContext("2d").putImageData(toImageData(img), 0, 0);
// SVG needs nothing: element.innerHTML = writer.svg("QRCode", "https://example.com");
```

```python
from tapirscan import write

img = write.image("QRCode", "https://example.com", module_size=4, rotate=30)
img.save("code.png")  # PNG
data = img.png()  # PNG bytes
img  # the last line of a Jupyter cell shows it
img.to_pil().save("code.jpg", quality=95)  # other formats through Pillow
arr = img.to_numpy()  # (h, w) or (h, w, 4) uint8, for OpenCV/matplotlib
```

```rust
let file = img.to_png(None); // Vec<u8>, or with Some(dpi)
std::fs::write("code.png", file)?;
```

There is no JPEG writer: JPEG blurs module edges, which lowers readability
of small codes. Use Pillow, a canvas (`canvas.toBlob(cb, "image/jpeg")`) or
any image library when JPEG is needed; scenes can simulate JPEG artefacts
with the `jpegQuality` effect.

Format names are the scanner's (`EAN13`, `QRCode`, `DataBarExpanded`,
`MicroPDF417`, `HanXin`, …; see [Formats](FORMATS.md)). Payloads are text
(UTF-8) or bytes; see [non-ASCII text](#non-ascii-text).

The writer also draws one format the scanner does not read: `DXFilmEdge`.

### Non-ASCII text

Bytes are always written exactly as given. So is ASCII text. For other text the
writer marks or converts the characters so that readers return the same string:

| Format                                                                        | Non-ASCII text is written as                                      |
| ----------------------------------------------------------------------------- | ----------------------------------------------------------------- |
| QR, rMQR, Data Matrix, PDF417, MicroPDF417, Aztec, MaxiCode, Han Xin, DotCode | ECI 26 followed by UTF-8                                          |
| Code 128                                                                      | ISO 8859-1 (FNC4); a character outside it is `invalid_data`       |
| Micro QR                                                                      | UTF-8; the standard has no ECI, so the reader has to recognise it |

No ECI is added when you set `eci` yourself, with `multibyte` (Shift JIS or
GB 18030), with `gs1`, or with a `variant`, which fixes its own character set.
The ECI takes a little room, so text that only just fitted a symbol size needs
the next one. To leave it out, pass UTF-8 bytes instead of text
(`new TextEncoder().encode(text)`, `text.encode()`, `encode` in Rust; `encode_str`
is the text form). Many readers then guess UTF-8, but a reader that follows the
standards reads ISO 8859-1.

Measured with `café`, `ñ`, `€`, `日本語` and `Zoë €5 日本` (Code 128: `café` and
`ñ` only) on clean renders, with zxing-cpp 3.2.1, OpenCV 5.1.0 (QR only among
these formats) and zbar 0.23.95 (QR and Code 128):

| Format                           | Tapirscan | zxing-cpp                    | OpenCV   | zbar                       |
| -------------------------------- | --------- | ---------------------------- | -------- | -------------------------- |
| QR                               | all       | all                          | all      | all (without ECI: 1 of 5)  |
| rMQR, Data Matrix, PDF417, Aztec | all       | all                          | not read | not read                   |
| MaxiCode                         | all       | all (without ECI: none)      | not read | not read                   |
| MicroPDF417                      | all       | 1 of 5 (without ECI: 4 of 5) | not read | not read                   |
| Han Xin, DotCode                 | all       | not read                     | not read | not read                   |
| Code 128                         | all       | all                          | not read | wrong: it ignores the FNC4 |

zxing-cpp misreads most MicroPDF417 symbols that hold an ECI before byte data.
If zxing-cpp has to read your MicroPDF417 codes, pass bytes (Tapirscan reads
valid UTF-8 as UTF-8 without the ECI).

### Symbol options

Ranges, and for `ecc`, `rows` and `columns` the unit, depend on the format. An
option the format (or its variant) does not use raises an error instead of
being ignored, and so do out-of-range values.

| Option                                   | Formats and values                                                                                                                                        |
| ---------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ecc`                                    | QR `"L"`, `"M"`, `"Q"` or `"H"` (Rust 0-3), Micro QR L to Q, rMQR M or H, PDF417 0-8, Aztec check-word %, Han Xin 1-4                                     |
| `version`                                | QR 1-40, Micro QR 1-4, Han Xin 1-84                                                                                                                       |
| `layers`, `compact`                      | Aztec: 1-4 layers compact, 1-32 full range                                                                                                                |
| `rows`, `columns`                        | PDF417 (3-90 × 1-30) and MicroPDF417 (4-44 × 1-4) codewords; Data Matrix and rMQR size in modules                                                         |
| `columns`                                | also DotCode width in dots (5-200) and DataBar Expanded segments per row (stacks it)                                                                      |
| `mask`                                   | QR 0-7, Micro QR 0-3, Han Xin 0-3, DotCode 0-7                                                                                                            |
| `eci`                                    | QR, rMQR, Data Matrix, PDF417, MicroPDF417, Aztec, MaxiCode, Han Xin, DotCode                                                                             |
| `gs1`                                    | Code 128, QR, rMQR, Data Matrix, Aztec, DotCode; `(01)09501101530003(10)AB12`, with the application identifiers in brackets                               |
| `gs1Strict` / `gs1_strict`               | with `gs1`: also check AI lengths, dates and check digits (01, 00, 02, 10-17, 20, 21, 30, 31xx-36xx, 37, 41x, 420 …); bracketed form only; other AIs pass |
| `shape`, `dmre`                          | Data Matrix                                                                                                                                               |
| `mode`, `primary`                        | MaxiCode (mode 2-6)                                                                                                                                       |
| `checkDigits` / `check_digits`           | Code 39, ITF, Codabar, Industrial/IATA/Matrix/Datalogic 2 of 5: 0 or 1; Code 11: 0-2 (default 2)                                                          |
| `addOn` / `add_on`                       | EAN-13, UPC-A, EAN-8, UPC-E                                                                                                                               |
| `readerInit` / `reader_init`             | Code 128, Data Matrix, PDF417, Aztec, MaxiCode, DotCode                                                                                                   |
| `structuredAppend` / `structured_append` | QR, Data Matrix, PDF417, MicroPDF417, Aztec, MaxiCode, DotCode                                                                                            |
| `multibyte`                              | QR, Micro QR, rMQR (Kanji), Han Xin (GB 18030)                                                                                                            |
| `composite`                              | EAN/UPC, every DataBar, GS1-128 (2D component)                                                                                                            |
| `compositeType` / `composite_type`       | 1 = CC-A, 2 = CC-B, 3 = CC-C (GS1-128 only)                                                                                                               |
| `variant`                                | see [Application variants](#application-variants)                                                                                                         |
| `bearer`                                 | ITF bearer box width in modules (ITF-14: 5)                                                                                                               |

Structured append takes the symbol's position (from 1), the number of symbols
and a file id: the QR parity byte (0-255), the Data Matrix, PDF417 or Aztec
file id, or 0 for MaxiCode and DotCode, which have none. In JS it is
`{ index, count, id }`, in Python `(index, count, id)`. PDF417 and MicroPDF417 hold
the file id in two codewords, `id / 900` and `id % 900`, and scanners report three
digits for each: 5 reads back as `000005`, 1000 as `001100`.

Render options: `moduleSize`, `moduleMm` and `dpi`, `padding`, `width`, `height` and `snap` (see
[exact output size](#exact-output-size)), `quietZone`
(one value or four), `barHeight` (linear codes, in modules; may be fractional), `rotate`
(clockwise degrees), `foreground`, `background` (`RRGGBB` or `RRGGBBAA`) and
the three of [printed text and guard bars](#printed-text-and-guard-bars):
`humanReadable` / `human_readable`, `guardBars` / `guard_bars` and `asterisks`.

### Printed text and guard bars

```js
writer.image("EAN13", "400638133393", { moduleSize: 3, humanReadable: true });
writer.encode("Code128", "(01)09501101530003(10)AB12", { gs1: true }).printed;
// "(01)09501101530003(10)AB12"; .text is what a scanner returns, without brackets
```

```python
write.image("EAN13", "400638133393", module_size=3, human_readable=True)
```

```rust
let symbol = encode(Format::Ean13, b"400638133393", &Options::default())?;
let svg = svg::to_svg(&symbol, &RenderOptions { human_readable: true, ..RenderOptions::default() });
```

| Option                             | Default | Effect                                                                        |
| ---------------------------------- | ------- | ----------------------------------------------------------------------------- |
| `humanReadable` / `human_readable` | off     | draws the symbol's `printed` line                                             |
| `guardBars` / `guard_bars`         | on      | EAN/UPC guard bars reach 5 modules below the others; `false` keeps them flush |
| `asterisks`                        | off     | `*` around the printed line of Code 39 and Code 39 Extended                   |

The text uses a built-in bitmap font (printable ASCII; other characters are
drawn as a box, control characters as spaces), so PNG, SVG, rotated images and
scenes show the same pixels without any installed font. It is not OCR-B: a
5 × 7 pixel face, stretched to 8 modules high in retail digits, with a slashed
zero to tell it from the letter O.

`encode` returns two strings. `text` is what a scanner returns. `printed` is
the line drawn with `humanReadable`, and is empty for 2D codes:

| Symbol                    | Printed line and place                                                                                                                                                                                         |
| ------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| EAN-13                    | first digit left of the left guard, 6 + 6 under the halves: `4 006381 333931`                                                                                                                                  |
| EAN-8                     | 4 + 4 under the halves                                                                                                                                                                                         |
| UPC-A                     | smaller number system and check digits outside, 5 + 5 inside; the first and last characters' bars reach down with the guards; an add-on sits 12 modules away so the check digit keeps 5 modules from the guard |
| UPC-E                     | smaller number system and check digits outside, 6 inside                                                                                                                                                       |
| EAN-2 / EAN-5 add-on      | digits above the add-on, whose bars start lower and end with the guard bars                                                                                                                                    |
| GS1-128, DataBar Expanded | element strings with application identifiers in parentheses (Code 128 with `gs1`)                                                                                                                              |
| DataBar, DataBar Limited  | `(01)` and the GTIN-14                                                                                                                                                                                         |
| ITF-14                    | `1 23 45678 90123 1` below the bearer box, 2.1 modules away (GS1 asks for 1.02 mm at the nominal 0.495 mm module)                                                                                              |
| UPU S10, HIBC             | S10 in its groups; HIBC between asterisks                                                                                                                                                                      |
| Code 32, PZN              | `A` and the digits; `PZN - ` and the digits                                                                                                                                                                    |
| other linear and postal   | the scanned text, centred below                                                                                                                                                                                |

Retail digits follow the GS1 General Specifications layout: they start one
module below the bars, are 8 modules high, and stand between guard bars that
reach five modules down. A centred line shrinks to three quarters or half size
when it is wider than the symbol. The linear part of an EAN/UPC composite gets
the same layout; the 2D component's data is not printed. Quiet-zone marks
(`<`, `>`), text above the bars and text for 2D codes are not drawn.

Text and longer bars never change the module grid. They enlarge the image:
the quiet zone grows on any side where they need more room.

### GS1 Composite

`composite` holds the 2D component's GS1 element string; the linear part is the
payload. The component is CC-A or CC-B, whichever is smallest, or CC-C for
GS1-128 if neither fits; `compositeType` forces one.

```js
writer.svg("EAN13", "331234567890", { composite: "(99)1234-abcd" });
writer.svg("Code128", "(01)03312345678903", {
  gs1: true,
  composite: "(10)ABCD123456",
  compositeType: 3,
});
```

### Application variants

Many "barcode types" in other generators are one symbology with rules on top:
a fixed length, a check digit, a prefix or fixed symbol options. The writer
models them as a `variant` of the base format instead of extra formats:

| Variant       | Base formats                                                   | Adds                                                |
| ------------- | -------------------------------------------------------------- | --------------------------------------------------- |
| `ITF14`       | ITF                                                            | 13 digits + GS1 check digit, bearer box             |
| `Leitcode`    | ITF                                                            | 13 digits + Deutsche Post check digit               |
| `Identcode`   | ITF                                                            | 11 digits + Deutsche Post check digit               |
| `LOGMARS`     | Code 39                                                        | up to 30 characters, `checkDigits` optional         |
| `VIN`         | Code 39                                                        | 17 characters, North American check digit validated |
| `UPUS10`      | Code 128                                                       | UPU S10 item ID, check digit added or validated     |
| `HIBC`        | Code 39, Code 128, Data Matrix, QR, PDF417, MicroPDF417, Aztec | `+` prefix and mod-43 check character               |
| `DPD`         | Code 128                                                       | DPD parcel label: 27 characters plus the `%` tag    |
| `SSCC18`      | Code 128                                                       | GS1-128 `(00)` with check digit (alias `NVE18`)     |
| `EAN14`       | Code 128                                                       | GS1-128 `(01)` with check digit                     |
| `UPNQR`       | QR                                                             | version 15, level M, ECI 4, ISO 8859-2 byte mode    |
| `SwissQR`     | QR                                                             | text starts `SPC`, level M, at most version 25      |
| `EPCQR`       | QR                                                             | text starts `BCD`, level M, at most 331 bytes       |
| `Mailmark2D`  | Data Matrix                                                    | Royal Mail 2D layout, 24×24, 32×32 or 16×48         |
| `Truncated`   | DataBar                                                        | 13 modules high                                     |
| `Stacked`     | DataBar                                                        | two rows, 13 modules high                           |
| `StackedOmni` | DataBar                                                        | two 33-module rows for omnidirectional scanning     |
| `Rune`        | Aztec                                                          | 11×11 core carrying a number 0-255                  |

```js
writer.encode("ITF", "1234567890123", { variant: "ITF14" }); // text "12345678901231", bearer box
writer.svg("DataMatrix", "A123BJC5D6E71", { variant: "HIBC" });
```

Why a variant instead of a format: scanners report these symbols as their base
symbology (an ITF-14 reads as ITF, a HIBC QR as QR), so the format list stays
the list of symbologies a reader can return, and test ground truth compares
directly with reader output. One string option works the same in Rust
(`Options::variant`), the C ABI (`variant=`), JavaScript and Python, and
combines with every other option (HIBC over seven bases instead of seven
formats). The encoded symbol keeps the base `format` and reports the `variant`.
Variant names are case-insensitive. Bit-for-bit, the linear variants and UPNQR
match Zint 2.16; HIBC 2D, VIN, UPU S10 and DPD may choose other valid
encodations or bar ratios and are checked by reading them back.

### Styled QR codes

QR Code only (Micro QR, rMQR and every other format reject these options with
`invalid_option`). They work for `image` and `svg`, with `rotate`, `width` and
`height`, padding and fractional module sizes. Default values give the plain
code, byte for byte.

| Option (JS / Python)           | Values                                                    | Effect                                                                                                    |
| ------------------------------ | --------------------------------------------------------- | --------------------------------------------------------------------------------------------------------- |
| `moduleShape` / `module_shape` | `"square"` (default), `"rounded"`, `"dots"`               | shape of the data modules                                                                                 |
| `eyeShape` / `eye_shape`       | `"square"` (default), `"rounded"`, `"circle"`             | shape of the finder and alignment patterns; `"square"` is the only shape every reader handles (see below) |
| `eyeColor` / `eye_color`       | hex `RRGGBB` or `RRGGBBAA`, default the foreground        | color of the finder patterns                                                                              |
| `logo`                         | `{ image, size?, margin?, round? }` / a picture or `Logo` | a picture in the middle; the modules under it are left out                                                |

```js
const logo = { image: { width: 64, height: 64, data: rgba }, size: 0.18, round: true };
const doc = writer.svg("QRCode", "https://example.com/menu", {
  moduleShape: "dots", // or "rounded"
  eyeShape: "square", // "rounded" and "circle" are not read by OpenCV-based readers
  eyeColor: "#aa2200",
  foreground: "#1a1a1a",
  version: 10,
  logo,
});
```

```python
from tapirscan import write

logo = write.Logo("logo.png", size=0.18, round=True)  # or just logo="logo.png"
doc = write.svg(
    "QRCode",
    "https://example.com/menu",
    module_shape="dots",  # or "rounded"
    eye_shape="square",  # "rounded" and "circle" are not read by OpenCV-based readers
    eye_color="#aa2200",
    foreground="#1a1a1a",
    version=10,
    logo=logo,
)
```

In JavaScript, `rgba` is straight (not premultiplied) RGBA, `width * height * 4`
bytes, for example `ImageData.data` in a browser. Python takes the pictures that
`tapirscan.scan` takes: a path, an open file, a Pillow image, an array or the
result of `image`. Transparent parts show the code. Invalid values, a logo that is
not RGBA of the stated size and unknown keys are `invalid_option`.

**Logo rules.**

- Error correction: a logo makes the encoder choose level H, unless you pass
  `ecc` (a lower level may then be rejected because the logo covers too much).
- The modules under the logo and its `margin` are left out; the code relies on
  its error correction for them. The logo is drawn into that hole with its aspect
  ratio kept; `round` clips it to an ellipse.
- Guard rails keep the code decodable: the logo must not touch a finder,
  separator, timing, format or version module or the alignment pattern next to
  the bottom-right corner (scanners use it to correct perspective), must not cover more
  than the allowed share of the error correction, and must not damage more than
  half of the error capacity of any Reed-Solomon block. See the table below for
  the numbers.
- Small versions have no room: without a `version`, the code gets the smallest one
  in which the logo fits, 6 instead of 3 for a short URL. A `version` that is too
  small for the logo is an error. In Rust, `Logo::version` finds the smallest one.
- The guard rails exist because a logo that fits in the picture can still push a
  scanner past what the error correction recovers, and a scanner gives no hint
  why it fails. The checks are conservative on purpose.

**Contrast rule.** For any style other than the default, the foreground and the
eye color need a WCAG contrast ratio of at least 3:1 against the background
(the background is composited over white, then each ink over the background
where it has alpha), and the eye color must be on the
foreground's side of the background (dark on light, or light on dark), otherwise
the writer returns `invalid_option` rather than a code a phone cannot read.
Plain codes are not checked. A `background` with alpha (`#ffffff00`) stays
transparent in `image` and `svg`; the scanner ignores alpha, so flatten before
reading (`verify` does, and so does Python's `scan`).

**`verify`: a self-check.** `verify` draws the code the way a small, slightly
off-axis or soft camera image would look and reads it back with the Tapirscan
scanner:

```js
const result = await writer.verify("QRCode", "https://example.com/menu", {
  moduleShape: "rounded",
  eyeShape: "rounded",
  logo,
  version: 10,
});
// { ok, passed, tried, failures: [{ moduleSize, rotate, blur, reason }],
//   contrast: { foreground, eye }, warnings: [...] }
if (!result.ok) console.warn(result.failures);
```

```python
from tapirscan import write

result = write.verify(
    "QRCode", "https://example.com/menu", module_shape="rounded", logo=logo, version=10
)
if not result:  # or result.ok
    # [{"module_size": 2.5, "rotate": 15.0, "blur": True, "reason": "not decoded"}]
    print(result.failures)
```

It takes the same symbol and style options as `image`, except those that set the
scale (`moduleSize`, `moduleMm`, `dpi`, `width`, `height`, `snap`, `rotate`),
which are an error. It makes 12 tries (see the table), each read with the scanner
restricted to the format; `ok` means all 12 decoded to the encoded text (in Python
the result itself is then true). Data given as bytes also passes if the scanner
returns the same bytes. The scanner is loaded when you call `verify`, never when
you import the writer (in JavaScript a `scanner` option takes scanner options such
as `mode` and `loadWasm`; in Python the keyword is `scanner_mode`). `contrast` holds the WCAG
ratios of foreground and of eye color against the background. `warnings` lists
what a pass does not prove; with `"rounded"` or `"circle"` eyes it says that
verify only tests the Tapirscan scanner and OpenCV-based readers will not read
those eyes.

`verify` is a self-check of the artwork against one scanner, not a replacement
for testing the printed or displayed code on the phones, cameras and print
process it is meant for.

**What stays scannable.**

- Keep the foreground dark and the background light, or both clearly apart: a
  contrast of 7:1 or more is comfortable, 3:1 is the writer's minimum, not a goal.
  Inverted (light on dark) codes are read by fewer phone apps than the scanner.
- Prefer `"rounded"` to `"dots"` for small prints; dots leave more white between
  modules and want at least about 4 pixels per module. At 2.5 to 3 pixels per
  module with blur, some scanners read dotted codes clearly worse than plain ones.
  Check at the smallest size you will use.
- Keep a quiet zone (the default is 4 modules) and an opaque, plain area around
  the code; a transparent background is checked over white.
- Prefer a small logo (0.2 or less) and the highest `version` the data needs plus
  a step or two rather than a large logo.
- `"square"` is the only eye shape every reader handles. OpenCV's detectors read
  every module shape with square eyes but almost never read `"rounded"` or
  `"circle"` eyes; Tapirscan, zxing-cpp and zbar read all three. Use rounded or
  circle eyes only when you know which readers scan the code. Of the two,
  `"circle"` is weaker: zbar is less reliable when the code is tilted, and
  zxing-cpp on large symbols with small modules. A colored `eyeColor` is fine
  with enough contrast. Verify on the apps you care about.
- The logo limits were measured with zxing-cpp, zbar and OpenCV on synthetic
  codes at 3 and 6 pixels per module with a 0.6 pixel blur: the caps leave about
  twice the margin before the first reader fails. These reader claims come from
  manual measurements with OpenCV 5.1.0 (opencv-python-headless 5.1.0.95),
  zxing-cpp 3.2.1 and zbar 0.23.95 (through pyzbar 0.1.9), not from the test
  suite, which reads codes back with the Tapirscan reader only; other versions
  may differ.

**Tunable numbers.** The values the writer and `verify` use, in one place:

| Name                       | Value                                                                              | Where                                                                                                                      | Meaning                                                                         |
| -------------------------- | ---------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------- |
| Dot diameter               | 0.9 module                                                                         | `DOT_DIAMETER`, `writer/src/style.rs`                                                                                      | diameter of a `"dots"` module                                                   |
| Rounded corner radius      | 0.5 module                                                                         | `ROUND_RADIUS`, `writer/src/style.rs`                                                                                      | corner radius of a `"rounded"` module or eye                                    |
| Minimum contrast           | 3:1                                                                                | `MIN_CONTRAST`, `writer/src/style.rs`                                                                                      | foreground and eye color against the background                                 |
| Default logo size          | 0.2 of the symbol side                                                             | `DEFAULT_LOGO_SIZE`, `writer/src/style.rs`                                                                                 | longer side of the logo, above 0 and at most 1                                  |
| Default logo margin        | 1 module                                                                           | `DEFAULT_LOGO_MARGIN`, `writer/src/style.rs`                                                                               | clear modules around the logo, 0 to 16                                          |
| Logo area cap              | half of what the level recovers: L 3.5 %, M 7.5 %, Q 12.5 %, H 15 % of the modules | `LOGO_AREA_SHARE`, `ECC_FRACTION`, `writer/src/style.rs`                                                                   | most of the symbol a logo may cover                                             |
| Logo block cap             | half of a block's error capacity                                                   | `LOGO_BLOCK_SHARE`, `writer/src/style.rs`                                                                                  | most damage to any Reed-Solomon block                                           |
| Alignment pattern coverage | only the bottom-right one is protected                                             | logo checks in `writer/src/style.rs`                                                                                       | a logo may hide inner alignment patterns (measured as safe), not the corner one |
| Largest logo image         | 8192 px per side and 4096 * 4096 pixels                                            | `MAX_LOGO_SIDE`, `MAX_LOGO_PIXELS`, `writer/src/style.rs`                                                                  | larger images are `invalid_option`                                              |
| Verify module sizes        | 2.5, 3, 4 px                                                                       | `VERIFY_SIZES` in `bindings/javascript/src/write.ts`, `_VERIFY_SIZES` in `bindings/python/src/tapirscan/write/__init__.py` | pixels per module of the renders                                                |
| Verify rotations           | 0 and 15 degrees                                                                   | `VERIFY_ROTATIONS`, `_VERIFY_ROTATIONS` in the same files                                                                  | upright and tilted                                                              |
| Verify blur                | none and a 3x3 box                                                                 | `boxBlur`, `_gray` in the same files                                                                                       | with the other two rows, 12 tries in all                                        |
| Verify scanner             | `medium`                                                                           | `verify` in the same files                                                                                                 | `scanner` (JS) or `scanner_mode` (Python) overrides it                          |

**Rust.** The same options are `RenderOptions::style` (`ModuleShape`,
`EyeShape`, `eye_color`, `Logo`) and `Options::logo`; see
[writer/README.md](../writer/README.md#styled-qr-codes). `RenderOptions` is not
`Copy` because the style can own the logo pixels: pass it by reference or clone it.

## QR payloads

QR Codes carry plain text, and phones act on text that follows a format: a Wi-Fi
login, a contact card, a payment. The payload builders write those formats, so
you do not hand-write them. Each takes named fields, validates them, escapes the
characters the format reserves and returns the text to pass as the data of a
`QRCode`. Anything the format cannot carry (a short WPA password, a latitude
of 95, an IBAN with a wrong check digit, a field that is too long) is rejected
with `invalid_data`, a field or a value of the wrong type with `invalid_option`,
and a payload over a format's size limit with `data_too_long`. Nothing is
silently shortened or corrected.

| Builder (JS / Python)  | Writes                               | Notes                                                                                                                                          |
| ---------------------- | ------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| `url`                  | a URI, unchanged                     | must have a scheme (`example.com` is rejected)                                                                                                 |
| `wifi`                 | `WIFI:T:WPA;S:name;P:pass;H:true;;`  | `ssid`, `password`, `security` (`WPA` also for WPA2, `SAE` for WPA3 only, `WEP`, `nopass`), `hidden`; WPA 8 to 63 bytes of UTF-8, SAE 1 to 128 |
| `vcard`                | vCard 3.0, CRLF lines                | name parts, `phones` and `emails` with optional types, `address`, `birthday`                                                                   |
| `mecard`               | `MECARD:` (NTT DoCoMo)               | the same contact fields without types                                                                                                          |
| `mailto`               | `mailto:` (RFC 6068)                 | `to`, `cc`, `bcc`, `subject`, `body`; line breaks in the body become `%0D%0A`                                                                  |
| `matmsg`               | `MATMSG:`                            | `to`, `subject`, `body`                                                                                                                        |
| `tel`                  | `tel:`                               | digits and `+-.()/*#`, no spaces; `#` is written `%23`                                                                                         |
| `sms`                  | `SMSTO:` or RFC 5724 `sms:`          | `number`, `message`, `format`                                                                                                                  |
| `geo`                  | `geo:` (RFC 5870)                    | `latitude`, `longitude`, `altitude`; `query` adds `?q=`, a Google/Apple extension, not RFC 5870                                                |
| `event`                | `VEVENT` in a `VCALENDAR` (RFC 5545) | all-day, UTC or floating times; `end` or `duration`                                                                                            |
| `epc`                  | EPC069-12 Girocode                   | use with variant `EPCQR`                                                                                                                       |
| `swissQr` / `swiss_qr` | Swiss QR bill, SPC 0200              | use with variant `SwissQR`                                                                                                                     |
| `upnQr` / `upn_qr`     | Slovenian UPN QR                     | use with variant `UPNQR`                                                                                                                       |

```js
const writer = await createWriter();
const wifi = writer.payload.wifi({ ssid: "Cafe", password: "correct horse", hidden: true });
const svg = writer.svg("QRCode", wifi);
```

```python
from tapirscan import write

login = write.payload.wifi(ssid="Cafe", password="correct horse", hidden=True)
doc = write.svg("QRCode", login)
```

In Rust the same logic is `tapirscan_write::payload::build(kind, &fields)`
(`Fields` is a list of snake_case names and values; no extra dependencies). The C ABI
(version 10) has the request `op=payload` with `kind=` and `field.<name>=<hex of
UTF-8>`; a repeated key is a repeated field.

### Strict input, no silent changes

- **Single values and lists.** A field given twice is an error, except the fields
  that repeat (`to`, `cc`, `bcc`, `number`, `alternative_scheme`, and the phone,
  email and URL lists of the contact builders). A list where one value is
  expected, or a bare string where a list is expected (`phones: "+4412"`), is
  `invalid_option`; a string is never read letter by letter.
- **Text.** A lone UTF-16 surrogate is `invalid_data` in both bindings (it is not
  text and would otherwise become U+FFFD). `UPNQR` text must be in ISO 8859-2 and
  Swiss QR-bill text in the Swiss Latin set; anything else is `invalid_data`.
- **Line breaks.** CRLF and a lone CR are turned into LF (`%0D%0A` in `mailto`,
  `\n` in vCard and event text), so a stray CR cannot start a new line of the
  format.
- **Wi-Fi.** An SSID that consists only of hex digits is written in double quotes
  (`S:"CAFE"`), as is a password that does so unless it is a raw key (64 hex digits
  for WPA and SAE; 10 or 26 for WEP); readers otherwise take the value for hex
  bytes. A WPA password is 8 to 63 bytes of UTF-8 (non-ASCII letters count by their
  UTF-8 bytes) or 64 hex digits; a SAE password is 1 to 128 bytes of UTF-8; WEP
  keys are 5 or 13 ASCII characters or 10 or 26 hex digits. The quoting of
  all-hex values follows the ZXing convention; it is not verified on real Android
  or iOS devices.
- **Dates.** Python takes `date`, `datetime` and `timedelta` objects as well as text;
  a `datetime` with a time zone is written in UTC.
- **Times.** Event times are fixed-width: `HH:MM` or `HH:MM:SS` (colons optional
  in the compact form), so `12:345Z` is rejected.
- **Amounts.** Integer and decimal amounts are both accepted. A JavaScript
  `number` and a Python `float` are written as plain decimal text with the same
  digits as the shortest round-trip form, without an exponent (`1e-7` is
  `0.0000001`), `-0` as `0`, and a float without trailing zeros (`5.0` is `5`),
  so both bindings write the same text for the same number; pass a string or a
  `Decimal` for exact digits (`"2.50"` keeps its zero). The
  payment builders then check the digits themselves (`epc` always writes two
  decimals). A `Fraction` or a non-finite number is `invalid_option`.
- **Unknown keywords.** Python reports an unknown keyword argument as its own
  `TypeError`; JavaScript reports an unknown option as `WriteError`
  (`invalid_option`).

Known limits, kept on purpose or not done yet:

- vCard and VEVENT lines are not folded at 75 octets (RFC 6350 / 5545); long
  notes make long lines, which most readers accept.
- An event has no `UID` or `DTSTAMP` unless you give `uid` / `timestamp`. RFC 5545
  requires both, and a strict importer may refuse the event without them.
- `url`, `tel` and the contact URLs are checked loosely (a scheme, no spaces; a
  phone alphabet) and not against the full RFCs. A scheme with a dot or a short
  number after the colon (`example.com:8080`, `localhost:3000/x`) is rejected as a
  host and port; write `https://`.
- `geo` `query` is a vendor extension; phones that follow RFC 5870 strictly
  ignore it.

### Payments

**EPC (Girocode).** `epc` writes the version 002 layout: service tag `BCD`, `SCT`,
UTF-8, the beneficiary, the IBAN (spaces are removed, the mod 97 check is
verified), an optional BIC (version 002 allows leaving it out), the amount
(`EUR`, 0.01 to 999999999.99), a four-letter purpose code, either a structured
reference or an unstructured text of up to 140 characters, and information for
the beneficiary. A `reference` that starts with `RF` must be a valid ISO 11649
reference (check digits verified, written without spaces, at most 25 characters);
any other reference is taken as free structured text of up to 35 characters and
is not checked further.
The whole payload is at most 331 bytes. Use `variant: "EPCQR"`: it fixes error
correction level M and rejects text that does not start with `BCD` or is over 331
bytes. The largest legal payload fits in version 12 (the limit is 13).

**Swiss QR bill.** `swissQr` writes the SPC 0200 layout. The IBAN must be a Swiss
or Liechtenstein one; a QR-IBAN needs a `QRR` reference (27 digits, mod 10
recursive check digit verified), a normal IBAN takes `SCOR` (ISO 11649) or `NON`.
`currency` is `CHF` or `EUR` and always required; a QR-IBAN and the QR reference
are for `CHF` only (guidelines 2.10), so `EUR` with a QR-IBAN is `invalid_data`.
The amount is 0.01 to 999999999.99 and is written with two decimals and without
leading zeros (`007.5` is rejected, `7.5` becomes `7.50`). `0.00` is only meant
for the "DO NOT USE FOR PAYMENT" notice (guidelines 4.4, with that text in the
additional information), which the builder does not check. A reference starting
with lower-case `rf` is rejected ("RF in upper case"). Addresses are structured
(type `S`) or combined (type `K`, with `line1` and `line2`); the debtor is all or
nothing. Texts are limited to the character set of guidelines 4.1.1 (U+0020 to
U+007E, U+00A0 to U+00FF, U+0100 to U+017F, U+0218 to U+021B and the euro sign
U+20AC; for example Cyrillic, CJK and a typographic apostrophe are rejected),
may not start or end with a space, and are limited to the field lengths of the
specification and, in all, to 997 UTF-8 bytes (non-ASCII letters count two or
more; a longer bill is `invalid_data`). Guidelines version 2.4 (24 February
2026, chapter 4.2.2) removed the combined address (type `K`); the builder still
writes it so that old bills can be reproduced, but a bank may reject it, so use
structured addresses for new ones. Use
`variant: "SwissQR"`: level M, text starting `SPC`, up to version 25. The
specimen bill of the style guide is version 13.

The Swiss cross is a render option, `swissCross: true` (JS) or
`swiss_cross=True` (Python), valid only with variant `SwissQR` and not together
with a logo. It draws a black square with a white cross, 7/46 of the code's side
(7 mm of a 46 mm code), in `image` and `svg`. The modules it touches and a
one-module margin around it (our choice, not checked against the specification)
are left empty. An alignment pattern that is partly under the cross keeps its
remaining modules as ordinary modules, and one fully under it is not drawn, so
nothing shows through. The code must stay within the error correction budget,
which not every version does: the encoder picks the smallest version from the
natural one up that carries the cross, which is 10 for a short bill (versions
12, 14 and 16 do not fit and are skipped). The tests read the code back with the Tapirscan reader. The writer does not check physical size: the
bill requires modules of at least 0.4 mm, which a 46 mm code meets up to
version 24 (0.407 mm); version 25, the limit of the bill, is 0.393 mm. Print
only after measuring. Readers: Tapirscan, zxing-cpp and OpenCV (square eyes) read
bills with the cross; zbar does not read a code with the specified cross, though
it reads the same code with the cross area left empty. The other readers' results
come from manual measurements with zxing-cpp 3.2.1, OpenCV 5.1.0 and zbar 0.23.95
(pyzbar 0.1.9), not from the tests.

**UPN QR.** `upnQr` writes the 19-line UPN order with its control sum (three
digits and a line feed; the sum counts the characters of the 19 lines including
the line feed after each), dates as `DD.MM.YYYY`, the amount as eleven digits
and the references with their model. Layout, field rules and control sum follow
the ZBS technical standard for UPN QR. A reference is the model and the number
together without spaces (`SI121234-5-67890`, at most 26 characters), so
`SI12 1234-5-67890` is rejected; names, addresses and the purpose may not start
or end with a space. Every text field must be in ISO 8859-2, the character set
of the code (the variant sets the ECI). Use `variant: "UPNQR"`. No byte-exact
specimen of a complete payload was available, so the tests pin a hand-made
example written from the field table (control sum 144), not a ZBS specimen. Test
a UPN code with the target banking app.

```js
const bill = writer.payload.swissQr({
  iban: "CH4431999123000889012",
  currency: "CHF",
  amount: "2500.25",
  reference: "21 00000 00003 13947 14300 09017",
  creditor: {
    name: "Robert Schneider AG",
    street: "Rue du Lac",
    buildingNumber: "1268",
    postalCode: "2501",
    town: "Biel",
    country: "CH",
  },
});
const doc = writer.svg("QRCode", bill, { variant: "SwissQR", swissCross: true });
```

Tests check the specimen EPC payload, the Swiss reference check digits, ISO
11649 `RF18 5390 0754 7034` and published IBAN examples against known answers, read every builder's output
back with Tapirscan's own reader and compare its parsed fields, and decode a
sample of the codes with zxing-cpp.

## Test scenes with ground truth

Two layers make test scenes, and they are kept apart. `scene` is the exact
generator: it draws what you specify, nothing else. `randomScene` /
`random_scene` is the random layer: it draws the options you leave open from a
seed and returns an exact scene, which you can store, edit and `scene` again.
This section covers the exact generator; [random scenes](#random-scenes) follow.

`scene` draws codes onto one canvas, each at its own place and with its own
distortions, then applies camera effects to the whole image. The same input and
seed give the same pixels with the same build. The WebAssembly writer agrees
across machines; native builds use the platform's math library, so their pixels
can differ slightly between platforms.

```js
const { image, codes } = writer.scene({
  width: 1920,
  height: 1080,
  seed: 7,
  background: { type: "clutter" },
  effects: { blur: 0.8, noise: 4, jpegQuality: 70 },
  codes: [
    { format: "QRCode", data: "hello", at: [600, 500], moduleSize: 4, rotate: 20, tilt: [15, -10] },
    { format: "EAN13", data: "400638133393", at: [1300, 600], moduleSize: 2, curve: 30 },
    { format: "DataMatrix", data: "lot 42", at: [900, 300], moduleSize: 3, damage: 0.03 },
  ],
});
```

```python
from tapirscan.write.scenes import Code, scene

sample = scene(
    1920,
    1080,
    [
        Code(
            "QRCode", "hello", at=(600, 500), module_size=4, rotate=20, tilt=(15, -10)
        ),
        Code("EAN13", "400638133393", at=(1300, 600), module_size=2, curve=30),
        Code("DataMatrix", "lot 42", at=(900, 300), module_size=3, damage=0.03),
    ],
    seed=7,
    background={"type": "clutter"},
    effects={"blur": 0.8, "noise": 4, "jpeg_quality": 70},
)
```

Every code needs `at`. The generator draws exactly what its parameters say;
only texture realisations (noise, grain, warp waves, crumple creases, damage
marks, occluder, clutter and decoy shapes) use random numbers, each from its own
seed. A code's `seed` (a number, a `bigint` or decimal digits up to 2^64 - 1)
defaults to the scene `seed` mixed with a key of its format and text (identical
codes are numbered in order), so adding, removing or reordering other codes
never changes it. `channels` is 1 (gray, the default, also with colors) or 4 (RGBA);
a transparent background needs 4.

JavaScript and Python differ only in naming and in how per-code symbol options are passed:

| JavaScript                                      | Python                                                    |
| ----------------------------------------------- | --------------------------------------------------------- |
| camelCase (`moduleSize`, `jpegQuality`)         | snake_case (`module_size`, `jpeg_quality`)                |
| `scene({ width, height, codes, effects, ... })` | `scene(width, height, codes, effects={...}, ...)`         |
| symbol options sit beside the code's fields     | `Code(format, data, ..., options=SymbolOptions(...))`     |
| `encode(...).gridWidth` / `.gridHeight`         | `encode(...).grid_width` / `.grid_height`; `.grid()` rows |

Backgrounds are the same objects in both: `{ type: "solid", color }`,
`{ type: "gradient", from, to, angle }` (`angle` in degrees: 0 brightens towards
the right, 90 towards the bottom; default 0), `{ type: "texture", color, amount }`,
`{ type: "clutter" }`, `{ type: "image", image }` and `{ type: "transparent" }`.
Colors are `RRGGBB` or `RRGGBBAA`; a color with alpha below `ff` needs
`channels: 4`. Only `bottle` colors stay opaque.

### Random scenes

`randomScene` (JavaScript) and `random_scene` (Python) take the same codes with
open options, draw them from the scene `seed` and return the exact scene that
`scene` renders, so what was drawn is visible and editable:

```js
const spec = {
  width: 1920,
  height: 1080,
  seed: 7,
  random: 0.5,
  codes: [
    { format: "QRCode", data: "hello", moduleSize: 4 },
    { format: "EAN13", data: "400638133393", moduleSize: 2, curve: [20, 40], occluders: 2 },
  ],
};
const exact = writer.randomScene(spec); // every option explicit: `at`, `tilt`, `seed`, ...
const { image, codes } = writer.scene(exact);
```

```python
from tapirscan.write.scenes import RandomCode, random_scene

exact = random_scene(
    1920,
    1080,
    [
        RandomCode("QRCode", "hello", module_size=4),
        RandomCode("EAN13", "400638133393", module_size=2, curve=(20, 40), occluders=2),
    ],
    seed=7,
    random=0.5,
)
sample = exact.render()  # same as scene(...) with the fields of `exact`
```

Each open option takes a number (used as it is), `"auto"` (the default: drawn
at the code's `random` strength from the usual range below) or a range
`[lo, hi]` (`(lo, hi)` in Python: drawn uniformly from it at any strength,
ends included). A code without `at` is placed where it fits and overlaps no
other code; one that does not fit is an error. `offCanvas` (0–1, default 0)
lets that share of its width and height lie off the canvas. `random` (0–1,
default 0.5) is the strength of all auto draws: with `random: 0` nothing is
drawn and the code stays plain. Per code `random` overrides the scene's;
`randomEffects` (default `random`) is the strength of the whole-image effects,
and an effect you give, as a number or range, wins. The same seed, spec and
writer build give the same exact scene in JavaScript, Python and Rust.

Every option has its own random stream, keyed by the code's format and text,
so adding or reordering codes, or pinning one option, leaves the other draws as
they were. Rotation is never drawn, and neither are paper effects (`grain`,
`roughEdges`, `fade`), halftone or screen.

| Option                         | Auto draw at `random: 1`                                                      |
| ------------------------------ | ----------------------------------------------------------------------------- |
| `tilt` (yaw, pitch)            | 70 % of the codes: each -40 to 40 degrees                                     |
| `curve`                        | 30 %: 0 to 60                                                                 |
| `warp`                         | 30 %: 0 to 1.5                                                                |
| `crumple`                      | 15 %: 0.3 to 2                                                                |
| `contrast`                     | 50 %: 1 minus 0 to 0.6                                                        |
| `printGrowth`                  | 50 %: -0.25 to 0.25                                                           |
| `damage`                       | 20 %: 0 to 0.06                                                               |
| `occluders`                    | 15 %: one, of a mixed kind (`occluderKind`, `occluderSize` set kind and size) |
| `specular`                     | 30 %: strength 0.3 to 0.9, position -0.6 to 0.6, width 0.16 to 0.4            |
| `bottle` given as a bare color | random proportions; a `curve` of at least 1 is needed                         |

The chances and ranges scale with the strength; at 0.5 about half as many codes
get each option and the ranges are about half as wide. `occluders` is a list
(placed exactly, nothing more drawn), a number 0–20 or a range (that many
drawn). In `specular`, each of `strength`, `position`, `width` can be a number,
`"auto"` or a range.

### On your own photo

Pass a photo as the background and the photo's size as the canvas. Without
effects the photo stays unchanged except where the code is drawn; `codes[0].corners`
says where it landed.

```js
const photo = ctx.getImageData(0, 0, canvas.width, canvas.height); // or a WriterImage
const { image, codes } = writer.scene({
  width: photo.width,
  height: photo.height,
  channels: 4,
  background: { type: "image", image: photo },
  codes: [{ format: "QRCode", data: "hello", at: [400, 300], moduleSize: 5, rotate: 15 }],
});
ctx.putImageData(toImageData(image), 0, 0);
```

```python
from PIL import Image
from tapirscan.write.scenes import Code, scene

photo = Image.open("shelf.jpg")  # or a uint8 NumPy array
out = scene(
    photo.width,
    photo.height,
    [Code("QRCode", "hello", at=(400, 300), module_size=5, rotate=15)],
    channels=4,
    background={"type": "image", "image": photo},
)
out.image.to_pil().convert("RGB").save("shelf_with_code.jpg")
```

The code is printed on a white label by default; `background: "transparent"`
on the code draws the ink straight onto the photo, and `tilt`, `curve` or `contrast`
make it sit in the scene.

### Per code

Every number has one range, the same in Rust, JavaScript and Python (ends
included). A value outside it, or one that is not finite, is an
`invalid_option` error; nothing is clamped. `damageMix` only matters with kind
`mixed`.

| Option                               | Range (default)                            | Effect                                                                                       |
| ------------------------------------ | ------------------------------------------ | -------------------------------------------------------------------------------------------- |
| `at`                                 | pixels (required)                          | centre of the label: the code with its quiet zone, text and longer guard bars                |
| `seed`                               | 0 to 2^64 - 1 (from scene)                 | seed of this code's textures; default: scene seed mixed with a key of format and text        |
| `moduleSize` / `module_size`         | above 0 to 1000 (3)                        | smallest module size in pixels after distortion                                              |
| `rotate`                             | any angle (0)                              | clockwise in-plane rotation in degrees                                                       |
| `tilt`                               | yaw and pitch, each -85 to 85              | perspective tilt in degrees                                                                  |
| `distance`                           | 0.5–100 (2.5)                              | camera distance in label diagonals; smaller is a stronger perspective                        |
| `curve`                              | 0–80 (0)                                   | label on a bottle: degrees its half width wraps around a cylinder (more is a thinner bottle) |
| `bottle`                             | opaque `RRGGBB` or object                  | draws the bottle around a curved label (needs a `curve` of at least 1); see below            |
| `specular`                           | `{ strength, position, width }`            | glossy label: one specular stripe, see below                                                 |
| `sideShade` / `side_shade`           | 0–1 (0.3)                                  | how much the dark sides of a curved label are shaded                                         |
| `samples`                            | whole number, 1–8 (3)                      | samples per pixel and side for anti-aliasing                                                 |
| `halftoneAngles` / `halftone_angles` | four angles (15, 75, 0, 45)                | screen angles in degrees of the black, cyan, magenta and yellow halftone screens             |
| `damageMix` / `damage_mix`           | six weights ≥ 0 (3, 2, 2.6, 1.4, 0.7, 0.3) | scratches, scuffs, voids, blots, dropout, tears in kind `mixed`; not all zero                |
| `warp`                               | 0–10 (0)                                   | wavy paper: how far the print moves at most, in modules                                      |
| `crumple`                            | 0–5 (0)                                    | crumpled paper with sharp folds: height scale in modules (typically 0.5–3)                   |
| `mirror`, `invert`                   | flags                                      | mirrored, light-on-dark                                                                      |
| `foreground`, `background`           | `RRGGBB` or `RRGGBBAA`                     | ink and label colors; background `"transparent"` prints the ink straight on the scene        |
| `contrast`                           | 0–1 (1)                                    | how far ink and paper are apart                                                              |
| `printGrowth` / `print_growth`       | -1 to 1 (0)                                | ink spread in modules (negative: thinner bars)                                               |
| `quietZone` / `quiet_zone`           | as for `image`                             | quiet zone in modules                                                                        |
| `barHeight` / `bar_height`           | whole number, 1–65535                      | bar height of linear codes in modules                                                        |
| `humanReadable`, `guardBars`         | as for `image`                             | [printed text and guard bars](#printed-text-and-guard-bars); distortions apply to them too   |
| `asterisks`                          | flag                                       | `*` around a printed Code 39 line                                                            |
| `grain`                              | 0–1 (0)                                    | paper grain: mottling and fibres that darken paper and ink unevenly; needs a label           |
| `roughEdges` / `rough_edges`         | 0–1 (0)                                    | ragged ink edges: ink bleeds and breaks along the paper's fibres, by up to about 0.4 modules |
| `fade`                               | 0–1 (0)                                    | faded, uneven ink in soft patches and mottles, as from a worn ribbon or an old print         |
| `damage`                             | 0–1 (0)                                    | share of the symbol area damaged; for kind `cells`, share of module cells flipped            |
| `damageKind` / `damage_kind`         | see below (`mixed`)                        | what the damage looks like                                                                   |
| `occluders`                          | list of `{ kind, at, size? }`              | exactly these occluders (below)                                                              |
| `halftone`                           | 0–10 (0)                                   | halftone screen period in modules (0: solid ink)                                             |
| `screen`                             | 0–10 (0)                                   | code shown on a display: pixel pitch in modules (0: printed)                                 |

`specular` has `strength` (0–1: how far the stripe washes ink out towards
white), `position` (-1 to 1) and `width` (0.01–2: the half width where the
stripe has fallen to 1/e, in the units of `position`). On a flat label
`position` is a share of the half label width from the middle (-1 the left
edge, 1 the right edge) and the stripe is a straight band there. On a curved
label (`curve`) it is the same share of the surface angle `curve`, so the
stripe runs along the bottle that far round; tilt yaw turns a curved label and
moves the stripe with it. The dark sides of a curved label are shaded
separately by `sideShade`.

A `bottle` object has `color` and optionally `cap` (`ebebe6`), `top` (0–3, 0.4:
body above the label in label heights), `bottom` (0–5, 1.05), `shoulder`
(0.05–3, 0.7: length of the shoulder), `neck` (0.1–0.95, 0.375: neck radius as a
share of the body's), `neckLength` / `neck_length` (0–3, 0.6) and `capLength` /
`cap_length` (0.05–2, 0.35).

Occluders are given exactly as `{ kind, at, size }`: `at` is where they sit in
shares of the symbol ((0, 0) its top-left, (1, 1) its bottom-right corner, each
-5 to 5) and `size` a factor on their usual size (0.1–5, default 1). A plain
number is only for [random scenes](#random-scenes), where it draws that many
places (`occluderKind`, `occluderSize` set their kind and size there).

Damage kinds:

| `damageKind` | Looks like                                                                         |
| ------------ | ---------------------------------------------------------------------------------- |
| `mixed`      | a worn label: scratches, scuffs, voids, blots and dropout lines, tears rarely      |
| `scratches`  | thin, long, slightly bent scratches that take the ink off                          |
| `scuffs`     | soft, streaky patches rubbed off                                                   |
| `voids`      | small round spots without ink, in clusters                                         |
| `blots`      | ink blots and smears                                                               |
| `dropout`    | thin unprinted lines across the label along the print direction (failed printhead) |
| `tears`      | pieces torn off corners or edges; the scene shows through                          |
| `cells`      | independent module cells flipped                                                   |

Occluders:

| `occluderKind` | Looks like                                        |
| -------------- | ------------------------------------------------- |
| `sticker`      | opaque rounded rectangles of paper or plastic     |
| `tape`         | translucent strips; the code often stays readable |
| `finger`       | a shaded fingertip reaching in from an edge       |
| `dirt`         | clusters of soft, semi-opaque spots               |

Random places often miss the symbol or only graze it. To be sure of a hit, give
`at` inside it, for example (0.5, 0.5), and raise `size`; to keep an occluder
off the symbol, place it well outside with a small size, for example `at`
(0.5, -2.5) and `size` 0.3. Stickers, tape and
dirt are centred on that point; a finger reaches in from the nearest label edge
and ends with its tip there. `covered` in the ground truth says what was hit.

A halftone screen prints ink as dots, solid black included, which keeps small
unprinted gaps; in color scenes black gets its own screen and other inks one per
channel. A `halftone` period close to a camera pixel, or a `screen` pitch close
to one, produces moiré. A display shows its subpixel stripes on colored scenes.

There are no material presets; these combinations are good starting points:

| Material       | Options                                                                                                      |
| -------------- | ------------------------------------------------------------------------------------------------------------ |
| matte paper    | `foreground` `1e1c1c`, `background` `ece9e2`, `grain` 0.25, `roughEdges` 0.15, `printGrowth` 0.08            |
| coarse paper   | `foreground` `2d241c`, `background` `c4a880`, `grain` 0.9, `roughEdges` 0.5, `fade` 0.25, `printGrowth` 0.15 |
| glossy plastic | `foreground` `08080a`, `background` `fafafc`, `specular` (0.5, 0.2, 0.3), `curve` 35, `warp` 0.4             |

A curved label is seen by a level camera: the middle column keeps its shape,
and towards the sides columns narrow, the top and bottom edges curve towards each
other and the surface gets darker. A smaller `distance` curves the edges more.
`moduleSize` stays the smallest module, which is now at the sides, so the middle
grows with `curve`. `corners` are the four symbol corners; the edges between
them are curved (see `outline`). Strong curves are harder to read, above all for 2D and postal
codes.

### Whole image

These go in `effects`; 0 or absent means off, and the ranges are checked like
those of a code.

| Effect                               | Range                        | What it does                                                                                                                                                                                                                                                                 |
| ------------------------------------ | ---------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `gradient`, `vignette`, `shadow`     | 0–1                          | lighting: brightness ramp (mean-neutral), dark corners, soft shadow                                                                                                                                                                                                          |
| `gradientAngle` / `gradient_angle`   | any angle (0)                | direction in which the ramp brightens: 0 to the right, 90 to the bottom                                                                                                                                                                                                      |
| `shadowAngle` / `shadow_angle`       | any angle (0)                | direction in which the shadow lies: 0 the right side is dark, 90 the bottom                                                                                                                                                                                                  |
| `shadowOffset` / `shadow_offset`     | -0.5 to 0.5 (0)              | its edge from the canvas centre, as a share of the shorter side                                                                                                                                                                                                              |
| `shadowSoftness` / `shadow_softness` | 0.001–1 (0.08)               | width of its edge as a share of the shorter side                                                                                                                                                                                                                             |
| `glare`                              | `{ strength, x, y, radius }` | one bright spot: `strength` 0–1 is the share of the way to white at its centre, `x` and `y` (0–1) its centre as fractions of the canvas width and height (0 left/top, 1 right/bottom), `radius` (0.01–1) where it has fallen to 1/e, as a share of the canvas's shorter side |
| `chromatic`                          | 0–50                         | red/blue shift in pixels at the corners (color scenes only)                                                                                                                                                                                                                  |
| `defocus`                            | 0–50                         | defocus blur radius in pixels                                                                                                                                                                                                                                                |
| `blur`                               | 0–50                         | Gaussian blur sigma in pixels                                                                                                                                                                                                                                                |
| `motionBlur` / `motion_blur`         | 0–200                        | motion blur length in pixels                                                                                                                                                                                                                                                 |
| `motionAngle` / `motion_angle`       | any angle                    | its direction in degrees                                                                                                                                                                                                                                                     |
| `downsample`                         | 0 or 1–16                    | render larger, scale down by this factor and back up                                                                                                                                                                                                                         |
| `noise`                              | 0–255                        | Gaussian sensor noise sigma in 8-bit levels                                                                                                                                                                                                                                  |
| `shotNoise` / `shot_noise`           | 0–100                        | signal-dependent noise sigma at full white                                                                                                                                                                                                                                   |
| `saltPepper` / `salt_pepper`         | 0–1                          | share of pixels hit by impulse noise, each moving one channel with a little spread                                                                                                                                                                                           |
| `warmth`                             | -1 to 1 (0)                  | white balance: red gains and blue loses 0.3 × warmth of its level (color scenes)                                                                                                                                                                                             |
| `tint`                               | -1 to 1 (0)                  | white balance: green gains 0.1 × tint of its level (color scenes only)                                                                                                                                                                                                       |
| `gamma`                              | 0 or 0.1–10                  | gamma on the final tones (above 1 darkens)                                                                                                                                                                                                                                   |
| `jpegQuality` / `jpeg_quality`       | 0 or whole number 1–100      | JPEG-like 8×8 block quantisation, with 4:2:0 chroma on color images; 0 is none                                                                                                                                                                                               |

Very small blur values (a fraction of a pixel) can leave the image unchanged.
In a [random scene](#random-scenes), `randomEffects` / `random_effects` (0–1)
draws the effects you do not set, and each effect can be a number or a range;
one you set wins, 0 included.

Backgrounds: solid, gradient, texture, clutter (random shapes and text-like
strokes) or your own image, scaled to cover. `channels: 4` produces RGBA instead
of gray. The default background is plain white (`solid` `ffffff`). `transparent`
gives the image a real alpha channel in which only codes and decoys are opaque
(it needs `channels: 4`); add the code's `background` `"transparent"` to leave
nothing but the ink. The readability fields judge a transparent image over white. The
scanner ignores alpha, so composite a transparent render over an opaque color before
reading it: `flatten(image, "ffffff")` from `tapirscan/write` in JavaScript and
`Image::flatten` in Rust. In Python, `tapirscan.scan(image)` lays it on white itself.

`decoys` (0–255) adds up to that many barcode-like patches that are not codes
(bars of random widths, even zebra stripes, random cells, nested squares),
placed away from the codes. Only as many as find room are drawn; their corners
come back in the result's `decoys`, where a reader should find nothing.

### Ground truth

Each entry of `codes` has `format`, `text` (what a scanner should return),
`corners` (top-left, top-right, bottom-right, bottom-left of the symbol without
quiet zone, in output pixels), `outline`, `moduleSize` (the smallest module size
after distortion), `elementPx` (the smallest bar or cell after print growth and
downsampling), `mirrored` and `inverted`.

`printed` is the line drawn with the code, empty without `humanReadable`.
`corners` and `outline` mean the same with and without text: they enclose the
bars or modules at their nominal height (an ITF bearer box is part of them), not
the text or the longer guard bars. Occluders, `damage` and the readability
fields likewise refer to the bars. Because `at` centres the whole label, printed
text moves the bars of a code placed with `at` up a little.

`outline` is the symbol's edge as a polygon that follows curve, warp and
crumple: 64 points clockwise from the top-left corner, 16 per edge, so the four
`corners` are its points 0, 16, 32 and 48.

The readability fields say whether the finished image still carries the code.
For every module centre of the undamaged symbol the final pixels are compared
with the threshold halfway between the light and dark module levels within a
few modules:

- `margin`: the weakest intact module. 1 is as clean as its neighbours, 0 sits
  on the threshold, negative is on the wrong side. Rotation at small module
  sizes, blur, downsampling, noise and JPEG all lower it. Linear codes report
  the best of five scan lines.
- `marginP5` / `margin_p5`: the 5th percentile, robust to a few bad pixels.
- `errors`: the share of module centres on the wrong side, damaged and
  occluded modules included: what error correction has to absorb.
- `covered`: the share (0–1) of the symbol under occluders, where they are at
  least half opaque: stickers, fingers, dirt and the dense parts of tape;
  shadows do not count. A linear code can have `errors` 0 and a finger over it,
  because one clean scan line is enough; `covered` shows the finger.
- `contrast`: mean light minus mean dark module level, in 8-bit levels.
- `visible`: the share (0–1) of module centres that are on the canvas and face
  the camera; below 1 the code is cut off or turned away on a bottle. Linear
  codes report their best scan line.

On random scenes the Tapirscan reader reads most codes with a positive margin and nearly all codes with no errors; codes with a few percent errors read only sometimes, depending on the error
correction level. The margin only covers the modules: finding the code needs
enough resolution as well (MaxiCode's bullseye, for example, needs about
2–3 px per module).

## Errors

Every rejected payload or option is a `WriteError` in JavaScript and Python
(a `ValueError` subclass in Python) and an `Error` in Rust, with the same stable
`code` in each:

| Code             | Cause                                                                                  |
| ---------------- | -------------------------------------------------------------------------------------- |
| `invalid_data`   | The payload has characters or a length the format cannot encode.                       |
| `data_too_long`  | The payload does not fit the largest symbol the options allow.                         |
| `invalid_option` | An option is unknown, out of range, of the wrong type or does not apply to the format. |
| `unsupported`    | The library was built without the requested operation, such as scenes.                 |
| `internal`       | A bug in the writer.                                                                   |

Option and flag types are checked: a number given as a string, a flag that is
not a boolean, or a fractional `seed` or `decoys` is `invalid_option`, never
silently converted. Rust's `Error` has the first three; the last two come only
through the bindings.

## Coming from other generators

| Library                           | Tapirscan                                                                                      |
| --------------------------------- | ---------------------------------------------------------------------------------------------- |
| ZXing `MultiFormatWriter`         | `encode(format, data, options)`; its `ERROR_CORRECTION` hint is `ecc`, `MARGIN` is `quietZone` |
| zxing-cpp `WriteBarcode`          | `image` / `svg`; `CreatorOptions` maps to the symbol options                                   |
| Zint                              | same symbols for MaxiCode, Han Xin and Kanji QR; `--scale` is `moduleSize`                     |
| bwip-js                           | `writer.image` or `writer.svg`; `scale` is `moduleSize`                                        |
| python-barcode, `qrcode`, `segno` | `tapirscan.write.image` / `svg`, one API for all formats                                       |
| Hand-made test images             | `scene` with a seed, and compare reads against `codes`                                         |

Differences to keep in mind:

- Non-ASCII text gets ECI 26 (UTF-8), or ISO 8859-1 in Code 128; pass bytes to
  write an encoding of your own. See [non-ASCII text](#non-ascii-text).
- Formats with a mandatory check digit (EAN/UPC, Code 32, PZN, MSI, DataBar)
  get it computed; optional ones (Code 39, ITF, 2 of 5, Codabar) need
  `checkDigits: 1`. Code 11 adds two unless `checkDigits` says otherwise.
- `multibyte` reads the payload as Shift JIS (QR, Micro QR, rMQR) or GB 18030
  (Han Xin) and packs characters in Kanji or region modes, like Zint's
  `--fullmultibyte`; ECI 20 (QR, rMQR) and 29/31/32 (Han Xin) turn it on.
- MicroPDF417 uses byte compaction for non-text bytes. The symbols are still
  valid, just larger.
- Zint's `-b ITF14`, `LOGMARS`, `HIBC_QR`, `UPNQR`, `DBAR_OMN` with
  `--height=13` and the like are `variant` here; Zint's composite symbologies
  (`EAN13_CC`, `GS1_128_CC`, …) are the base format plus `composite`.

## Other bindings

The C ABI in `writer/abi` (`tapirscan_write`: `tw_run` with `key=value` request
lines, metadata plus pixel output) is what the JavaScript and Python bindings
use. The Java/Android, Swift, Dart, C and C++ bindings can wrap the same
library: build it per platform with `scripts/build_writer.py --native` (or the
platform's cargo target), ship it next to the scanner library, and add a thin
`encode` / `image` / `svg` / `scene` wrapper that writes the request lines and
parses the reply. Until then, use the Rust crate or the JavaScript and Python
packages.
