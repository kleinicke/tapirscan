# Tapirscan for Python

<!-- mcp-name: io.github.kleinicke/tapirscan-barcode-mcp -->

Read barcodes and QR codes from photos, scans and video frames, and write them.

```sh
pip install tapirscan
```

```python
import tapirscan

for barcode in tapirscan.scan("label.jpg"):
    print(barcode.format, barcode.text)
```

`scan` takes a path, the bytes of an image file, an open file, a Pillow image, a NumPy
array or a PyTorch tensor. It returns a sequence of barcodes, empty if none was read.

[Try the live demo](https://tapirscan.dev) · [Quick start](#quick-start) · [Images](#image-input) · [Results](#results) · [Options](#options) · [Formats](#supported-formats) · [API reference](https://tapirscan.dev/docs/python/api/)

## Installation

Python 3.10+ is required. Platform wheels bundle the native library, for Linux (glibc
2.28+, or musl 1.2+ such as Alpine) and macOS 11+ on x86_64 and ARM64, and for Windows
on x64 and ARM64. Pillow, which reads the image files, is installed with the package.
NumPy and PyTorch are optional.

To build a wheel from source, see
[development](https://github.com/kleinicke/tapirscan/blob/main/docs/DEVELOPMENT.md#install-local-packages).

Switching from [pyzbar](https://github.com/kleinicke/tapirscan/blob/main/docs/MIGRATING_FROM_ZBAR.md) or
[zxing-cpp](https://github.com/kleinicke/tapirscan/blob/main/docs/MIGRATING_FROM_ZXING.md)? There are migration guides, also for
[Tapirscan 1.8 and older](https://github.com/kleinicke/tapirscan/blob/main/docs/API_MIGRATION.md#python).

## Quick start

The result is a sequence, so `if`, `len` and `[0]` work:

```python
result = tapirscan.scan("label.jpg", formats=["QRCode", "EAN13"])
if result:
    barcode = result[0]
    print(barcode.text, barcode.rect, barcode.polygon)
```

`scan_many` uses all CPU cores and yields the results in the order of the images:

```python
from pathlib import Path

paths = sorted(Path("labels").glob("*.jpg"))
for path, result in zip(paths, tapirscan.scan_many(paths)):
    print(path.name, result.texts)
```

A `Scanner` keeps its options for many scans, and several threads can share it:

```python
scanner = tapirscan.Scanner("low", formats=["EAN13", "QRCode"])
for frame in frames:
    print(scanner.scan(frame).texts)
```

A web service gets files that may be anything. `ImageError`, a `ValueError`, says that one
can't be scanned, and `as_dict` gives values for JSON:

```python
try:
    response = tapirscan.scan(upload).as_dict()
except tapirscan.ImageError as error:
    response = {"error": str(error)}
```

In a shell, `tapirscan label.jpg` prints every barcode; see [command line](#command-line).

## Image input

| Image                                     | Notes                                                                                                                                             |
| ----------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| Path, `bytes` of a file, open binary file | Every type that Pillow reads; first page or frame only. A photo is turned upright as its EXIF data say, and all coordinates belong to that image. |
| Pillow image                              | Scanned as it is. `ImageOps.exif_transpose(image)` turns a photo upright.                                                                         |
| NumPy array, PyTorch tensor and the like  | See [array and tensor inputs](#array-and-tensor-inputs).                                                                                          |
| `PixelImage(data, width=640, height=480)` | Raw 8-bit pixels, row by row; `channels` is 1 (gray, the default), 3 or 4, and `stride` the number of bytes from row to row.                      |

An image has 3 to 65,535 pixels per side and at most 256 megapixels. Above 32 megapixels a
reduced copy is scanned, so small barcodes may be missed.

### OpenCV

OpenCV frames have their channels in the order BGR:

```python
result = tapirscan.scan(cv2.imread("label.jpg"), color_order="BGR")
```

For a camera or a video file, use one scanner. It needs only the gray image, which OpenCV
makes fastest:

```python
scanner = tapirscan.Scanner("low", formats=["EAN13", "QRCode"])
capture = cv2.VideoCapture(0)  # or "clip.mp4"
while True:
    ok, frame = capture.read()
    if not ok:
        break
    for barcode in scanner.scan(cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY)):
        print(barcode.text, barcode.rect)
```

### TIFF with tifffile

`tapirscan.scan("label.tif")` reads the first page. This reads every page:

```python
from PIL import Image, ImageSequence

with Image.open("label.tif") as file:
    pages = (page.copy() for page in ImageSequence.Iterator(file))
    results = list(tapirscan.scan_many(pages))
```

For types that Pillow doesn't know, scan the array:

```python
result = tapirscan.scan(tifffile.imread("label.tif", key=0))
```

### PyTorch tensors

```python
result = tapirscan.scan(tensor)  # (channels, height, width) or (height, width)
```

The tensor may be on a GPU and need gradients; it and its graph stay as they are. Scanning
runs on the CPU.

### Array and tensor inputs

- **Shape:** (height, width), (height, width, channels) or (channels, height, width), with
  1, 3 or 4 channels. A leading batch axis of size one is dropped.
- **Colors:** RGB or RGBA, whose alpha is ignored; `color_order="BGR"` for OpenCV.
- **Values:** floats go from 0 (black) to 1 (white), integers from 0 to 255. Other values
  are an `ImageError`, because they show that something is wrong.
- **Other values:** give those of black and white, such as `value_range=(0, 4095)` for a
  12-bit camera or `(-1, 1)` for a normalized tensor. What lies outside is then cut off.
- **16-bit files** need no option: their values go from 0 to 65535.

## Results

`scan` returns a `ScanResult`, a sequence of `Barcode`. Two labels with the same text are
two barcodes.

| `ScanResult` | Meaning                                                  |
| ------------ | -------------------------------------------------------- |
| `texts`      | The text of every barcode, as a list.                    |
| `barcodes`   | The barcodes as a tuple.                                 |
| `image_size` | `ImageSize(width, height)` of the scanned image.         |
| `as_dict()`  | Every field as values for JSON; `bytes` become integers. |

| `Barcode`           | Meaning                                                                                                                  |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| `text`, `format`    | The decoded text and its format. A format equals its name: `barcode.format == "QRCode"`.                                 |
| `polygon`, `center` | The four corners and their mean as `Point(x, y)`, in pixels from the top left of the image.                              |
| `rect`              | The upright `Rect(left, top, width, height)` around the corners. Its `box` suits Pillow: `image.crop(barcode.rect.box)`. |
| `content`           | The fields of a [structured text](#structured-content), or None.                                                         |
| `payload_bytes`     | The data bytes that `text` was made from, for most 2D formats; otherwise None.                                           |
| `gs1`               | Whether the symbol marks its data as GS1; None if its format can't.                                                      |
| `ean_add_on`        | The digits of the [EAN/UPC supplement](#eanupc-supplements).                                                             |
| `support`           | Evidence for the read. The barcodes are sorted by it, highest first.                                                     |
| `as_dict()`         | Every field and `rect` as values for JSON.                                                                               |

The [reference](https://tapirscan.dev/docs/python/api/#barcode) also has the rarer fields:
messages split over several symbols, the parts of a GS1 Composite, the start and stop
characters of a Codabar, symbols that program a reader, and the ISO/IEC 15424
[symbology identifier](https://github.com/kleinicke/tapirscan/blob/main/docs/FORMATS.md#symbology-identifiers) that serial scanners send.

`support` is no probability, and formats count it differently, so the first barcode is not
always the most reliable one. If you know what to expect, choose by format or text.

Results can be pickled, and so can a `Scanner`.

### Structured content

`barcode.content` holds the fields of GS1, Wi-Fi, contact, payment and similar texts. It is
a mapping from name to value:

```python
content = tapirscan.parse_content("WIFI:T:WPA;S:Cafe;P:secret;;")
if content and content.kind == "WiFi":
    print(content["ssid"], content.get("password"))
```

A name that occurs more than once stands for its first value; `content.get_all(name)` and
`content.fields` have all of them. `parse_content` takes a text or a `Barcode`, and
`gs1=True` reads a text as a GS1 element string. The kinds and names are listed in
[structured content](https://github.com/kleinicke/tapirscan/blob/main/docs/CONTENT.md).

### Undecoded regions

`Scanner.inspect` scans like `scan` and returns an `InspectionResult`, which also has:

| Field         | Meaning                                                                                                                                                                                      |
| ------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `undecoded`   | Places that look like barcodes but could not be read, each with a `polygon` and the likely `format` or None. Some are wrong, and an empty tuple does not prove that every barcode was found. |
| `mode`        | The effort of the scan.                                                                                                                                                                      |
| `elapsed_ms`  | Time of the native scan, without the image conversion.                                                                                                                                       |
| `diagnostics` | The engine's own report as a dictionary. Its content can change in every release.                                                                                                            |

### Errors

| Exception                        | When                                                                                                 |
| -------------------------------- | ---------------------------------------------------------------------------------------------------- |
| `ImageError`, a `ValueError`     | The image can't be scanned: unknown or damaged file, wrong shape, too large, or values out of range. |
| `OSError`                        | The file can't be opened, such as a `FileNotFoundError`.                                             |
| `ValueError`, `TypeError`        | An option has an unknown value, or the object is no image at all.                                    |
| `ImportError`                    | The native library is missing or damaged.                                                            |
| `RuntimeError`                   | The scanner was closed.                                                                              |
| `ScannerError`, a `RuntimeError` | The native scanner failed, with its `status` and `message`.                                          |

## Options

`scan(image, ...)`, `scan_many(images, ...)` and `Scanner(...)` take the same options.
`scanner.scan(image, ...)` takes those that describe the image, and `formats` for one scan.

| Option              | Default    | Meaning                                                                                                                                                               |
| ------------------- | ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `formats`           | `"common"` | [What to look for](#supported-formats): a name, a group or a list of them.                                                                                            |
| `mode`              | `"medium"` | The [effort](https://github.com/kleinicke/tapirscan/blob/main/docs/FORMATS.md#effort-levels): `"low"` is the fastest, `"high"` reads some codes that the others miss. |
| `ean_add_on_policy` | `"ignore"` | `"read"` or `"require"` the [EAN/UPC supplement](#eanupc-supplements).                                                                                                |
| `color_order`       | `"RGB"`    | `"BGR"` for arrays from OpenCV.                                                                                                                                       |
| `value_range`       | None       | The values of black and white in [arrays](#array-and-tensor-inputs) and files of more than 8 bits.                                                                    |
| `parallel`          | True       | Whether one scan may use several threads; the results are the same. Not for `scan_many`.                                                                              |
| `workers`           | None       | `scan_many` only: the number of threads; None is one for each CPU.                                                                                                    |
| `return_exceptions` | False      | `scan_many` only: yield the exception of an image that can't be scanned instead of raising it.                                                                        |

`scan_first` takes the options of `scan` and returns one `Barcode`, the first one that is
read, or None. Which one it is does not depend on its place in the image.

### EAN/UPC supplements

`ean_add_on_policy` says what to do with the small code of 2 or 5 digits beside an EAN or
UPC:

| Policy      | Behavior                                                                                         |
| ----------- | ------------------------------------------------------------------------------------------------ |
| `"ignore"`  | Decode the main barcode without reading its supplement.                                          |
| `"read"`    | Try reading the two- or five-digit supplement; keep the main barcode if none is readable.        |
| `"require"` | Return an EAN/UPC barcode only when its supplement is readable. Other formats remain unaffected. |

`barcode.ean_add_on` has its digits; `text`, `polygon` and `rect` describe the main barcode.
Reading supplements takes extra time.

## Supported formats

A ✓ means that the group contains the format. The default is `"common"`. Groups and names
can be mixed, as in `formats=["retail", "QRCode"]`.

<!-- BEGIN GENERATED FORMAT MATRIX -->
<!-- Generated by scripts/generate_formats.py; do not edit. -->
<!-- prettier-ignore -->
| Format identifier | `retail` | `common1D` | `common` | `1D`  | `2D`  | `gs1` | `all` | Scope                                                                          |
| ---               | :---:    | :---:      | :---:    | :---: | :---: | :---: | :---: | ---                                                                            |
| `EAN13`           | ✓        | ✓          | ✓        | ✓     | —     | ✓     | ✓     | EAN-13                                                                         |
| `UPCA`            | ✓        | ✓          | ✓        | ✓     | —     | ✓     | ✓     | UPC-A; normalized from zero-prefixed EAN-13                                    |
| `EAN8`            | ✓        | ✓          | ✓        | ✓     | —     | ✓     | ✓     | EAN-8                                                                          |
| `UPCE`            | ✓        | ✓          | ✓        | ✓     | —     | ✓     | ✓     | UPC-E                                                                          |
| `Code128`         | —        | ✓          | ✓        | ✓     | —     | ✓     | ✓     | Includes GS1-128                                                               |
| `Code39`          | —        | ✓          | ✓        | ✓     | —     | —     | ✓     | Standard characters; full ASCII is Code39Extended                              |
| `ITF`             | —        | ✓          | ✓        | ✓     | —     | ✓     | ✓     | Interleaved 2 of 5                                                             |
| `Codabar`         | —        | —          | —        | ✓     | —     | —     | ✓     |                                                                                |
| `Code93`          | —        | —          | —        | ✓     | —     | —     | ✓     |                                                                                |
| `QRCode`          | —        | —          | ✓        | —     | ✓     | ✓     | ✓     | Model 2; no Model 1 or rMQR                                                    |
| `DataMatrix`      | —        | —          | ✓        | —     | ✓     | ✓     | ✓     | ECC200 and DMRE                                                                |
| `PDF417`          | —        | —          | —        | —     | ✓     | —     | ✓     | Normal/Compact and Macro; no Micro PDF417                                      |
| `Aztec`           | —        | —          | —        | —     | ✓     | —     | ✓     | Compact/full and Rune                                                          |
| `DataBar`         | —        | —          | —        | ✓     | —     | ✓     | ✓     | Omnidirectional, Stacked, Stacked Omnidirectional                              |
| `DataBarExpanded` | —        | —          | —        | ✓     | —     | ✓     | ✓     | Expanded and Expanded Stacked                                                  |
| `MaxiCode`        | —        | —          | —        | —     | ✓     | —     | ✓     | Modes 2–6                                                                      |
| `Code32`          | —        | —          | —        | —     | —     | —     | —     | Opt-in: Italian pharmacy number                                                |
| `PZN`             | —        | —          | —        | —     | —     | —     | —     | Opt-in: German PZN8/PZN7                                                       |
| `MSIPlessey`      | —        | —          | —        | —     | —     | —     | —     | Opt-in: check digit optional, returned with the data                           |
| `Industrial25`    | —        | —          | —        | —     | —     | —     | —     | Opt-in: Industrial (Standard) 2 of 5                                           |
| `Pharmacode`      | —        | —          | —        | —     | —     | —     | —     | Opt-in: Laetus one-track Pharmacode                                            |
| `DataBarLimited`  | —        | —          | —        | ✓     | —     | ✓     | ✓     |                                                                                |
| `MicroQRCode`     | —        | —          | —        | —     | ✓     | —     | ✓     | M1–M4                                                                          |
| `Code39Extended`  | —        | —          | —        | —     | —     | —     | —     | Opt-in: full-ASCII Code 39                                                     |
| `IATA25`          | —        | —          | —        | —     | —     | —     | —     | Opt-in: IATA 2 of 5                                                            |
| `Matrix25`        | —        | —          | —        | —     | —     | —     | —     | Opt-in: Matrix 2 of 5                                                          |
| `Telepen`         | —        | —          | —        | —     | —     | —     | —     | Opt-in: ASCII and self-identifying AIM numeric/mixed modes                     |
| `TelepenNumeric`  | —        | —          | —        | —     | —     | —     | —     | Opt-in: legacy numeric interpretation of ASCII-start labels                    |
| `MicroPDF417`     | —        | —          | —        | —     | —     | —     | —     | Opt-in: all 34 sizes                                                           |
| `RMQRCode`        | —        | —          | —        | —     | —     | —     | —     | Opt-in: all 32 sizes; M/H error correction                                     |
| `RM4SCC`          | —        | —          | —        | —     | —     | —     | —     | UK postal customer codes (CBC): A–Z, 0–9                                       |
| `KIX`             | —        | —          | —        | —     | —     | —     | —     | Dutch PostNL addresses: postcode, house number, X and suffix                   |
| `AustraliaPost`   | —        | —          | —        | —     | —     | —     | —     | FCC 00, 11, 45, 59, 62, 87, 92; N and C customer tables                        |
| `JapanPost`       | —        | —          | —        | —     | —     | —     | —     | Postcode and address: 0–9, -, A–Z                                              |
| `IntelligentMail` | —        | —          | —        | —     | —     | —     | —     | 20-digit tracking code and 0/5/9/11-digit routing ZIP                          |
| `HanXin`          | —        | —          | —        | —     | —     | —     | —     | Versions 1–84; no Unicode, GS1 or URI mode                                     |
| `DotCode`         | —        | —          | —        | —     | —     | —     | —     | Opt-in: dot symbols of 5 to 200 dot columns and rows; not mirrored             |
| `Mailmark`        | —        | —          | —        | —     | —     | —     | —     | Barcode C (66 bars) and barcode L (78 bars)                                    |
| `Code11`          | —        | —          | —        | —     | —     | —     | —     | Digits and dash; check digit C up to 10 data characters, C and K at any length |
| `KoreaPost`       | —        | —          | —        | —     | —     | —     | —     | Six digits and check digit                                                     |
| `POSTNET`         | —        | —          | —        | —     | —     | —     | —     | 5, 9 or 11 digits and check digit                                              |
| `PLANET`          | —        | —          | —        | —     | —     | —     | —     | 11 or 13 digits and check digit                                                |
| `GS1Composite`    | —        | —          | —        | —     | —     | ✓     | —     | Opt-in: combined GS1 element string of linear and 2D parts                     |
| `Datalogic25`     | —        | —          | —        | —     | —     | —     | —     | Opt-in: Datalogic 2 of 5                                                       |

<!-- END GENERATED FORMAT MATRIX -->

Formats without a ✓ are only read if you name them. DotCode, which can also hold GS1 data,
is not in `gs1`: use `formats=["gs1", "DotCode"]`. `tapirscan.BarcodeFormat` has the same
names for editors to complete, such as `BarcodeFormat.QR_CODE`, `tapirscan.FORMAT_GROUPS`
maps each group to its formats, and `list(BarcodeFormat)` is every format. Variants are
explained in the [format guide](https://github.com/kleinicke/tapirscan/blob/main/docs/FORMATS.md).

## Fast scanning

- **Select only the formats you need.** Each 2D format searches the whole image;
  `formats="all"` is for exploration.
- **Use one `Scanner`** for more than one image. `mode="low"` is faster but reads fewer
  blurred and small codes.
- **Servers:** scans release the GIL, and those of one `Scanner` run at the same time.
  Create it once, and pass `parallel=False` if your own threads keep the cores busy. In
  `asyncio` code, scan in a thread, so that the event loop keeps running:

  ```python
  result = await asyncio.to_thread(scanner.scan, image)
  ```

- **Arrays:** `uint8` is the fastest type, gray before RGB before RGBA. Tapirscan makes its
  own gray image, so convert only BGR frames, as in the [OpenCV](#opencv) example.
- **Large photos of large barcodes:** Pillow can decode a JPEG at half its size. Check that
  your smallest codes still read; the coordinates are those of the smaller image:

  ```python
  with Image.open(path) as image:
      image.draft("RGB", (image.width // 2, image.height // 2))
      result = tapirscan.scan(image)
  ```

See [fast end-to-end scanning](https://github.com/kleinicke/tapirscan/blob/main/docs/PERFORMANCE.md) for measured costs.

## Command line

```sh
tapirscan label.jpg
tapirscan --formats qrcode,retail --mode high *.jpg
tapirscan --json label.jpg
uvx tapirscan label.jpg  # without installing it
```

Each barcode is one line with its format and text, separated by a tab, after the file name
if there are several files. Backslashes and control characters in the text are escaped;
`--json` prints one JSON object for each file, with the exact text and every field, or
with an `error` if the file can't be scanned. `-` reads the standard input. The exit status is 0 if a barcode was read, 1 if none was and 2
after an error. `python -m tapirscan` is the same command.

## Generating barcodes

`tapirscan.write` writes every format that the scanner reads:

```python
from tapirscan.write import image, svg

label = image("EAN13", "400638133393", module_size=3, human_readable=True)
label.save("label.png")

page = svg("QRCode", "https://example.com", foreground="1a3a6b")
```

`image` returns a `WrittenImage` with `save` (PNG), `to_pil`, `to_numpy` and its `width`,
`height` and `data`. Jupyter shows it, and `tapirscan.scan(label)` reads it back. `encode`
returns the plain grid of modules.
A payload or option that the format can't carry raises `WriteError`, a `ValueError` whose
`code` is the same in every language; nothing is changed silently.

Sizes can be physical, as in `image("QRCode", text, module_mm=0.5, dpi=300)`, or exact, as
in `width=400`. QR Codes can have rounded shapes, colors and a logo; `verify` draws a code
small, tilted and blurred and reads it back, which is a check of the artwork, not of the
phones that will read it.

`payload` builds the texts of common QR Codes and checks their fields: `url`, `wifi`,
`vcard`, `mecard`, `mailto`, `matmsg`, `tel`, `sms`, `geo`, `event`, `epc` (Girocode),
`swiss_qr` and `upn_qr`:

```python
from tapirscan.write import payload

login = payload.wifi(ssid="Cafe", password="correct horse", security="WPA")
image("QRCode", login).save("wifi.png")
```

### Test images

`scene` draws codes onto a canvas with the distortions you give and returns the exact place
and text of each, to test readers:

```python
from tapirscan.write import Code, scene

sample = scene(
    1280,
    720,
    [
        Code("QRCode", "hello", at=(400, 360), rotate=20, tilt=(15, -10)),
        Code("EAN13", "400638133393", at=(900, 360), module_size=2, curve=30),
    ],
    background={"type": "clutter"},
    effects={"blur": 0.8, "noise": 4, "jpeg_quality": 70},
)
sample.image.save("test.png")
for truth in sample.codes:
    print(truth.format, truth.text, truth.corners)
```

`random_scene` draws the options you leave open from a `seed`, the same ones every time, and
returns the exact scene:

```python
from tapirscan.write import RandomCode, random_scene

exact = random_scene(1280, 720, [RandomCode("QRCode", "hello", curve=(10, 30))], seed=7)
sample = exact.render()
```

Every option is shown in [generating barcodes](https://github.com/kleinicke/tapirscan/blob/main/docs/GENERATING_BARCODES.md) and listed in the
[API reference](https://tapirscan.dev/docs/python/api/write/).

## MCP server for AI assistants

Tapirscan ships an MCP server (`tapirscan-barcode-mcp`) that lets AI assistants
scan, read and generate barcodes and QR codes, including realistic distorted
test images. It runs locally; no API key and no upload.

### Install

Install [uv](https://docs.astral.sh/uv/getting-started/installation/) and add
this to your MCP client. Replace the folder with the one the assistant may read
images from and write files to:

```json
{
  "mcpServers": {
    "barcode": {
      "command": "uvx",
      "args": [
        "--from",
        "tapirscan[mcp]",
        "tapirscan-barcode-mcp",
        "--root",
        "/absolute/path/to/images"
      ]
    }
  }
}
```

Claude Code: `claude mcp add barcode -- uvx --from "tapirscan[mcp]" tapirscan-barcode-mcp --root ~/images`

Without `--root` the server accepts images only as base64 and writes no files.
Paths outside the allowed folders are refused. Python 3.10+ is required.

### Tools

| Tool                   | What it does                                                                                                                                                                                                                                                 |
| ---------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `scan_barcode_image`   | Decode every barcode and QR code in an image (`path` or `image_base64`). Returns text, format and position of each. Options: `formats` (`common`, `retail`, `1D`, `2D`, `gs1`, `all`, or names such as `QRCode,EAN13`) and `mode` (`low`, `medium`, `high`). |
| `generate_barcode`     | Create a code as PNG (returned inline) or SVG. Takes `format`, `data`, `options` (error correction, module size, colors, human-readable text, size) and `save_to`. `check_readable` scans the result back at small sizes, slight rotation and blur.          |
| `render_barcode_scene` | Draw codes into a synthetic photo with tilt, curvature, damage, blur, noise, glare and JPEG artefacts (presets `clean`, `mild`, `phone_photo`, `bad_print`). Returns the exact position of every code for testing readers.                                   |
| `list_barcode_formats` | Formats that can be generated and scanned, and the scan keywords.                                                                                                                                                                                            |

### Example requests

- "Read the barcodes in `shelf.jpg` and list the product numbers."
- "Make a QR code for https://example.com as SVG with a dark blue foreground."
- "Create an EAN-13 for 4006381333931 with the digits printed, 400 px wide."
- "Render a tilted, blurry photo with a Data Matrix and a Code 128, then scan it."

### Notes

Reading uses Tapirscan's Medium mode by default; use `high` for
small, blurry or damaged codes. Opt-in formats (postal codes, Han Xin,
MicroPDF417, Telepen and others) must be named in `formats`. A successful scan
shows what Tapirscan reads, not what every phone or handheld scanner reads.

## License

Tapirscan is dual-licensed under **MIT OR Apache-2.0**, at your option.
See the [full license texts](https://tapirscan.dev/license/).
Third-party components retain their own licenses and notices.
