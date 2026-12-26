# Python API reference: generating barcodes

```python
from tapirscan import write

write.image("EAN13", "400638133393", module_size=3).save("label.png")
page = write.svg("QRCode", "https://example.com")
```

`tapirscan.write` needs nothing but the installed package. The guide
[Generating barcodes](../../docs/GENERATING_BARCODES.md) shows every option with
examples; reading barcodes has [its own reference](API.md).

**[Barcodes](#barcodes)**

- [`image`](#image): Draw a barcode as an image.
- [`svg`](#svg): Draw a barcode as an SVG document.
- [`encode`](#encode): Encode text or bytes into the grid of a symbol's modules.
- [`verify`](#verify): Draw a barcode small, tilted and blurred, and check that Tapirscan reads it.
- [`WrittenImage`](#writtenimage): A drawn image, gray or RGBA.
- [`EncodedSymbol`](#encodedsymbol): The grid of a symbol's modules, without the quiet zone.

**[Options](#options)**

- [`RenderOptions`](#renderoptions): Encoder and drawing options.
- [`SymbolOptions`](#symboloptions): Encoder options.
- [`Padding`](#padding): The space around the finished image in pixels.
- [`QuietZone`](#quietzone): The free space around a code in modules.
- [`Logo`](#logo): A picture for the middle of a QR Code, and its size.
- [`Variant`](#variant): An application of a format, with its own rules for the data.
- [`ModuleShape`](#moduleshape): The shape of the data modules of a QR Code; `"square"` is the plain code.
- [`EyeShape`](#eyeshape): The shape of the finder patterns (eyes) of a QR Code.

**[Formats](#formats)**

- [`WRITE_FORMATS`](#write_formats): Every `WriteFormat`.
- [`WriteFormat`](#writeformat): A format the writer encodes, named as in the reader.
- [`Payload`](#payload): The data of a barcode, as text or as bytes.

**[Checks and errors](#checks-and-errors)**

- [`VerifyResult`](#verifyresult): What `verify` found.
- [`VerifyContrast`](#verifycontrast): WCAG contrast ratios (1 to 21), transparent colors taken over white.
- [`VerifyFailure`](#verifyfailure): One render the scanner did not read back as the encoded text.
- [`WriteError`](#writeerror): The writer rejects a payload or an option.
- [`WriteErrorCode`](#writeerrorcode): The cause of a `WriteError`.

**[Test scenes](#test-scenes)**

- [`scene`](#scene): Draw barcodes exactly as given, with the distortions of a photo.
- [`random_scene`](#random_scene): Choose places, distortions and effects of a scene at random from a seed.
- [`Code`](#code): One code placed exactly in a scene; unset distortions stay off.
- [`RandomCode`](#randomcode): A code whose open options `random_scene` draws from the seed.
- [`Scene`](#scene-1): A synthetic image and the codes in it.
- [`CodeTruth`](#codetruth): The ground truth of one code in a scene.
- [`RandomScene`](#randomscene): An exact scene with everything that `random_scene` drew.

**[Distortions](#distortions)**

- [`SceneEffects`](#sceneeffects): Whole-image camera and print effects; 0 or absent means off.
- [`Glare`](#glare): One bright spot; all fields are required.
- [`Specular`](#specular): A glossy stripe; all fields are required.
- [`RandomSpecular`](#randomspecular): A glossy stripe whose fields are `Draw` values (`"auto"` when omitted).
- [`Occluder`](#occluder): One thing in front of a code, placed exactly.
- [`OccluderKind`](#occluderkind): What covers a code.
- [`DamageKind`](#damagekind): What print damage looks like.
- [`Bottle`](#bottle): An opaque bottle around a curved label; only `color` is required.
- [`Draw`](#draw): An open option of a random scene

**[Backgrounds](#backgrounds)**

- [`SceneBackground`](#scenebackground): Scene background, as in JavaScript; colors are `RRGGBB` or `RRGGBBAA` (an alpha below `ff` needs `channels=4`).
- [`SolidBackground`](#solidbackground): One color, `RRGGBB` or `RRGGBBAA`.
- [`GradientBackground`](#gradientbackground): A linear blend.
- [`TextureBackground`](#texturebackground): A color modulated by smooth noise; `amount` 0-1 is the depth.
- [`ClutterBackground`](#clutterbackground): Random shapes and lines over a texture.
- [`ImageBackground`](#imagebackground): A caller-supplied image, scaled to cover the scene.
- [`TransparentBackground`](#transparentbackground): No background, only a real alpha channel; the scene needs `channels=4`.

**[Texts for QR codes](#texts-for-qr-codes)**

- [`url`](#url): Check a web address or other URI and return it.
- [`wifi`](#wifi): Build the login of a Wi-Fi network, which phones offer to join.
- [`vcard`](#vcard): Build a contact as a vCard 3.0, the format that most address books import.
- [`mecard`](#mecard): Build a contact as a MECARD, a Japanese format shorter than `vcard`.
- [`mailto`](#mailto): Build a `mailto:` link (RFC 6068), which opens a new email.
- [`matmsg`](#matmsg): Build an email in the Japanese `MATMSG:` format; `mailto` is more common.
- [`tel`](#tel): Build a `tel:` link from a number of digits and `-.()*#`, perhaps after a `+`.
- [`sms`](#sms): Build a text message as `SMSTO:`, or as an `sms:` link (RFC 5724).
- [`geo`](#geo): Build a place on the map as a `geo:` link (RFC 5870).
- [`event`](#event): Build a calendar entry (a `VEVENT` in a `VCALENDAR`, RFC 5545).
- [`epc`](#epc): Build a SEPA credit transfer (EPC069-12, Girocode), which banking apps fill in.
- [`swiss_qr`](#swiss_qr): Build a Swiss QR bill (SPC 0200).
- [`upn_qr`](#upn_qr): Build a UPN QR, the Slovenian payment order.

**[Parts of contacts and bills](#parts-of-contacts-and-bills)**

- [`Typed`](#typed): A phone number or email address of a `vcard` that says what it is for.
- [`PhoneType`](#phonetype): What a phone number of a `vcard` is for.
- [`EmailType`](#emailtype): What an email address of a `vcard` is for.
- [`AddressType`](#addresstype): What the postal address of a `vcard` is for.
- [`PostalAddress`](#postaladdress): The postal address of a contact; only a `vcard` takes `type`.
- [`SwissParty`](#swissparty): A party of a `swiss_qr` bill

## Barcodes

### image

```python
tapirscan.write.image(format, data, *, channels=None, **options) -> WrittenImage
```

Draw a barcode as an image.

`**options` are those of [`RenderOptions`](#renderoptions).

**Parameters**

- `format` ([`WriteFormat`](#writeformat) or [`BarcodeFormat`](API.md#barcodeformat)): A name in [`WRITE_FORMATS`](#write_formats), such as `"EAN13"`.
- `data` ([`Payload`](#payload)): What to encode; `payload` builds the texts of logins and contacts.
- `channels` (`Literal[1, 4]` or `None`): 1 for a gray image, which has the brightness of the colors, or 4 for
  RGBA. None takes RGBA if a color isn't gray or is transparent, or if there
  is a `logo`: give a number if the shape of the array must not change.
- `options` ([`Unpack[RenderOptions]`](#renderoptions)): The [`RenderOptions`](#renderoptions), such as `module_size=3` pixels per module.

**Returns** [`WrittenImage`](#writtenimage)

**Raises**

- [`WriteError`](#writeerror): The format can't encode the data, or an option is unknown, out of
  range or not one of the format. It is a `ValueError`.

```python
>>> image("EAN13", "400638133393", module_size=3).save("label.png")
```

### svg

```python
tapirscan.write.svg(format, data, **options) -> str
```

Draw a barcode as an SVG document.

`**options` are those of [`RenderOptions`](#renderoptions).

**Parameters**

- `format` ([`WriteFormat`](#writeformat) or [`BarcodeFormat`](API.md#barcodeformat)): A name in [`WRITE_FORMATS`](#write_formats), such as `"QRCode"`.
- `data` ([`Payload`](#payload)): What to encode; `payload` builds the texts of logins and contacts.
- `options` ([`Unpack[RenderOptions]`](#renderoptions)): The [`RenderOptions`](#renderoptions); pixels are the user units of the SVG.

**Raises**

- [`WriteError`](#writeerror): The format can't encode the data, or an option is unknown, out of
  range or not one of the format. It is a `ValueError`.

```python
>>> page = svg("QRCode", "https://example.com", module_shape="rounded")
>>> page.startswith("<svg")
True
```

### encode

```python
tapirscan.write.encode(format, data, **options) -> EncodedSymbol
```

Encode text or bytes into the grid of a symbol's modules.

[`image`](#image) and [`svg`](#svg) draw it.

`**options` are those of [`SymbolOptions`](#symboloptions).

**Parameters**

- `format` ([`WriteFormat`](#writeformat) or [`BarcodeFormat`](API.md#barcodeformat)): A name in [`WRITE_FORMATS`](#write_formats), such as `"QRCode"`.
- `data` ([`Payload`](#payload)): What to encode; `payload` builds the texts of logins and contacts.
- `options` ([`Unpack[SymbolOptions]`](#symboloptions)): The [`SymbolOptions`](#symboloptions), such as `ecc="Q"` for more error correction.

**Returns** [`EncodedSymbol`](#encodedsymbol)

**Raises**

- [`WriteError`](#writeerror): The format can't encode the data, or an option is unknown, out of
  range or not one of the format. It is a `ValueError`.

```python
>>> symbol = encode("QRCode", "https://example.com", ecc="Q")
>>> symbol.grid_width, symbol.quiet_zone
(25, (4, 4, 4, 4))
```

### verify

```python
tapirscan.write.verify(
    format, data, *, scanner_mode="medium", **options
) -> VerifyResult
```

Draw a barcode small, tilted and blurred, and check that Tapirscan reads it.

There are 12 tries: 2.5, 3 and 4 pixels per module, upright and turned by 15
degrees, sharp and blurred. This checks the artwork. It does not replace a test of
the printed or displayed code with the phones and scanners that it is meant for.

`**options` are those of [`RenderOptions`](#renderoptions).

**Parameters**

- `format` ([`WriteFormat`](#writeformat) or [`BarcodeFormat`](API.md#barcodeformat)): As in [`image`](#image).
- `data` ([`Payload`](#payload)): As in [`image`](#image). The scanner has to return the same text, or the same bytes
  if this is bytes.
- `scanner_mode` ([`Mode`](API.md#mode)): The effort of the scans.
- `options` ([`Unpack[RenderOptions]`](#renderoptions)): As in [`image`](#image), without those that set the scale: `module_size`,
  `module_mm`, `dpi`, `width`, `height`, `snap` and `rotate`.

**Returns** [`VerifyResult`](#verifyresult)

**Raises**

- [`WriteError`](#writeerror): As in [`image`](#image), for an option that sets the scale, and for
  `DXFilmEdge`, which Tapirscan doesn't read.

```python
>>> result = verify("QRCode", "https://example.com/menu", module_shape="dots")
>>> if not result:
...     print(result.failures)
```

### WrittenImage

`class tapirscan.write.WrittenImage`

A drawn image, gray or RGBA.

`img.save("code.png")` writes a PNG, `img.to_pil().save("code.webp")` other types,
and Jupyter shows the image inline. NumPy takes it as an array, and [`tapirscan.scan`](API.md#scan)
reads it with its transparent parts on white.

**Fields**

- `width` (`int`): Width in pixels.
- `height` (`int`): Height in pixels.
- `channels` (`Literal[1, 4]`): 1 (gray) or 4 (RGBA).
- `data` (`bytes`): Pixel bytes, row by row.
- `dpi` (`float` or `None`): The option `dpi`: pixels per inch, which the PNG file states for printing.

#### WrittenImage.png

```python
WrittenImage.png() -> bytes
```

Return the bytes of a PNG file.

#### WrittenImage.save

```python
WrittenImage.save(path: str | os.PathLike[str])
```

Write a PNG file.

Use [`svg`](#svg) for an SVG and `flatten().to_pil().convert("RGB").save` for JPEG.

**Raises**

- `ValueError`: The name doesn't end in `.png`.

#### WrittenImage.to_numpy

```python
WrittenImage.to_numpy() -> NDArray[np.uint8]
```

Return a `uint8` array of shape (height, width) or (height, width, 4).

**Returns** `NDArray[np.uint8]`

#### WrittenImage.to_pil

```python
WrittenImage.to_pil() -> PIL.Image.Image
```

Return a Pillow image in mode `L` or `RGBA`.

**Returns** `PIL.Image.Image`

#### WrittenImage.flatten

```python
WrittenImage.flatten(background: str = "ffffff") -> WrittenImage
```

Lay the image on an opaque `background` (`RRGGBB`).

Gray and fully opaque images are returned as they are.

**Returns** `WrittenImage`

#### WrittenImage.pixel_image

```python
WrittenImage.pixel_image() -> PixelImage
```

Return the pixels as [`tapirscan.scan`](API.md#scan) reads them, on white.

Use [`flatten`](#writtenimageflatten) first for another color.

**Returns** [`PixelImage`](API.md#pixelimage)

### EncodedSymbol

`class tapirscan.write.EncodedSymbol`

The grid of a symbol's modules, without the quiet zone.

**Fields**

- `format` ([`WriteFormat`](#writeformat)): Format of the symbol.
- `text` (`str`): Text a reader returns.
- `printed` (`str`): Human-readable text drawn with `human_readable`; empty for symbols without a
  printed line. It can differ from `text`, with GS1 application identifiers in
  parentheses and groups separated by spaces.
- `kind` (`Literal["matrix", "linear", "four_state", "hexagonal", "dots"]`): Symbol family.
- `grid_width` (`int`): Width of the module grid in modules.
- `grid_height` (`int`): Height of the module grid in modules.
- `modules_wide` (`float`): Symbol width in modules; fractional for MaxiCode hexagons.
- `modules_high` (`float`): Symbol height in modules; fractional for MaxiCode hexagons.
- `quiet_zone` (`tuple[int, int, int, int]`): Quiet zone the format needs, in modules: left, right, top, bottom. Printed text
  is not included.
- `modules` (`bytes`): One byte per module, row by row; 1 is dark.
- `variant` ([`Variant`](#variant) or `None`): Application variant that was set, or None.

#### EncodedSymbol.grid

```python
EncodedSymbol.grid() -> list[bytes]
```

Split the grid into rows of `grid_width` bytes; 1 is dark.

## Options

### RenderOptions

`class tapirscan.write.RenderOptions(SymbolOptions)`

Encoder and drawing options.

Colors are hex, `RRGGBB` or `RRGGBBAA`.

**Fields**

- `module_size` (`float`): Pixels per module, above 0 (default 4); fractional sizes are anti-aliased.
- `module_mm` (`float`): Physical size of a module in millimetres; needs `dpi` and gives a module
  of `module_mm / 25.4 * dpi` pixels. An error together with `module_size`,
  `width` or `height`. The SVG then also gets its physical width and height
  in millimetres (the `viewBox` stays in pixels).
- `dpi` (`float`): Pixels per inch for `module_mm`; an error without it.
- `width` (`int`): Exact width in pixels of the final image, after `rotate`. With only one
  of `width` and `height` the other follows the symbol's aspect ratio. With
  both, a linear code at a quarter-turn rotation gets the module size from
  `width` and bars that fill the remaining height (less text and guard bar
  extension); any other symbol or angle is drawn as large as fits with square
  modules and centred, and the rest of the image is `background`. `padding`
  counts towards it. An error together with `module_size`, `module_mm` or
  `bar_height`, and when the module size would be under 1 pixel (turn a
  tall, narrow request with `rotate`).
- `height` (`int`): Exact height in pixels of the final image; see `width`.
- `snap` (`bool`): With `width` or `height`: use a whole number of pixels per module
  (rounded down, from 1).
- `padding` ([`Padding`](#padding)): Pixels of background colour around the finished image, one whole number or
  `(left, right, top, bottom)`: outside the quiet zone, which is in modules,
  and after `rotate`, so left is the left of the image. `width` and
  `height` include it.
- `quiet_zone` ([`QuietZone`](#quietzone)): Quiet zone in modules, one whole number or `(left, right, top, bottom)`.
- `bar_height` (`float`): Bar height in modules for linear codes.
- `human_readable` (`bool`): Draw [`EncodedSymbol.printed`](#encodedsymbol): the retail layout for EAN, UPC and their
  add-ons, one line below the bars for other linear codes. Other symbols have
  none. The quiet zone grows to hold the text.
- `guard_bars` (`bool` or `None`): Longer guard bars on EAN and UPC codes; unset means on.
- `asterisks` (`bool`): Print Code 39 (and Code 32) text between its start and stop asterisks.
- `rotate` (`float`): Clockwise degrees; the canvas grows to fit, corners use `background`.
- `foreground` (`str`): Color of the dark modules, `RRGGBB` or `RRGGBBAA` (default `000000`).
- `background` (`str`): Color of the light areas, `RRGGBB` or `RRGGBBAA` (default `ffffff`).
- `module_shape` ([`ModuleShape`](#moduleshape)): QR Code only: shape of the data modules (default `"square"`). A style
  other than the default needs a foreground/background contrast of at least
  3:1.
- `eye_shape` ([`EyeShape`](#eyeshape)): QR Code only: shape of the finder patterns (default `"square"`).
  `"square"` is the only shape every reader handles. `"rounded"` and
  `"circle"` are read by Tapirscan, zxing-cpp and zbar but not by OpenCV's
  detectors: use them only when you know the readers.
- `swiss_cross` (`bool`): Variant `"SwissQR"` only: draw the Swiss cross (7/46 of the code's side) in
  the middle; not with a `logo`.
- `eye_color` (`str`): QR Code only: hex color of the finder patterns (default `foreground`);
  at least 3:1 against `background`.
- `logo` ([`Logo`](#logo) or [`ImageInput`](API.md#imageinput)): QR Code only: a picture in the middle, such as `"logo.png"`, or a [`Logo`](#logo) with
  its size. The code then has error correction level H unless `ecc` is given, and
  the smallest version that the logo fits in unless `version` is given.

### SymbolOptions

`class tapirscan.write.SymbolOptions(TypedDict)`

Encoder options.

Their ranges depend on the format. An option that the format or variant does not use
raises [`WriteError`](#writeerror) instead of being ignored.

**Fields**

- `ecc` (`int` or `Literal["L", "M", "Q", "H"]`): Error correction: QR `"L"`, `"M"`, `"Q"` or `"H"` (also 0-3), Micro QR L to Q,
  rMQR M or H, PDF417 0-8, Aztec minimum check-word percentage, Han Xin 1-4.
- `version` (`int`): QR 1-40, Micro QR 1-4, Han Xin 1-84.
- `layers` (`int`): Aztec: 1-4 layers compact, 1-32 full.
- `rows` (`int`): PDF417 3-90 and MicroPDF417 4-44 codewords; Data Matrix and rMQR in modules.
- `columns` (`int`): PDF417 1-30 and MicroPDF417 1-4 codewords; Data Matrix and rMQR in modules;
  DotCode width in dots; DataBar Expanded segments per row.
- `mask` (`int`): QR 0-7, Micro QR 0-3, Han Xin 0-3, DotCode 0-7.
- `eci` (`int`): ECI value; QR, rMQR, Data Matrix, PDF417, MicroPDF417, Aztec, MaxiCode,
  Han Xin and DotCode.
- `gs1` (`bool`): Encode as GS1: Code 128, QR, rMQR, Data Matrix, Aztec, DotCode. The data has its
  application identifiers in brackets, as in `"(01)09501101530003(10)AB12"`. Without
  this option, brackets are plain text.
- `gs1_strict` (`bool`): With `gs1`: also check application identifier lengths, dates and check digits.
- `shape` (`Literal["auto", "square", "rectangular"]`): Data Matrix: `"auto"`, `"square"` or `"rectangular"`.
- `dmre` (`bool`): Data Matrix: allow the rectangular DMRE sizes.
- `compact` (`bool`): Aztec: compact form (1-4 layers) instead of full range.
- `mode` (`int`): MaxiCode mode, 2-6.
- `check_digits` (`int`): Check digits: 0 or 1 for Code 39, ITF, Codabar and the 2 of 5 formats;
  0-2 for Code 11 (default 2).
- `add_on` (`str`): EAN/UPC supplement; EAN-13, UPC-A, EAN-8, UPC-E.
- `reader_init` (`bool`): Reader-initialization flag; Code 128, Data Matrix, PDF417, Aztec, MaxiCode,
  DotCode.
- `structured_append` (`tuple[int, int, int]`): Multipart position `(index from 1, count, file id)`; the id is the QR parity
  0-255 or the Data Matrix/PDF417/Aztec file id, 0 for MaxiCode and DotCode.
- `primary` (`str`): MaxiCode primary message.
- `multibyte` (`bool`): Read the payload as Shift JIS (QR, Micro QR, rMQR) or GB 18030 (Han Xin).
- `composite` (`str`): GS1 Composite 2D component; EAN/UPC, every DataBar and GS1-128.
- `composite_type` (`int`): GS1-128 Composite type: 1 = CC-A, 2 = CC-B, 3 = CC-C.
- `variant` ([`Variant`](#variant)): Application variant of the base format.
- `bearer` (`int`): ITF bearer box width in modules (ITF-14: 5).

### Padding

The space around the finished image in pixels.

It is one whole number, or `(left, right, top, bottom)`.

Type: `int` or `tuple[int, int, int, int]`.

### QuietZone

The free space around a code in modules.

It is one whole number, or `(left, right, top, bottom)`.

Type: `int` or `tuple[int, int, int, int]`.

### Logo

`class tapirscan.write.Logo`

A picture for the middle of a QR Code, and its size.

A logo that would hide function patterns or too much of the error correction raises
[`WriteError`](#writeerror) when the code is drawn.

```python
>>> logo = Logo("logo.png", size=0.25, round=True)
>>> image("QRCode", "https://example.com", logo=logo).save("code.png")
```

**Fields**

- `image` ([`ImageInput`](API.md#imageinput)): A path, a file, a Pillow image or an array, as for [`tapirscan.scan`](API.md#scan); its
  transparent parts show the code.
- `size` (`float`, default `0.2`): Its longer side as a share of the symbol's side. A square logo fits up to about
  0.3, or 0.2 with `ecc="M"` and 0.15 with `ecc="L"`.
- `margin` (`float`, default `1`): Clear space around the logo in modules.
- `round` (`bool`, default `False`): Cut the logo to a circle.

### Variant

An application of a format, with its own rules for the data.

The symbol keeps its format: ITF for ITF14, Leitcode and Identcode; Code39 for LOGMARS
and VIN; Code128 for UPUS10, DPD, SSCC18 and EAN14; QRCode for UPNQR, SwissQR and EPCQR;
DataMatrix for Mailmark2D; DataBar for Truncated, Stacked and StackedOmni; Aztec for
Rune. HIBC works with Code39, Code128, DataMatrix, QRCode, PDF417, MicroPDF417 and
Aztec.

One of `"ITF14"`, `"Leitcode"`, `"Identcode"`, `"LOGMARS"`, `"VIN"`, `"UPUS10"`,
`"HIBC"`, `"DPD"`, `"SSCC18"`, `"EAN14"`, `"UPNQR"`, `"SwissQR"`, `"EPCQR"`,
`"Mailmark2D"`, `"Truncated"`, `"Stacked"`, `"StackedOmni"`, `"Rune"`.

### ModuleShape

The shape of the data modules of a QR Code; `"square"` is the plain code.

One of `"square"`, `"rounded"`, `"dots"`.

### EyeShape

The shape of the finder patterns (eyes) of a QR Code.

One of `"square"`, `"rounded"`, `"circle"`.

## Formats

### WRITE_FORMATS

`WRITE_FORMATS: tuple[WriteFormat, ...]`

Every [`WriteFormat`](#writeformat).

### WriteFormat

A format the writer encodes, named as in the reader.

One of `"EAN13"`, `"UPCA"`, `"EAN8"`, `"UPCE"`, `"Code128"`, `"Code39"`, `"ITF"`,
`"Codabar"`, `"Code93"`, `"QRCode"`, `"DataMatrix"`, `"PDF417"`, `"Aztec"`, `"DataBar"`,
`"DataBarExpanded"`, `"MaxiCode"`, `"Code32"`, `"PZN"`, `"MSIPlessey"`,
`"Industrial25"`, `"Pharmacode"`, `"DataBarLimited"`, `"MicroQRCode"`,
`"Code39Extended"`, `"IATA25"`, `"Matrix25"`, `"Datalogic25"`, `"Telepen"`,
`"TelepenNumeric"`, `"MicroPDF417"`, `"RMQRCode"`, `"RM4SCC"`, `"KIX"`,
`"AustraliaPost"`, `"JapanPost"`, `"IntelligentMail"`, `"HanXin"`, `"DotCode"`,
`"Mailmark"`, `"Code11"`, `"DXFilmEdge"`, `"KoreaPost"`, `"POSTNET"`, `"PLANET"`.

### Payload

The data of a barcode, as text or as bytes.

Type: `str`, `bytes`, `bytearray` or `memoryview`.

## Checks and errors

### VerifyResult

`class tapirscan.write.VerifyResult`

What [`verify`](#verify) found. It is true if every try was read.

**Fields**

- `ok` (`bool`): True when every try decoded to the encoded text.
- `passed` (`int`): Number of renders that decoded to the encoded text.
- `tried` (`int`): Number of renders tried.
- `failures` ([`list[VerifyFailure]`](#verifyfailure)): The renders that did not decode to the encoded text.
- `contrast` ([`VerifyContrast`](#verifycontrast)): Contrast ratios of the foreground and the finder patterns.
- `warnings` (`list[str]`): Things a pass does not prove, e.g. rounded or circle eyes that OpenCV-based
  readers do not read ([`verify`](#verify) only tries the Tapirscan scanner).

### VerifyContrast

`class tapirscan.write.VerifyContrast`

WCAG contrast ratios (1 to 21), transparent colors taken over white.

**Fields**

- `foreground` (`float`): Contrast ratio of the foreground against the background.
- `eye` (`float`): Contrast ratio of the finder-pattern color against the background.

### VerifyFailure

`class tapirscan.write.VerifyFailure(TypedDict)`

One render the scanner did not read back as the encoded text.

**Fields**

- `module_size` (`float`): Module size in pixels of the failed render.
- `rotate` (`float`): Rotation in degrees of the failed render.
- `blur` (`bool`): Whether the failed render was blurred.
- `reason` (`str`): `"not decoded"`, or `read '<text>'` when it read something else.

### WriteError

`class tapirscan.write.WriteError(ValueError)`

The writer rejects a payload or an option.

**Fields**

- `code` ([`WriteErrorCode`](#writeerrorcode)): The cause, which is the same in every language.
- `message`: What was rejected.

### WriteErrorCode

The cause of a [`WriteError`](#writeerror).

One of `"invalid_data"`, `"data_too_long"`, `"invalid_option"`, `"unsupported"`,
`"internal"`.

## Test scenes

### scene

```python
tapirscan.write.scenes.scene(
    width, height, codes, *, seed=0, channels=1, background=None, effects=None, decoys=0
) -> Scene
```

Draw barcodes exactly as given, with the distortions of a photo.

Nothing is drawn at random: the same arguments give the same image with the same
writer library. [`random_scene`](#random_scene) draws the open options from a seed instead.

**Parameters**

- `width` (`int`): Width of the image in pixels.
- `height` (`int`): Height of the image in pixels.
- `codes` ([`Sequence[Code]`](#code)): The barcodes, each with its place `at`.
- `seed` (`int`): Seed of the textures (noise, grain, warp waves, creases), up to 2**64 - 1.
- `channels` (`Literal[1, 4]`): 1 for a gray image, also if there are colors, or 4 for RGBA, which a
  transparent background or color needs.
- `background` ([`SceneBackground`](#scenebackground) or `None`): Such as `{"type": "solid", "color": "f4f1ea"}` or, to draw on a
  photo, `{"type": "image", "image": photo}`. None means white.
- `effects` ([`SceneEffects`](#sceneeffects) or `None`): Effects on the whole image, such as `{"blur": 1.2, "noise": 6}`.
- `decoys` (`int`): Up to this many patches (0-255) that look like barcodes but are none, as
  many as find room away from the codes.

**Returns** [`Scene`](#scene-1)

**Raises**

- [`WriteError`](#writeerror): A code can't be encoded, or a value is unknown or out of range.

```python
>>> code = Code("QRCode", "hello", at=(320, 240), module_size=5, tilt=(20, 0))
>>> photo = scene(640, 480, [code], effects={"blur": 1.2, "noise": 6})
>>> photo.image.save("scene.png")
>>> photo.codes[0].text
'hello'
```

### random_scene

```python
tapirscan.write.scenes.random_scene(
    width, height, codes, *, seed=0, channels=1, background=None, effects=None,
    random=0.5, random_effects=None, decoys=0
) -> RandomScene
```

Choose places, distortions and effects of a scene at random from a seed.

The same arguments and writer library give the same scene in every language.
[`RandomScene.render`](#randomscenerender) draws it.

**Parameters**

- `width` (`int`): As in [`scene`](#scene).
- `height` (`int`): As in [`scene`](#scene).
- `codes` ([`Sequence[RandomCode | Code]`](#randomcode)): The barcodes. One without `at` is placed where it overlaps no other, and
  the open options of a [`RandomCode`](#randomcode) are drawn.
- `seed` (`int`): The seed, up to 2**64 - 1.
- `channels` (`Literal[1, 4]`): As in [`scene`](#scene).
- `background` ([`SceneBackground`](#scenebackground) or `None`): As in [`scene`](#scene).
- `effects` ([`Mapping[str, Draw | Glare]`](#draw) or `None`): Effects to use as given, or to draw from a range such as
  `{"blur": (0.5, 2)}`.
- `random` (`float`): How strong the drawn distortions of the codes are, 0 (none) to 1.
- `random_effects` (`float` or `None`): How strong the drawn effects are, 0 (none) to 1. None means as
  `random`.
- `decoys` (`int`): As in [`scene`](#scene).

**Returns** [`RandomScene`](#randomscene)

**Raises**

- [`WriteError`](#writeerror): As in [`scene`](#scene), or a code finds no place.

```python
>>> codes = [RandomCode("EAN13", "400638133393"), RandomCode("QRCode", "hello")]
>>> for seed in range(3):
...     drawn = random_scene(640, 480, codes, seed=seed)
...     drawn.render().image.save(f"scene-{seed}.png")
```

### Code

`class tapirscan.write.scenes.Code`

One code placed exactly in a scene; unset distortions stay off.

Nothing is drawn at random: [`scene`](#scene) renders what is given. Ranges are
inclusive; [`scene`](#scene) raises [`WriteError`](#writeerror) for values outside them. For codes
whose open options are drawn from a seed, see [`RandomCode`](#randomcode) and [`random_scene`](#random_scene).

**Fields**

- `format` ([`WriteFormat`](#writeformat) or [`BarcodeFormat`](API.md#barcodeformat)): Format to write.
- `data` ([`Payload`](#payload)): Text (encoded as UTF-8) or bytes to encode.
- `at` (`tuple[float, float]` or `None`): Centre of the label in pixels; [`scene`](#scene) needs it, [`random_scene`](#random_scene) places a
  code without.
- `seed` (`int` or `None`): Seed of this code's texture realisations (noise, grain, warp waves,
  creases, damage marks, occluder shapes), 0 to 2**64 - 1. Unset: the scene seed
  mixed with a key of the code's format and text (identical codes are numbered),
  so adding or reordering codes never changes the others.
- `module_size` (`float` or `None`): Smallest module size in pixels after distortion, above 0 to 1000 (default 3).
- `rotate` (`float` or `None`): Clockwise rotation in degrees.
- `tilt` (`tuple[float, float]` or `None`): Perspective yaw and pitch in degrees, each -85 to 85.
- `distance` (`float` or `None`): Camera distance in label diagonals, 0.5-100 (default 2.5); less is stronger.
- `curve` (`float` or `None`): 0-80: wrap around a bottle, in degrees the label's half width covers.
- `warp` (`float` or `None`): 0-10: smooth paper warp amplitude in modules.
- `crumple` (`float` or `None`): 0-5: crumpled paper, height scale of sharp folds in modules (typically 0.5-3).
- `mirror` (`bool`, default `False`): Draw the code mirrored.
- `invert` (`bool`, default `False`): Draw the code light on dark.
- `foreground` (`str` or `None`): Ink color, `RRGGBB` or `RRGGBBAA` (alpha makes the ink translucent).
- `background` (`str` or `None`): Label color (`RRGGBB` or `RRGGBBAA`), or `"transparent"` for bare ink.
- `contrast` (`float` or `None`): 0-1: contrast between ink and label (default 1, the colors as given).
- `print_growth` (`float` or `None`): -1 to 1: print gain (positive) or loss in modules.
- `quiet_zone` ([`QuietZone`](#quietzone) or `None`): Quiet zone in modules, one whole number or `(left, right, top, bottom)`.
- `bar_height` (`int` or `None`): Bar height in modules for linear codes, 1-65535.
- `human_readable` (`bool`, default `False`): Print the human-readable text; distortions apply to it too.
- `guard_bars` (`bool` or `None`): Longer guard bars on EAN and UPC codes; unset means on.
- `asterisks` (`bool`, default `False`): Print Code 39 (and Code 32) text between its start and stop asterisks.
- `damage` (`float` or `None`): Share (0-1) of the symbol area damaged; for `"cells"`, of cells flipped.
- `damage_kind` ([`DamageKind`](#damagekind) or `None`): What the damage looks like; `"dropout"` gives thermal printhead streaks.
- `damage_mix` (`tuple[float, float, float, float, float, float]` or `None`): Weights of the kinds of `"mixed"` damage, six numbers >= 0, not all zero:
  scratches, scuffs, voids, blots, dropout, tears (default 3, 2, 2.6, 1.4, 0.7,
  0.3; tears only appear with `damage` of 0.08 and more).
- `occluders` ([`Sequence[Occluder]`](#occluder) or `None`): Exactly these occluders.
- `halftone` (`float` or `None`): 0-10: halftone screen period in modules (0 = solid ink).
- `halftone_angles` (`tuple[float, float, float, float]` or `None`): Screen angles in degrees of the black, cyan, magenta and yellow screens
  (default 15, 75, 0, 45).
- `screen` (`float` or `None`): 0-10: shown on a display, pixel pitch in modules (0 = printed).
- `specular` ([`Specular`](#specular) or `None`): Glossy stripe; see [`Specular`](#specular).
- `side_shade` (`float` or `None`): 0-1: how much the dark sides of a curved label are shaded (default 0.3).
- `samples` (`int` or `None`): 1-8: samples per pixel and side for anti-aliasing (default 3).
- `grain` (`float` or `None`): 0-1: paper grain, mottling and fibres of the label (needs a label).
- `rough_edges` (`float` or `None`): 0-1: ragged ink edges, ink bleeding and breaking along the paper's fibres.
- `fade` (`float` or `None`): 0-1: faded, uneven ink in soft patches and mottles.
- `bottle` (`str`, [`Bottle`](#bottle) or `None`): Opaque bottle color `RRGGBB`, or a [`Bottle`](#bottle) with its proportions, drawn
  around the label; needs a `curve` of at least 1.
- `options` ([`SymbolOptions`](#symboloptions)): Encoder options ([`SymbolOptions`](#symboloptions)).

### RandomCode

`class tapirscan.write.scenes.RandomCode(Code)`

A code whose open options [`random_scene`](#random_scene) draws from the seed.

Fields left unset are drawn as `"auto"` at `random` strength (each is
only used some of the time, see `docs/GENERATING_BARCODES.md`); a number
pins an option and a `(lo, hi)` range draws from it. The drawn values come
back as an exact [`Code`](#code) in [`RandomScene`](#randomscene); `rotate` is never drawn.

**Fields**

- `tilt` ([`tuple[Draw, Draw]`](#draw) or `None`): Yaw and pitch in degrees; auto: 70 % of the codes get -40 to 40 each.
- `curve` ([`Draw`](#draw) or `None`): Auto: 30 % of the codes get 0 to 60.
- `warp` ([`Draw`](#draw) or `None`): Auto: 30 %: 0 to 1.5.
- `crumple` ([`Draw`](#draw) or `None`): Auto: 15 %: 0.3 to 2.
- `contrast` ([`Draw`](#draw) or `None`): Auto: 50 %: 1 minus 0 to 0.6.
- `print_growth` ([`Draw`](#draw) or `None`): Auto: 50 %: -0.25 to 0.25.
- `damage` ([`Draw`](#draw) or `None`): Auto: 20 %: 0 to 0.06.
- `specular` ([`RandomSpecular`](#randomspecular) or `None`): Auto: 30 % get a stripe of strength 0.3 to 0.9, position -0.6 to 0.6,
  width 0.16 to 0.4; each field can be pinned or ranged.
- `occluders` ([`Draw`](#draw), [`Sequence[Occluder]`](#occluder) or `None`): A list places exactly those occluders (nothing more is drawn); a number or
  range of 0-20 draws that many (kind `occluder_kind`); auto draws one with 15 %.
- `occluder_kind` ([`OccluderKind`](#occluderkind) or `None`): Kind of the drawn occluders; mixed when unset.
- `occluder_size` (`float` or `None`): 0.1-5: size factor of the drawn occluders (default 1).
- `off_canvas` (`float` or `None`): Share (0-1) of a randomly placed code's width and height allowed off canvas.
- `random` (`float` or `None`): 0-1: strength of this code's auto draws (default: the scene's); 0 draws
  nothing.

### Scene

`class tapirscan.write.scenes.Scene`

A synthetic image and the codes in it.

**Fields**

- `image` ([`WrittenImage`](#writtenimage)): The picture, gray or RGBA; its alpha is real on a transparent background.
- `codes` ([`tuple[CodeTruth, ...]`](#codetruth)): Ground truth of each code in the scene.
- `decoys` (`tuple[tuple[tuple[float, float], ...], ...]`): Corners of each decoy patch: places where a reader should find nothing.

### CodeTruth

`class tapirscan.write.scenes.CodeTruth`

The ground truth of one code in a scene.

`corners` and `outline` bound the bars or modules at their nominal size; printed
text and longer guard bars lie outside them. `margin`, `margin_p5`, `errors`,
`contrast` and `visible` are measured on the finished image at the centre of every
module.

**Fields**

- `format` ([`WriteFormat`](#writeformat)): Format of the code.
- `text` (`str`): Text a scanner should return.
- `printed` (`str`): Printed line, empty without `human_readable`.
- `corners` (`tuple[tuple[float, float], ...]`): Symbol corners in output pixels: top-left, top-right, bottom-right,
  bottom-left.
- `outline` (`tuple[tuple[float, float], ...]`): 64 points in pixels, clockwise from the top-left corner and 16 per edge; they
  follow curve, warp and crumple.
- `covered` (`float`): Share (0-1) of the symbol under occluders that are at least half opaque. A linear
  code can still have a clean scan line, and `errors` 0.
- `module_size` (`float`): Smallest module size in pixels after distortion.
- `element_px` (`float`): Smallest bar or cell in pixels after print growth and downsampling.
- `mirrored` (`bool`): Whether the code was drawn mirrored.
- `inverted` (`bool`): Whether the code was drawn light on dark.
- `margin` (`float`): Readability margin of the weakest intact module: 1 clean, 0 on the threshold,
  negative wrong, -1 when nothing is visible. Of a linear code, the best of five scan
  lines.
- `margin_p5` (`float`): 5th percentile of the readability margin.
- `errors` (`float`): Share of module centres on the wrong side, damage and occlusion included.
- `contrast` (`float`): Mean light minus mean dark level, in 8-bit levels.
- `visible` (`float`): Share (0-1) of module centres on the canvas and facing the camera.

### RandomScene

`class tapirscan.write.scenes.RandomScene`

An exact scene with everything that [`random_scene`](#random_scene) drew.

[`render`](#randomscenerender), or [`scene`](#scene) with the same fields, gives the same image every time and in
every language.

**Fields**

- `width` (`int`): Canvas width in pixels.
- `height` (`int`): Canvas height in pixels.
- `seed` (`int`): Seed the scene was drawn from.
- `channels` (`Literal[1, 4]`): 1 (gray) or 4 (RGBA).
- `codes` ([`tuple[Code, ...]`](#code)): Every code with all its drawn options as exact values.
- `effects` ([`SceneEffects`](#sceneeffects)): The whole-image effects, the ones you gave and the drawn ones.
- `background` ([`SceneBackground`](#scenebackground) or `None`): Scene background; None draws a plain white canvas.
- `decoys` (`int`): Number of decoy patches, places where a reader should find nothing.

#### RandomScene.render

```python
RandomScene.render() -> Scene
```

Draw the scene exactly as stored.

**Returns** [`Scene`](#scene-1)

## Distortions

### SceneEffects

`class tapirscan.write.scenes.SceneEffects(TypedDict)`

Whole-image camera and print effects; 0 or absent means off.

Ranges are inclusive; [`scene`](#scene) raises [`WriteError`](#writeerror) for values outside them.

**Fields**

- `gradient` (`float`): 0-1: uneven illumination, a linear brightness ramp that keeps the mean.
- `gradient_angle` (`float`): Direction in degrees in which the gradient gets brighter: 0 towards the
  right, 90 towards the bottom (default 0).
- `vignette` (`float`): 0-1: darkening towards the corners.
- `shadow` (`float`): 0-1: a soft-edged shadow across part of the image.
- `shadow_angle` (`float`): Direction in degrees in which the shadow lies: 0 the right side is dark,
  90 the bottom (default 0).
- `shadow_offset` (`float`): -0.5 to 0.5: the shadow's edge from the canvas centre along
  `shadow_angle`, as a share of the shorter side (default 0).
- `shadow_softness` (`float`): 0.001-1: width of the shadow's edge as a share of the shorter side
  (default 0.08).
- `glare` ([`Glare`](#glare)): One bright spot; see [`Glare`](#glare).
- `defocus` (`float`): 0-50: defocus blur radius in pixels.
- `blur` (`float`): 0-50: Gaussian blur sigma in pixels.
- `motion_blur` (`float`): 0-200: linear motion blur length in pixels.
- `motion_angle` (`float`): Direction of the motion blur in degrees (any finite angle).
- `downsample` (`float`): 0, or 1-16: resolution is divided by this factor and scaled back up.
- `noise` (`float`): 0-255: Gaussian sensor noise sigma in 8-bit levels.
- `shot_noise` (`float`): 0-100: signal-dependent noise sigma at full white in 8-bit levels.
- `salt_pepper` (`float`): 0-1: share of pixels hit by impulse noise, one channel with a little spread.
- `gamma` (`float`): 0 (off), or 0.1-10: gamma applied to the final tones (above 1 darkens).
- `jpeg_quality` (`int`): 1-100, or 0 for none: JPEG-like block quantisation, 4:2:0 chroma on color.
- `chromatic` (`float`): 0-50: red/blue shift in pixels at the corners (color scenes only).
- `warmth` (`float`): -1 to 1: white balance warmth, red gains and blue loses 0.3 x warmth of its
  level (negative: cool; color scenes only).
- `tint` (`float`): -1 to 1: white balance tint, green gains 0.1 x tint of its level (negative:
  magenta; color scenes only).

### Glare

`class tapirscan.write.scenes.Glare(TypedDict)`

One bright spot; all fields are required.

**Fields**

- `strength` (`float`): 0-1: share of the way each pixel at the spot's centre goes to white.
- `x` (`float`): 0-1: centre across the canvas width (0 left edge, 1 right edge).
- `y` (`float`): 0-1: centre down the canvas height (0 top edge, 1 bottom edge).
- `radius` (`float`): 0.01-1: radius where the spot has fallen to 1/e of its strength, as a
  share of the canvas's shorter side.

### Specular

`class tapirscan.write.scenes.Specular(TypedDict)`

A glossy stripe; all fields are required.

**Fields**

- `strength` (`float`): 0-1: how far the stripe washes ink out towards white.
- `position` (`float`): -1 to 1: where it sits across the label, as a share of the half label
  width from the middle (-1 left edge, 1 right edge). On a flat label it is a
  straight band; on a curved label (`curve`) the same share of the surface
  angle `curve`, so the stripe runs along the bottle that far round.
- `width` (`float`): 0.01-2: half width where the stripe has fallen to 1/e, in the units of
  `position`.

### RandomSpecular

`class tapirscan.write.scenes.RandomSpecular(TypedDict)`

A glossy stripe whose fields are [`Draw`](#draw) values (`"auto"` when omitted).

**Fields**

- `strength` ([`Draw`](#draw)): Strength of the stripe; see [`Specular.strength`](#specular).
- `position` ([`Draw`](#draw)): Position of the stripe; see [`Specular.position`](#specular).
- `width` ([`Draw`](#draw)): Width of the stripe; see [`Specular.width`](#specular).

### Occluder

`class tapirscan.write.scenes.Occluder(TypedDict)`

One thing in front of a code, placed exactly.

**Fields**

- `kind` ([`OccluderKind`](#occluderkind)): What covers the code.
- `at` (`tuple[float, float]`): In shares of the symbol ((0, 0) its top left, (1, 1) its bottom right),
  each -5 to 5: sticker, tape and dirt are centred there, a finger reaches in
  from the nearest label edge with its tip there.
- `size` (`float`, optional): 0.1-5: size factor on its usual size (default 1).

### OccluderKind

What covers a code.

One of `"sticker"`, `"tape"`, `"finger"`, `"dirt"`.

### DamageKind

What print damage looks like.

`"mixed"`, the default, is a worn label with rare tears, and `"cells"` flips single
modules.

One of `"mixed"`, `"scratches"`, `"scuffs"`, `"voids"`, `"blots"`, `"dropout"`,
`"tears"`, `"cells"`.

### Bottle

`class tapirscan.write.scenes.Bottle(TypedDict)`

An opaque bottle around a curved label; only `color` is required.

**Fields**

- `color` (`str`): Opaque body color `RRGGBB`.
- `cap` (`str`, optional): Cap color (default `ebebe6`).
- `top` (`float`, optional): 0-3: body above the label's top edge, in label heights (default 0.4).
- `bottom` (`float`, optional): 0-5: body below the label's bottom edge, in label heights (default 1.05).
- `shoulder` (`float`, optional): 0.05-3: length of the shoulder to the neck (default 0.7).
- `neck` (`float`, optional): 0.1-0.95: neck radius as a share of the body's (default 0.375).
- `neck_length` (`float`, optional): 0-3: length of the neck (default 0.6).
- `cap_length` (`float`, optional): 0.05-2: length of the cap (default 0.35).

### Draw

An open option of a random scene: a number is used as it is; `"auto"` (the
default) draws it at the code's strength from the option's usual range; a
`(lo, hi)` pair draws uniformly from that range at any strength.

Type: `float`, `Literal["auto"]` or `tuple[float, float]`.

## Backgrounds

### SceneBackground

Scene background, as in JavaScript; colors are `RRGGBB` or `RRGGBBAA`
(an alpha below `ff` needs `channels=4`).

Type: [`SolidBackground`](#solidbackground), [`GradientBackground`](#gradientbackground), [`TextureBackground`](#texturebackground), [`ClutterBackground`](#clutterbackground), [`TransparentBackground`](#transparentbackground) or [`ImageBackground`](#imagebackground).

### SolidBackground

`class tapirscan.write.scenes.SolidBackground(TypedDict)`

One color, `RRGGBB` or `RRGGBBAA`.

**Fields**

- `type` (`Literal["solid"]`): Discriminator; always "solid".
- `color` (`str`): Color, `RRGGBB` or `RRGGBBAA`.

### GradientBackground

`class tapirscan.write.scenes.GradientBackground(_Gradient)`

A linear blend. It needs the colors `from` and `to`, `RRGGBB` or `RRGGBBAA`.

**Fields**

- `type` (`Literal["gradient"]`): Discriminator; always "gradient".
- `angle` (`float`, optional): Direction in degrees, 0 (default) towards the right and 90 to the bottom.

### TextureBackground

`class tapirscan.write.scenes.TextureBackground(TypedDict)`

A color modulated by smooth noise; `amount` 0-1 is the depth.

**Fields**

- `type` (`Literal["texture"]`): Discriminator; always "texture".
- `color` (`str`): Base color, `RRGGBB` or `RRGGBBAA`.
- `amount` (`float`, optional): 0-1: depth of the noise modulation.

### ClutterBackground

`class tapirscan.write.scenes.ClutterBackground(TypedDict)`

Random shapes and lines over a texture.

**Fields**

- `type` (`Literal["clutter"]`): Discriminator; always "clutter".

### ImageBackground

`class tapirscan.write.scenes.ImageBackground(TypedDict)`

A caller-supplied image, scaled to cover the scene.

**Fields**

- `type` (`Literal["image"]`): Discriminator; always "image".
- `image` ([`ImageInput`](API.md#imageinput)): A path, a file, a Pillow image or an array, as for [`tapirscan.scan`](API.md#scan).

### TransparentBackground

`class tapirscan.write.scenes.TransparentBackground(TypedDict)`

No background, only a real alpha channel; the scene needs `channels=4`.

**Fields**

- `type` (`Literal["transparent"]`): Discriminator; always "transparent".

## Texts for QR codes

### url

```python
tapirscan.write.payload.url(url: str) -> str
```

Check a web address or other URI and return it.

### wifi

```python
tapirscan.write.payload.wifi(*, ssid, password=None, security=None, hidden=None) -> str
```

Build the login of a Wi-Fi network, which phones offer to join.

A name or password made only of hex digits is put in quotes, so that readers take it
as text. ZXing does the same; it is untested on Android and iOS devices.

**Parameters**

- `ssid` (`str`): The name of the network.
- `password` (`str` or `None`): For WPA 8 to 63 bytes of UTF-8 or 64 hex digits, for SAE 1 to 128
  bytes, for WEP 5 or 13 ASCII characters or 10 or 26 hex digits.
- `security` (`Literal["WPA", "WEP", "SAE", "nopass"]` or `None`): `"WPA"` by default with a password, which is also right for WPA2, and
  `"nopass"` without. `"SAE"` is for a network that only takes WPA3.
- `hidden` (`bool` or `None`): Whether the network doesn't broadcast its name.

**Raises**

- [`WriteError`](#writeerror): A value has the wrong type or length, or doesn't fit `security`.

```python
>>> wifi(ssid="Cafe", password="correct horse")
'WIFI:T:WPA;S:"Cafe";P:correct horse;;'
```

### vcard

```python
tapirscan.write.payload.vcard(
    *, first_name=None, last_name=None, middle_name=None, prefix=None, suffix=None,
    full_name=None, nickname=None, organization=None, title=None, phones=None,
    emails=None, urls=None, address=None, note=None, birthday=None
) -> str
```

Build a contact as a vCard 3.0, the format that most address books import.

**Parameters**

- `first_name` (`str` or `None`): Given name.
- `last_name` (`str` or `None`): Family name.
- `middle_name` (`str` or `None`): Further given names.
- `prefix` (`str` or `None`): Title before the name, such as `"Dr."`.
- `suffix` (`str` or `None`): Text behind the name, such as `"Jr."`.
- `full_name` (`str` or `None`): The name as shown; by default it is put together from the parts.
- `nickname` (`str` or `None`): Nickname.
- `organization` (`str` or `None`): Company or other organization.
- `title` (`str` or `None`): Job title.
- `phones` ([`Sequence[str | Typed]`](#typed) or `None`): Phone numbers as text, or as [`Typed`](#typed) with what they are for.
- `emails` ([`Sequence[str | Typed]`](#typed) or `None`): Email addresses, like `phones`.
- `urls` (`Sequence[str]` or `None`): Web addresses.
- `address` ([`PostalAddress`](#postaladdress) or `None`): One postal address.
- `note` (`str` or `None`): Free text.
- `birthday` (`str`, `date` or `None`): A `date`, or text as `YYYY-MM-DD`.

**Raises**

- [`WriteError`](#writeerror): The names and the organization are all missing, or a value has the
  wrong type or form.

```python
>>> contact = vcard(
...     first_name="Ada",
...     last_name="Lovelace",
...     phones=[{"value": "+44 20 7946 0000", "type": "WORK"}],
... )
>>> contact.split("\r\n")[:3]
['BEGIN:VCARD', 'VERSION:3.0', 'N:Lovelace;Ada;;;']
```

### mecard

```python
tapirscan.write.payload.mecard(
    *,
    first_name: str | None = None,
    last_name: str | None = None,
    nickname: str | None = None,
    organization: str | None = None,
    title: str | None = None,
    phones: Sequence[str] | None = None,
    emails: Sequence[str] | None = None,
    urls: Sequence[str] | None = None,
    address: PostalAddress | None = None,
    note: str | None = None,
    birthday: str | date | None = None,
) -> str
```

Build a contact as a MECARD, a Japanese format shorter than [`vcard`](#vcard).

It needs a `last_name`. Phone numbers have only digits, spaces and `+-.()/*#`, and
`birthday` is a `date`, or text as `YYYY-MM-DD`.

### mailto

```python
tapirscan.write.payload.mailto(
    *,
    to: str | Sequence[str],
    cc: str | Sequence[str] | None = None,
    bcc: str | Sequence[str] | None = None,
    subject: str | None = None,
    body: str | None = None,
) -> str
```

Build a `mailto:` link (RFC 6068), which opens a new email.

### matmsg

```python
tapirscan.write.payload.matmsg(
    *,
    to: str,
    subject: str | None = None,
    body: str | None = None,
) -> str
```

Build an email in the Japanese `MATMSG:` format; [`mailto`](#mailto) is more common.

### tel

```python
tapirscan.write.payload.tel(number: str) -> str
```

Build a `tel:` link from a number of digits and `-.()*#`, perhaps after a `+`.

### sms

```python
tapirscan.write.payload.sms(
    *,
    number: str | Sequence[str],
    message: str | None = None,
    format: Literal["smsto", "sms"] | None = None,
) -> str
```

Build a text message as `SMSTO:`, or as an `sms:` link (RFC 5724).

Several numbers need `format="sms"`.

### geo

```python
tapirscan.write.payload.geo(
    *,
    latitude: Number,
    longitude: Number,
    altitude: Number | None = None,
    query: str | None = None,
) -> str
```

Build a place on the map as a `geo:` link (RFC 5870).

`latitude` goes from -90 to 90 and `longitude` from -180 to 180 degrees; `altitude`
is in metres. `query` is a search text that some map apps use.

### event

```python
tapirscan.write.payload.event(
    *,
    summary: str,
    start: str | date,
    end: str | date | None = None,
    duration: str | timedelta | None = None,
    location: str | None = None,
    description: str | None = None,
    organizer: str | None = None,
    url: str | None = None,
    uid: str | None = None,
    timestamp: str | datetime | None = None,
) -> str
```

Build a calendar entry (a `VEVENT` in a `VCALENDAR`, RFC 5545).

`start` and `end` are a `date` for whole days or a `datetime`, which is written in
UTC if it has a time zone and as local time if not. As text, they are `YYYY-MM-DD`,
`YYYY-MM-DDTHH:MM[:SS]Z` for UTC, or the same without `Z`. `end` has the
same form as `start`; for whole days, it is the day after the last one. Instead of
`end`, `duration` takes a `timedelta`, or a length in ISO 8601 such as `PT1H30M`.
`timestamp` needs a time zone.

```python
>>> from datetime import datetime, timedelta, timezone
>>> start = datetime(2027, 3, 1, 18, 30, tzinfo=timezone.utc)
>>> party = event(summary="Party", start=start, duration=timedelta(hours=3))
```

### epc

```python
tapirscan.write.payload.epc(
    *, name, iban, bic=None, amount=None, purpose=None, reference=None, text=None,
    information=None
) -> str
```

Build a SEPA credit transfer (EPC069-12, Girocode), which banking apps fill in.

Draw it with `variant="EPCQR"`.

**Parameters**

- `name` (`str`): Name of the payee.
- `iban` (`str`): Account of the payee; its check digits are checked.
- `bic` (`str` or `None`): Bank of the payee.
- `amount` (`Number` or `None`): From 0.01 to 999999999.99 euros; without it the payer enters one.
- `purpose` (`str` or `None`): Purpose code of four upper-case letters, such as `"CHAR"`.
- `reference` (`str` or `None`): Structured reference; one with `RF` (ISO 11649) is checked.
- `text` (`str` or `None`): Free text for the payee, instead of `reference`.
- `information` (`str` or `None`): Note for the payer.

**Raises**

- [`WriteError`](#writeerror): A check fails, a value is too long, or both `reference` and `text`
  are given.

```python
>>> from tapirscan import write
>>> transfer = epc(
...     name="Red Cross", iban="DE89370400440532013000", amount="12.50"
... )
>>> page = write.svg("QRCode", transfer, variant="EPCQR")
```

### swiss_qr

```python
tapirscan.write.payload.swiss_qr(
    *,
    iban: str,
    creditor: SwissParty,
    currency: Literal["CHF", "EUR"],
    debtor: SwissParty | None = None,
    amount: Number | None = None,
    reference_type: Literal["QRR", "SCOR", "NON"] | None = None,
    reference: str | None = None,
    message: str | None = None,
    billing_information: str | None = None,
    alternative_scheme: str | Sequence[str] | None = None,
) -> str
```

Build a Swiss QR bill (SPC 0200).

Draw it with `variant="SwissQR"`, and add `swiss_cross=True` for the cross in the
middle.

`reference_type` follows from `reference` if it is absent; a QR-IBAN needs a QRR
reference and `currency="CHF"`. `debtor` is all of it or none. The amount is 0.01 to
999999999.99 without leading zeros. An amount of `0.00` is only for the notice "DO
NOT USE FOR PAYMENT" (guidelines 4.4), which is not checked. The guidelines v2.4
removed `line1` and `line2` of a party (address type K): they still work, to
reproduce existing bills, but a bank may reject them.

### upn_qr

```python
tapirscan.write.payload.upn_qr(
    *,
    iban: str,
    creditor_name: str,
    creditor_town: str,
    creditor_street: str | None = None,
    payer_iban: str | None = None,
    deposit: bool | None = None,
    withdrawal: bool | None = None,
    payer_reference: str | None = None,
    payer_name: str | None = None,
    payer_street: str | None = None,
    payer_town: str | None = None,
    amount: Number | None = None,
    payment_date: str | date | None = None,
    urgent: bool | None = None,
    purpose_code: str | None = None,
    purpose: str | None = None,
    due_date: str | date | None = None,
    reference: str | None = None,
) -> str
```

Build a UPN QR, the Slovenian payment order.

Draw it with `variant="UPNQR"`.

Dates are a `date`, or text as `DD.MM.YYYY`. `reference` and `payer_reference` hold
the model and the number together, at most 26 characters without spaces, such as
`SI121234-5-67890`.
Names, addresses and `purpose` may not start or end with a space. Layout and control
sum follow the ZBS technical standard, but no official example of a whole payload
was available to test against.

## Parts of contacts and bills

### Typed

`class tapirscan.write.payload.Typed(TypedDict)`

A phone number or email address of a [`vcard`](#vcard) that says what it is for.

**Fields**

- `value` (`str`): The phone number or email address.
- `type` (`str` or `Sequence[str]`, optional): One [`PhoneType`](#phonetype) or [`EmailType`](#emailtype), or a list of them.

### PhoneType

What a phone number of a [`vcard`](#vcard) is for.

One of `"HOME"`, `"WORK"`, `"CELL"`, `"FAX"`, `"VOICE"`, `"PAGER"`, `"MSG"`, `"VIDEO"`,
`"CAR"`, `"ISDN"`, `"MODEM"`, `"BBS"`, `"PCS"`, `"PREF"`.

### EmailType

What an email address of a [`vcard`](#vcard) is for.

One of `"INTERNET"`, `"HOME"`, `"WORK"`, `"PREF"`, `"X400"`.

### AddressType

What the postal address of a [`vcard`](#vcard) is for.

One of `"DOM"`, `"INTL"`, `"POSTAL"`, `"PARCEL"`, `"HOME"`, `"WORK"`, `"PREF"`.

### PostalAddress

`class tapirscan.write.payload.PostalAddress(TypedDict)`

The postal address of a contact; only a [`vcard`](#vcard) takes `type`.

**Fields**

- `street` (`str`): Street.
- `city` (`str`): City.
- `region` (`str`): Region.
- `postal_code` (`str`): Postal code.
- `country` (`str`): Country.
- `type` ([`AddressType`](#addresstype) or [`Sequence[AddressType]`](#addresstype)): One [`AddressType`](#addresstype), or a list of them.

### SwissParty

`class tapirscan.write.payload.SwissParty(TypedDict)`

A party of a [`swiss_qr`](#swiss_qr) bill: single fields, or `line1` and `line2`.

**Fields**

- `name` (`str`): Name of the party.
- `street` (`str`): Street.
- `building_number` (`str`): Building number.
- `postal_code` (`str`): Postal code.
- `town` (`str`): Town.
- `line1` (`str`): First address line, instead of the single fields.
- `line2` (`str`): Second address line, instead of the single fields.
- `country` (`str`): Country.
