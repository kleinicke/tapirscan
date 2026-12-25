# Python API reference

```python
import tapirscan

for barcode in tapirscan.scan("label.jpg"):
    print(barcode.format, barcode.text)
```

The [Python guide](README.md) explains installation, images and speed with examples.
Generating barcodes has [its own reference](API_WRITE.md).

**[Scanning](#scanning)**

- [`scan`](#scan): Read the barcodes of one image.
- [`scan_many`](#scan_many): Scan many images on several threads and yield each with its result, in order.
- [`Scanner`](#scanner): Options for many scans, checked once.
- [`scan_first`](#scan_first): Return one barcode, the first one that is read, or None.

**[Results](#results)**

- [`ScanResult`](#scanresult): The barcodes of one image, a sequence that is empty if none was read.
- [`Barcode`](#barcode): One barcode that was read.
- [`Rect`](#rect): An upright rectangle in whole pixels.
- [`Point`](#point): A position in pixels.
- [`ImageSize`](#imagesize): The size of an image in pixels.
- [`StructuredAppend`](#structuredappend): The place of a symbol in a message that is split over several symbols.
- [`Composite`](#composite): The parts of a GS1 Composite read.

**[Structured content](#structured-content)**

- [`Content`](#content): The fields of a structured text, a mapping from name to value.
- [`parse_content`](#parse_content): Find the fields of a structured text, as `scan` does for `Barcode.content`.
- [`ContentKind`](#contentkind): What a structured text is; the value of `Content.kind`.

**[Formats](#formats)**

- [`BarcodeFormat`](#barcodeformat): The format names as an enum, each member equal to its name.
- [`FORMAT_GROUPS`](#format_groups): The formats of each group.
- [`FormatSelection`](#formatselection): A format, a group such as `"1D"`, or any iterable of them.
- [`Format`](#format): The name of one format.
- [`FormatGroup`](#formatgroup): The name of a group in `FORMAT_GROUPS`.

**[Images and options](#images-and-options)**

- [`ImageInput`](#imageinput): A path, the bytes of an image file, an open binary file, a Pillow image, an array, a tensor or raw pixels.
- [`PixelImage`](#pixelimage): Raw 8-bit pixels, for cameras and decoders without an array type.
- [`ColorOrder`](#colororder): The channel order of an array.
- [`Mode`](#mode): The effort of a scan.
- [`EanAddOnPolicy`](#eanaddonpolicy): What to do with the small code of 2 or 5 digits beside an EAN or UPC.

**[Places that were not read](#places-that-were-not-read)**

- [`InspectionResult`](#inspectionresult): A scan result with its time, the places that were not read, and diagnostics.
- [`UndecodedRegion`](#undecodedregion): A place that looks like a barcode but could not be read.

**[Errors and version](#errors-and-version)**

- [`ImageError`](#imageerror): The image can't be scanned.
- [`ScannerError`](#scannererror): The native scanner failed.
- [`__version__`](#__version__): The version of the package.

## Scanning

### scan

```python
tapirscan.scan(
    image, *, formats=None, mode="medium", ean_add_on_policy="ignore",
    color_order="RGB", value_range=None, parallel=True
) -> ScanResult
```

Read the barcodes of one image.

Use a [`Scanner`](#scanner) or [`scan_many`](#scan_many) for many images.

**Parameters**

- `image` ([`ImageInput`](#imageinput)): A path, the bytes of an image file, an open binary file, a Pillow image,
  an array (NumPy, OpenCV) or PyTorch tensor of shape (height, width),
  (height, width, channels) or (channels, height, width), or a [`PixelImage`](#pixelimage).
  It has 3 to 65,535 pixels per side and at most 256 megapixels. A file is
  turned upright as its EXIF orientation says, a Pillow image is not. Of
  several pages or frames in a file, the first is read. Transparent parts are
  laid on white, but the alpha channel of an array is ignored.
- `formats` ([`FormatSelection`](#formatselection) or `None`): What to look for: names such as `"QRCode"`, groups (see
  [`FORMAT_GROUPS`](#format_groups)) or a mix of them in any iterable. Fewer formats are
  faster. None means `"common"`: EAN, UPC, Code 128, Code 39, ITF, QR Code
  and Data Matrix.
- `mode` ([`Mode`](#mode)): The effort: `"low"` is the fastest, `"high"` is the slowest and reads some
  codes that the others miss.
- `ean_add_on_policy` ([`EanAddOnPolicy`](#eanaddonpolicy)): Whether to `"ignore"`, `"read"` or `"require"` the small
  code of 2 or 5 digits beside an EAN or UPC.
- `color_order` ([`ColorOrder`](#colororder)): `"BGR"` for arrays from OpenCV. Other images know their order.
- `value_range` (`tuple[float, float]` or `None`): The values of black and white in an array, a tensor or an image of
  more than 8 bits, such as `(0, 4095)` for 12 bits; what lies outside is cut
  off. None means 0 to 1 for floats, 0 to 65535 for 16-bit files and 0 to 255
  for other integers, and values outside are an error. A Pillow image or file
  of floats may also hold 0 to 255.
- `parallel` (`bool`): Whether the scan may use several threads. The results are the same.

**Returns** [`ScanResult`](#scanresult): A sequence of [`Barcode`](#barcode), empty if none was read.

**Raises**

- [`ImageError`](#imageerror): The image can't be scanned: no known file type, damaged, empty, too
  large, or with values outside the expected range. It is a `ValueError`.
- `OSError`: The file can't be opened, such as a `FileNotFoundError`.
- `ValueError`: An option has an unknown value.
- `ImportError`: The native library is missing or damaged.

```python
>>> for barcode in tapirscan.scan("label.jpg"):
...     print(barcode.format, barcode.text)
```

### scan_many

```python
tapirscan.scan_many(
    images, *, formats=None, mode="medium", ean_add_on_policy="ignore",
    color_order="RGB", value_range=None, workers=None, return_exceptions=False
) -> Iterator[tuple[ImageInput, ScanResult | Exception]]
```

Scan many images on several threads and yield each with its result, in order.

The iterable is read ahead by at most two images per worker, so a generator needs
little memory. An array must not change until its result is there. To stop early,
just leave the loop. For a live camera use a [`Scanner`](#scanner): here a result can wait until
the next image arrives.

**Parameters**

- `images` ([`Iterable[ImageInput]`](#imageinput)): Any iterable of what [`scan`](#scan) accepts, such as paths or video frames.
- `formats` ([`FormatSelection`](#formatselection) or `None`): As in [`scan`](#scan).
- `mode` ([`Mode`](#mode)): As in [`scan`](#scan).
- `ean_add_on_policy` ([`EanAddOnPolicy`](#eanaddonpolicy)): As in [`scan`](#scan).
- `color_order` ([`ColorOrder`](#colororder)): As in [`scan`](#scan).
- `value_range` (`tuple[float, float]` or `None`): As in [`scan`](#scan).
- `workers` (`int` or `None`): Number of threads. None means one for each CPU that this process may
  use.
- `return_exceptions` (`bool`): Yield the exception of an image that can't be scanned instead
  of raising it, which ends the scan.

**Returns** [`Iterator[tuple[ImageInput, ScanResult | Exception]]`](#imageinput)

**Raises**

- [`ImageError`](#imageerror): As in [`scan`](#scan), when the result of the image is due.
- `ValueError`: An option has an unknown value; raised by the call itself.
- `ImportError`: The native library is missing or damaged.

```python
>>> for path, result in tapirscan.scan_many(Path("labels").glob("*.jpg")):
...     print(path.name, result.values)
>>> with Image.open("pages.tiff") as file:  # Every page.
...     pages = (page.copy() for page in ImageSequence.Iterator(file))
...     results = [result for _, result in tapirscan.scan_many(pages)]
```

### Scanner

```python
tapirscan.Scanner(
    mode="medium", *, formats=None, ean_add_on_policy="ignore", parallel=True
)
```

Options for many scans, checked once.

Threads can share a scanner; their scans run at the same time. It can be copied and
pickled, which copies the options. Closing it is optional: it frees the memory of
the native scanners at once, not when the object goes.

**Parameters**

- `mode` ([`Mode`](#mode)): The effort: `"low"` is the fastest, `"high"` is the slowest and reads some
  codes that the others miss.
- `formats` ([`FormatSelection`](#formatselection) or `None`): What to look for, as in [`tapirscan.scan`](#scan).
- `ean_add_on_policy` ([`EanAddOnPolicy`](#eanaddonpolicy)): Whether to `"ignore"`, `"read"` or `"require"` the small
  code of 2 or 5 digits beside an EAN or UPC.
- `parallel` (`bool`): Whether one scan may use several threads. The results are the same.

**Raises**

- `ValueError`: An option has an unknown value.
- `ImportError`: The native library is missing or damaged.

```python
>>> scanner = tapirscan.Scanner(formats=["retail", "QRCode"])
>>> for frame in frames:
...     print(scanner.scan(frame, color_order="BGR").values)
```

**Fields**

- `mode` ([`Mode`](#mode)): The effort.
- `formats` ([`tuple[BarcodeFormat, ...]`](#barcodeformat)): The formats that [`scan`](#scannerscan) looks for, with groups expanded.
- `ean_add_on_policy` ([`EanAddOnPolicy`](#eanaddonpolicy)): What to do with the add-on symbol of an EAN or UPC.
- `parallel` (`bool`): Whether one scan may use several threads.

#### Scanner.scan

```python
Scanner.scan(image, *, formats=None, color_order="RGB", value_range=None) -> ScanResult
```

Read the barcodes of one image.

**Parameters**

- `image` ([`ImageInput`](#imageinput)): As in [`tapirscan.scan`](#scan).
- `formats` ([`FormatSelection`](#formatselection) or `None`): What to look for in this image instead of the scanner's formats.
- `color_order` ([`ColorOrder`](#colororder)): As in [`tapirscan.scan`](#scan).
- `value_range` (`tuple[float, float]` or `None`): As in [`tapirscan.scan`](#scan).

**Returns** [`ScanResult`](#scanresult)

**Raises**

- [`ImageError`](#imageerror): The image can't be scanned.
- `RuntimeError`: The scanner is closed.

#### Scanner.scan_first

```python
Scanner.scan_first(
    image: ImageInput,
    *,
    formats: FormatSelection | None = None,
    color_order: ColorOrder = "RGB",
    value_range: tuple[float, float] | None = None,
) -> Barcode | None
```

Return one barcode, the first one that is read, or None.

Which one it is does not depend on its place in the image. The arguments and
errors are those of [`scan`](#scannerscan).

**Returns** [`Barcode`](#barcode) or `None`

#### Scanner.inspect

```python
Scanner.inspect(
    image: ImageInput,
    *,
    formats: FormatSelection | None = None,
    color_order: ColorOrder = "RGB",
    value_range: tuple[float, float] | None = None,
) -> InspectionResult
```

Scan like [`scan`](#scannerscan) and also report the time and the places that were not read.

The arguments and errors are those of [`scan`](#scannerscan).

**Returns** [`InspectionResult`](#inspectionresult)

#### Scanner.close

```python
Scanner.close()
```

Free the native scanners. Scans that are running finish first.

### scan_first

```python
tapirscan.scan_first(
    image: ImageInput,
    *,
    formats: FormatSelection | None = None,
    mode: Mode = "medium",
    ean_add_on_policy: EanAddOnPolicy = "ignore",
    color_order: ColorOrder = "RGB",
    value_range: tuple[float, float] | None = None,
    parallel: bool = True,
) -> Barcode | None
```

Return one barcode, the first one that is read, or None.

Which one it is does not depend on its place in the image. The arguments and errors
are those of [`scan`](#scan).

**Returns** [`Barcode`](#barcode) or `None`

```python
>>> barcode = tapirscan.scan_first("ticket.png", formats="QRCode")
>>> print(barcode.text if barcode else "no code")
```

## Results

### ScanResult

`class tapirscan.ScanResult(Sequence[Barcode])`

The barcodes of one image, a sequence that is empty if none was read.

Barcodes with more `support` come first.

```python
>>> result = tapirscan.scan("ticket.png")
>>> if result:
...     print(len(result), result[0].text)
>>> [ticket] = result  # Exactly one barcode, otherwise a ValueError.
```

**Fields**

- `barcodes` ([`tuple[Barcode, ...]`](#barcode)): The barcodes as a tuple.
- `image_size` ([`ImageSize`](#imagesize)): Size of the scanned image; of a file, after it was turned upright.
- `values` (`list[str]`): The text of every barcode.

#### ScanResult.as_dict

```python
ScanResult.as_dict() -> dict[str, Any]
```

Return `values` and the fields as values for JSON, without `diagnostics`.

See [`Barcode.as_dict`](#barcodeas_dict).

### Barcode

`class tapirscan.Barcode`

One barcode that was read.

**Fields**

- `text` (`str`): Decoded text.
- `format` ([`BarcodeFormat`](#barcodeformat)): Format, which equals its name: `barcode.format == "QRCode"`.
- `polygon` ([`tuple[Point, Point, Point, Point]`](#point)): The corners, in pixels of the scanned image; they can lie just outside it.
- `payload_bytes` (`bytes` or `None`): The data bytes that `text` was made from, if the format's reader keeps them.
- `content` ([`Content`](#content) or `None`): The fields of a structured text such as a Wi-Fi login or GS1 data.
- `gs1` (`bool` or `None`): Whether the symbol marks its data as GS1; None if its format can't.
- `ean_add_on` (`str` or `None`): Digits of the add-on symbol, with `ean_add_on_policy="read"` or `"require"`.
- `structured_append` ([`StructuredAppend`](#structuredappend) or `None`): The place in a message that is split over several symbols.
- `composite` ([`Composite`](#composite) or `None`): The parts of a GS1 Composite read.
- `symbology_identifier` (`str` or `None`): ISO/IEC 15424 identifier ("AIM identifier") such as `"]C1"`, which tells a
  receiver of `text` its symbology and whether it is GS1 data; None for formats
  without a code of their own. `"]E0"` needs 13 digits, also for UPC-A and UPC-E.
- `codabar_start_stop` (`str` or `None`): Start and stop character of a Codabar symbol, such as `"AB"`; not in `text`.
- `reader_initialization` (`bool` or `None`): Whether the symbol is meant to program a reader; None if its format can't.
- `support` (`int`): Evidence for the read, by which a result is sorted. It is no probability, and
  formats count it differently.
- `rect` ([`Rect`](#rect)): The upright rectangle around the corners, cut at the left and top edge.
- `center` ([`Point`](#point)): The mean of the corners.

#### Barcode.as_dict

```python
Barcode.as_dict() -> dict[str, Any]
```

Return every field and `rect` as values for JSON; bytes become integers.

### Rect

`class tapirscan.Rect(NamedTuple)`

An upright rectangle in whole pixels.

Pillow's `crop` takes its `box`: `image.crop(barcode.rect.box)`.

**Fields**

- `left` (`int`): First column, never below 0.
- `top` (`int`): First row, never below 0.
- `width` (`int`): Number of columns.
- `height` (`int`): Number of rows.
- `right` (`int`): First column to the right of the rectangle.
- `bottom` (`int`): First row below the rectangle.
- `box` (`tuple[int, int, int, int]`): The four edges as `(left, top, right, bottom)`.

### Point

`class tapirscan.Point(NamedTuple)`

A position in pixels.

**Fields**

- `x` (`float`): Distance from the left edge of the image.
- `y` (`float`): Distance from the top edge of the image.

### ImageSize

`class tapirscan.ImageSize(NamedTuple)`

The size of an image in pixels.

**Fields**

- `width` (`int`): Width in pixels.
- `height` (`int`): Height in pixels.

### StructuredAppend

`class tapirscan.StructuredAppend`

The place of a symbol in a message that is split over several symbols.

**Fields**

- `index` (`int`): Position in the sequence, counted from 1.
- `count` (`int`): Number of symbols in the sequence.
- `id` (`str` or `None`): Identifier of the sequence, if the symbol has one.
- `parity` (`int` or `None`): Parity of the whole message, if the symbol has one.

### Composite

`class tapirscan.Composite`

The parts of a GS1 Composite read.

[`Barcode.text`](#barcode) starts with the element string of the linear symbol; that of the 2D
component follows.

**Fields**

- `linear_format` ([`BarcodeFormat`](#barcodeformat)): Format of the linear symbol.
- `linear_length` (`int`): Characters of [`Barcode.text`](#barcode) that belong to the linear symbol.

## Structured content

### Content

`class tapirscan.Content(Mapping[str, str])`

The fields of a structured text, a mapping from name to value.

A name that occurs more than once stands for its first value; [`get_all`](#contentget_all) and
`fields` have the others. The names are data, such as `"givenName"`, and the same in
every language: [docs/CONTENT.md](../../docs/CONTENT.md) lists them for each kind.

```python
>>> content = parse_content("WIFI:T:WPA;S:Cafe;P:secret;;")
>>> content.kind, content["ssid"], content.get("hidden")
('WiFi', 'Cafe', None)
```

**Fields**

- `kind` ([`ContentKind`](#contentkind)): What the text is, such as `"GS1"` or `"WiFi"`.
- `fields` (`tuple[tuple[str, str], ...]`): Every name and value in the order of the text; never empty.

#### Content.get_all

```python
Content.get_all(name: str) -> list[str]
```

Return every value of a name, in the order of the text.

### parse_content

```python
tapirscan.parse_content(source, *, gs1=None) -> Content | None
```

Find the fields of a structured text, as [`scan`](#scan) does for [`Barcode.content`](#barcode).

**Parameters**

- `source` (`str` or [`Barcode`](#barcode)): A text, or a barcode, whose format settles what a text alone leaves
  open, such as whether 14 digits are a GTIN or a Leitcode.
- `gs1` (`bool` or `None`): Whether the text is a GS1 element string with GS (0x1D) as separator.
  None takes it from the barcode; for a text it means no.

**Returns** [`Content`](#content) or `None`: The content, or None for a text without a known structure.

```python
>>> parse_content("https://example.com").kind
'URL'
```

### ContentKind

What a structured text is; the value of [`Content.kind`](#content).

One of `"GS1"`, `"URL"`, `"Email"`, `"Phone"`, `"SMS"`, `"Geo"`, `"WiFi"`, `"Contact"`,
`"Calendar"`, `"SwissQRBill"`, `"EPCPayment"`, `"HIBC"`, `"VIN"`, `"AAMVA"`, `"ISBN"`,
`"Leitcode"`, `"Identcode"`, `"UPUS10"`, `"DPD"`, `"UPNQR"`, `"Mailmark2D"`.

## Formats

### BarcodeFormat

`class tapirscan.BarcodeFormat(str, Enum)`

The format names as an enum, each member equal to its name.

| Member              | Name                | Groups                                             |
| ------------------- | ------------------- | -------------------------------------------------- |
| `EAN13`             | `"EAN13"`           | `retail`, `common1D`, `common`, `1D`, `gs1`, `all` |
| `UPCA`              | `"UPCA"`            | `retail`, `common1D`, `common`, `1D`, `gs1`, `all` |
| `EAN8`              | `"EAN8"`            | `retail`, `common1D`, `common`, `1D`, `gs1`, `all` |
| `UPCE`              | `"UPCE"`            | `retail`, `common1D`, `common`, `1D`, `gs1`, `all` |
| `CODE128`           | `"Code128"`         | `common1D`, `common`, `1D`, `gs1`, `all`           |
| `CODE39`            | `"Code39"`          | `common1D`, `common`, `1D`, `all`                  |
| `ITF`               | `"ITF"`             | `common1D`, `common`, `1D`, `gs1`, `all`           |
| `CODABAR`           | `"Codabar"`         | `1D`, `all`                                        |
| `CODE93`            | `"Code93"`          | `1D`, `all`                                        |
| `QR_CODE`           | `"QRCode"`          | `common`, `2D`, `gs1`, `all`                       |
| `DATA_MATRIX`       | `"DataMatrix"`      | `common`, `2D`, `gs1`, `all`                       |
| `PDF417`            | `"PDF417"`          | `2D`, `all`                                        |
| `AZTEC`             | `"Aztec"`           | `2D`, `all`                                        |
| `DATA_BAR`          | `"DataBar"`         | `1D`, `gs1`, `all`                                 |
| `DATA_BAR_EXPANDED` | `"DataBarExpanded"` | `1D`, `gs1`, `all`                                 |
| `MAXI_CODE`         | `"MaxiCode"`        | `2D`, `all`                                        |
| `CODE32`            | `"Code32"`          | only by name                                       |
| `PZN`               | `"PZN"`             | only by name                                       |
| `MSI_PLESSEY`       | `"MSIPlessey"`      | only by name                                       |
| `INDUSTRIAL25`      | `"Industrial25"`    | only by name                                       |
| `PHARMACODE`        | `"Pharmacode"`      | only by name                                       |
| `DATA_BAR_LIMITED`  | `"DataBarLimited"`  | `1D`, `gs1`, `all`                                 |
| `MICRO_QR_CODE`     | `"MicroQRCode"`     | `2D`, `all`                                        |
| `CODE39EXTENDED`    | `"Code39Extended"`  | only by name                                       |
| `IATA25`            | `"IATA25"`          | only by name                                       |
| `MATRIX25`          | `"Matrix25"`        | only by name                                       |
| `TELEPEN`           | `"Telepen"`         | only by name                                       |
| `TELEPEN_NUMERIC`   | `"TelepenNumeric"`  | only by name                                       |
| `MICRO_PDF417`      | `"MicroPDF417"`     | only by name                                       |
| `RMQR_CODE`         | `"RMQRCode"`        | only by name                                       |
| `RM4SCC`            | `"RM4SCC"`          | only by name                                       |
| `KIX`               | `"KIX"`             | only by name                                       |
| `AUSTRALIA_POST`    | `"AustraliaPost"`   | only by name                                       |
| `JAPAN_POST`        | `"JapanPost"`       | only by name                                       |
| `INTELLIGENT_MAIL`  | `"IntelligentMail"` | only by name                                       |
| `HAN_XIN`           | `"HanXin"`          | only by name                                       |
| `DOT_CODE`          | `"DotCode"`         | only by name                                       |
| `MAILMARK`          | `"Mailmark"`        | only by name                                       |
| `CODE11`            | `"Code11"`          | only by name                                       |
| `KOREA_POST`        | `"KoreaPost"`       | only by name                                       |
| `POSTNET`           | `"POSTNET"`         | only by name                                       |
| `PLANET`            | `"PLANET"`          | only by name                                       |
| `GS1_COMPOSITE`     | `"GS1Composite"`    | `gs1`                                              |
| `DATALOGIC25`       | `"Datalogic25"`     | only by name                                       |

### FORMAT_GROUPS

`FORMAT_GROUPS: Mapping[FormatGroup, tuple[BarcodeFormat, ...]]`

The formats of each group. `"common"` is the default, `"gs1"` is GS1's formats with
the opt-in GS1 Composite but without DotCode, and `"all"` is `"1D"` and `"2D"`;
`list(BarcodeFormat)` is every format, the opt-in ones too.

### FormatSelection

A format, a group such as `"1D"`, or any iterable of them.

Type: [`Format`](#format), [`BarcodeFormat`](#barcodeformat), [`FormatGroup`](#formatgroup) or [`Iterable[Format | BarcodeFormat | FormatGroup]`](#format).

### Format

The name of one format.

The names are in the table of [`BarcodeFormat`](#barcodeformat).

### FormatGroup

The name of a group in [`FORMAT_GROUPS`](#format_groups).

One of `"retail"`, `"common1D"`, `"common"`, `"1D"`, `"2D"`, `"gs1"`, `"all"`.

## Images and options

### ImageInput

A path, the bytes of an image file, an open binary file, a Pillow image, an array, a
tensor or raw pixels.

### PixelImage

`class tapirscan.PixelImage`

Raw 8-bit pixels, for cameras and decoders without an array type.

```python
>>> PixelImage(bytes(640 * 480), width=640, height=480)
PixelImage(width=640, height=480, channels=1, stride=None)
```

**Fields**

- `data` (`bytes`, `bytearray` or `memoryview`): The pixels, row by row; not an encoded file such as a PNG.
- `width` (`int`): Width in pixels.
- `height` (`int`): Height in pixels.
- `channels` (`int`, default `1`): 1 (gray), 3 (RGB) or 4 (RGBA, whose alpha is ignored).
- `stride` (`int` or `None`): Bytes from one row to the next; None means `width * channels`.

### ColorOrder

The channel order of an array.

One of `"RGB"`, `"BGR"`.

### Mode

The effort of a scan.

One of `"low"`, `"medium"`, `"high"`.

### EanAddOnPolicy

What to do with the small code of 2 or 5 digits beside an EAN or UPC.

One of `"ignore"`, `"read"`, `"require"`.

## Places that were not read

### InspectionResult

`class tapirscan.InspectionResult(ScanResult)`

A scan result with its time, the places that were not read, and diagnostics.

**Fields**

- `mode` ([`Mode`](#mode)): Effort of the scan.
- `elapsed_ms` (`float`): Time of the native scan in milliseconds, without the image conversion.
- `undecoded` ([`tuple[UndecodedRegion, ...]`](#undecodedregion)): Places that look like barcodes but could not be read.
- `diagnostics` (`dict[str, Any]`): The engine's own report. Its content can change in every release.

### UndecodedRegion

`class tapirscan.UndecodedRegion`

A place that looks like a barcode but could not be read.

**Fields**

- `polygon` ([`tuple[Point, Point, Point, Point]`](#point)): The corners, in pixels of the scanned image.
- `format` ([`BarcodeFormat`](#barcodeformat) or `None`): The likely format, or None.

## Errors and version

### ImageError

`class tapirscan.ImageError(ValueError)`

The image can't be scanned.

Its file type is unknown, or it is damaged, empty, too large, or has values outside
the expected range.

### ScannerError

`class tapirscan.ScannerError(RuntimeError)`

The native scanner failed. The image is not the reason: see [`ImageError`](#imageerror).

**Fields**

- `status`: Native status code.
- `message`: What went wrong.

### \_\_version\_\_

`__version__: str`

The version of the package.
