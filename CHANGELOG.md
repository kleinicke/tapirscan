# Release notes

## 2.0.1

- Rows of modules in a QR Code or another 2D code are very seldom read as an ITF code of two digits
  now. It happened in Low, and in every mode with ITF alone, to QR Codes of some links. A two-digit
  label that is less than about eight modules high and close to other print is sometimes missed.
- Python and JavaScript: the errors for the mode `very-high` and the formats `linear` and `matrix` say
  what to use instead, as does the one for `ScanSession` in Python.
- The [README](https://github.com/kleinicke/tapirscan#supported-formats) shows what each format looks like, where it is found and
  which group reads it. Airline baggage tags carry ITF, not IATA 2 of 5, as the format guide said.

## 2.0.0

Many more codes are read, above all small, blurred, tilted, curved and damaged ones, for much less
work. `scan` with its `values` and `barcodes` works as before in every language.

### What breaks

- **`all` has 40 formats instead of 18**, takes longer and has formats without a check. Write
  `extended` for what `all` was.
- **`common1D` is gone.** Write `["retail", "Code128", "Code39", "ITF"]`.
- **The mode `very-high` is gone.** Write `high`, which now does the work of both.
- **ITF codes of two digits are read**, and MSI Plessey codes without a valid check digit. If your labels
  have a fixed length or a check digit, check it.
- **Python**: `scan_first(image)` replaces `stop_after_first=True`. `ScanSession`, which stays in
  JavaScript, and `library_dir` are gone.
- **JavaScript**: the Turbo presets are gone. If you serve the WASM files yourself, copy `scan.wasm`.
- **`parallel`** is on or off, and the environment variables `TAPIRSCAN_THREADS` and
  `TAPIRSCAN_LIBRARY_DIR` are gone.

The [migration guide](docs/API_MIGRATION.md#upgrading-from-181) has the full list for every language.

### Codes read

Codes that Medium reads with every format selected on 3,674 test pictures, photos and drawn ones,
which were kept apart while the scanner was developed:

| Format                             | Codes | 1.8.1 |   Now |
| ---------------------------------- | ----: | ----: | ----: |
| EAN and UPC                        | 1,323 | 1,053 | 1,283 |
| Code 128                           |   670 |   460 |   631 |
| Code 39, Code 93, Codabar, Code 11 |   959 |   697 |   905 |
| ITF and 2 of 5                     |   464 |   265 |   444 |
| MSI Plessey, Telepen, Pharmacode   |   346 |   158 |   306 |
| DataBar                            |   412 |   167 |   338 |
| QR Code, Micro QR, rMQR            |   500 |   309 |   442 |
| Data Matrix                        |   436 |   244 |   389 |
| Aztec                              |   147 |    24 |   133 |
| PDF417 and MicroPDF417             |   339 |   184 |   302 |
| MaxiCode, DotCode, Han Xin         |   284 |   168 |   228 |
| Postal codes                       |   671 |   375 |   621 |
| **All**                            | 6,551 | 4,104 | 6,022 |

- **Every mode** reads more codes that are small, blurred, tilted, low in contrast or in uneven light, and
  codes in noisy pictures.
- **EAN and UPC** codes are read on bent or creased packages, under glare, behind plastic, in little
  light and with one damaged digit: Medium reads 4,985 instead of 4,244 codes on 6,175 test
  photos.
- **Light on dark**: every mode reads bar codes printed light on dark, except PDF417; Low did not read
  them at all. A light QR Code is also read beside a dark one.
- **Curved and tilted labels**: bar codes, QR Codes, Data Matrix, Aztec Codes and stacked DataBar labels
  on bottles and jars or photographed at a steep angle are read more often.
- **Trimmed labels**: most bar codes need a margin of only one to four modules where dark ground follows
  on both sides.
- **Sheets**: equal labels close above each other are counted one by one, dense sheets take about
  half the time, and small labels in large photos are found. In return, a label that a stripe of
  glare, ink or tape cuts in two is counted twice more often.
- **Damaged codes**: scratched or partly covered Code 128, Code 93, Data Matrix, MicroPDF417, Micro
  QR and rMQR symbols are read more often. One hidden character of a Code 128 or Code 93 is computed from
  the check characters if all others read clearly.
- **Codes of dots**: small and blurred DotCode symbols are read more often, as are, in Medium, dot-peened
  and ink-jet Data Matrix symbols in large photos.
- **Postal codes** that are blurred, seen at an angle, crossed by a shadow or light on dark are read more
  often, and as often with all postal formats selected as with one.
- **Add-ons** of two or five digits beside EAN and UPC codes are read more often at steep angles, on
  curved labels and in small print, and far less often wrongly. In return, those under glare, on wavy
  paper or much paler than the code are read less often.
- MicroPDF417 codes that hold Code 128 or GS1 data, a lot or serial number, or a 05 or 06 macro, and
  MaxiCode symbols that hold only the address are read. Before, they were left out.

### Wrong and partial reads

- Strongly blurred EAN and UPC codes no longer give a wrong number with a valid check digit, because
  each number has to fit the gray levels of the bars.
- Parts of a longer code are reported far less often as a code of their own, as are bars that the
  image border, a finger or a shadow cuts off: a UPC-E in an EAN-13, a short ITF, Codabar, MSI
  Plessey, 2 of 5, Pharmacode or KIX number in a longer one. An MSI Plessey code that ends less than
  three to four narrow bars from only one image border is left unread in return.
- Bar codes without a check character are read short less often when their end is covered or faded.
- Only numbers that a UPC-E label can be printed with are reported as UPC-E.
- A read without a check character that lies on the bars of a Code 128 or Code 93 is dropped.
- Damaged Aztec symbols are no longer read with a few wrong characters at their end, nor DotCode
  symbols with one or two characters too many.

### Speed

Processor instructions for a picture, compared with 1.8.1 on 74 photos:

| Formats                               | Medium |   Low |
| ------------------------------------- | -----: | ----: |
| 20 formats: `extended`, Telepen, rMQR |  −53 % | −37 % |
| Retail                                |  −61 % | −22 % |
| Data Matrix alone                     |  −56 % | −36 % |
| QR Code alone                         |   −6 % | +10 % |
| Code 128 alone                        |   −7 % | −12 % |

- `all` names 40 formats now instead of 18. On photos without a code it takes about 15 % less
  processor time than the `all` of 1.8.1 in Medium, but 20 % more in Low and 40 % more in High.
  `extended`, which has the same 18 formats as that, takes about 55 % less in Medium, 40 % less in Low
  and 20 % less in High. Low with the retail formats takes about as long as before there.
- With these 20 formats, a frame without a code, such as a camera pointed at a wall, takes Medium a fifth to
  two fifths of the work, and less than a tenth if there is noise in it. With the retail formats
  alone, a blank frame takes as much as before and a wall about 40 % less. With Code 128 alone, a
  wall takes half as much again, because blurred and faint labels are looked for longer.
- Finely striped ground, such as cardboard, fabric or brushed metal, takes less work with them, too, and
  MicroPDF417 labels on it are read more often.
- The time varies less between nearly equal images, such as frames turned by a fraction of a degree.
- Packed gray images are scanned in place and are the cheapest input.
- Stopping at the first code (`stop_after_first`, in Python `scan_first`) ends sooner, and threads
  no longer change which code it returns.
- The native library and the npm package are smaller: one engine takes the mode as an option.

### Python

- **The Python API is new.** Programs that use `scan`, `result.values` and `result.barcodes` run
  unchanged; the [migration guide](docs/API_MIGRATION.md#python) lists the names that changed.
  - `scan` opens files itself: `tapirscan.scan("label.jpg")`. It also takes the bytes of a file
    or an open file, and turns photos upright as their EXIF orientation says. Pillow is
    installed with the package.
  - A result is a sequence: `for barcode in result`, `len(result)`, `result[0]`, `if result`.
    `Barcode` has a `center`, `Rect` has `right`, `bottom` and `box` for cropping, and
    structured content is a mapping: `barcode.content["ssid"]`. A place that `inspect` could not
    read has a `rect` and a `center`, too.
  - `scan_many` yields each image with its result as soon as it is due instead of returning a
    list at the end, takes generators of any length, stops when the loop is left, and can return the
    errors of single images with `return_exceptions=True`.
  - Threads can share one `Scanner`, whose scans then run at the same time. Scanners can be
    copied and pickled.
  - `formats` takes names and groups in any mix, such as `["retail", "QRCode"]`, and an unknown
    name is answered with the one that was probably meant.
  - `value_range=(0, 4095)` scans 12-bit images, and 16-bit image files work.
  - An image that can't be scanned raises `ImageError`, a `ValueError`, and a missing native
    library an `ImportError`.
  - The command `tapirscan label.jpg` prints the barcodes of image files.
  - `ScanSession`, `library_dir` and `TAPIRSCAN_LIBRARY_DIR` are gone.
  - The MCP server turns photos upright.
  - The [API reference](bindings/python/API.md) is sorted by topic, with links between the names,
    the arguments and errors of every function, and a separate page for generating barcodes.

### Generating barcodes

The [migration guide](docs/API_MIGRATION.md#upgrading-from-181) lists what changed in the API of the
writer, `tapirscan/write` and `tapirscan.write`.

- **Colors**: `image` returns RGBA pixels if a color isn't gray or is transparent, or if there is a
  logo. Before, a blue code came out gray unless `channels` was 4.
- **Logos**: a QR Code with a logo gets the smallest version that the logo fits in. Before, a short
  link with a logo was an error. In Python, `logo` takes a path, a Pillow image or an array, as `scan`
  does, and so does the background of a test scene.
- **Print size**: a PNG states the `dpi` that it was drawn for, so that programs print it in its real
  size.
- **`text` is what a scanner returns**: GS1 data without brackets (`printed` keeps them for bar codes),
  MaxiCode with its address, and all bytes of a Code 128. `verify` failed for these codes before, and for bytes that
  aren't text.
- `ecc` takes the letters `"L"`, `"M"`, `"Q"` and `"H"` for QR Code, Micro QR and rMQR in Python and
  JavaScript.
- A MaxiCode mode without an address (4 to 6) is an error together with `primary`, which was ignored.
- Python: the payloads take `date`, `datetime` and `timedelta` for events, birthdays and payments, and
  `from tapirscan.write.payload import wifi` works.
- Python: errors name the option, list the names there are and suggest a close one, and the result of
  `verify` is true if every try was read.
- Python: test scenes have a module of their own, `tapirscan.write.scenes`.
- The MCP server puts a `logo` from its allowed folders into QR Codes. The ending of `save_to` decides
  between PNG and SVG; before, `code.svg` could hold a PNG. Misspelled options of a scene's code are
  errors.

### Added

- Barcodes report their symbology identifier (ISO/IEC 15424, "AIM identifier"), the prefix such
  as `]C1` with which warehouse software recognizes GS1 data: `symbology_identifier` in Python, Rust
  and C++, `symbologyIdentifier` in JavaScript, Java, Swift and Dart, and
  `TAPIRSCAN_FIELD_SYMBOLOGY_IDENTIFIER` in C. The text stays as it is. The
  [table](docs/FORMATS.md#symbology-identifiers) lists the identifiers of all formats.
- The format groups `extended` and `postal`, see [Changed](#changed). The
  [format guide](docs/FORMATS.md#format-matrix) shows how to read only GS1 data.
- `tapirscan/browser/retail` is `tapirscan/browser` for pages that scan only products. It reads
  EAN-13, EAN-8, UPC-A and UPC-E with the same results in every mode, and
  [loads 0.9 MB](docs/BROWSER_DEPLOYMENT.md#what-a-build-contains) of WASM (0.33 MB with gzip)
  instead of 3.2 MB (1.2 MB). Its file is `tapirscan/wasm/retail.wasm`.
- JavaScript: a list of formats can hold groups, as in `formats: ["retail", "DataBar"]`, and
  `formatGroups` has the formats of each group. It replaces `retailFormats`, `commonLinearFormats`,
  `commonFormats`, `linearFormats` and `matrixFormats`.
- JavaScript: every result has an `imageSize`, so that a page can draw outlines over a picture it
  never decoded itself.
- `parse_content` accepts a text behind any symbology identifier. Before, it knew five of the GS1
  ones, without the `]z1` of Aztec Codes, and found no web address behind `]Q1`.

### Changed

- **The format group `all` has every kind of barcode, 40 formats instead of 18.** What it had before
  is now `extended`: `common` and the formats of tickets, ID cards, parcels, hospitals and libraries.
  With `retail`, `common`, `extended` and `all`, each group holds the one before; `1D` and `2D` are
  the two halves of `extended`, and `postal` has the codes on letters. `all` takes longer and has
  formats without a check, so use it to find out which format you have. Only Code 32, PZN, Extended
  Code 39 and numeric Telepen stay outside: they give the text of another format differently.
  `common1D` is gone. In Rust, C++, Java, Swift and Dart the constants for `1D` and `2D` have these
  names too, `ONE_D` instead of `LINEAR` and `TWO_D` instead of `MATRIX`. Rust's list of all formats
  is `Format::VALUES` instead of `Format::ALL`.
- **High and Very High are one mode, High.** The name `very-high` is gone in every language. High
  reads everything that Medium reads, then scans a sharpened copy of the image and, if nothing is
  read by then, one with lifted shadows and a turned one.
- **JavaScript: one WASM file, `scan.wasm`, has every mode.** Use `tapirscan/browser` with its
  `mode` option: a build then contains 3.2 MB of WASM instead of 24 MB. The entries for single modes
  still work, but only change the default mode, and load 3.2 MB, which is more than before for Low
  (2.7 MB) and less for Medium and High (3.3 and 3.4 MB). Imports of `low.wasm`, `medium.wasm` and
  `high.wasm` from `tapirscan/wasm/` lead to the same file. If you serve the files yourself, copy
  `scan.wasm` instead of the file of your mode; files of older versions are refused. The
  error code `abi_mode` and the WASM export `tapirscan_mode` are gone.
- **Removed: the experimental Turbo presets** (`experimentalTurbo: 2 | 4 | 8 | 16` in JavaScript,
  `wasm/experimental-turbo*.wasm`, the `abi_turbo` error code and the WASM export
  `tapirscan_experimental_turbo`). Use `mode: "low"`.
- **The preview `ScanSession` is only in JavaScript** (`tapirscan/session`) from now on. In the other
  languages, keep a set or a count of each read's format and text.
- **`parallel` is a plain yes or no in every language, and on by default.** The environment variable
  `TAPIRSCAN_THREADS` is gone, as is Java's `TAPIRSCAN_LIBRARY_DIR`: use `-Dtapirscan.library=FILE`.
- `gs1` and `reader_initialization` (`readerInitialization`) of a barcode are plain booleans in every
  language, so that `if barcode.gs1` is all it takes. "Not reported" told nothing: it stood for
  formats that have no such mark.
- JavaScript: `inspect` leaves the `format` of a region out where it is not known, instead of
  `"Unknown"`, as the other languages do. The type `Image` is now `PixelImage`, and
  `diagnostics.regions`, which repeated `undecoded`, is gone. A wrong format name gets a suggestion,
  and the error of a wrong image says which of its fields is wrong.
- Rust: every build of the crate has all modes, and the `mode-*` features are gone. `Error` is
  `#[non_exhaustive]`, like `Mode` and `EanAddOnPolicy`, and no longer has `Engine`.
- The sequence id of a Macro PDF417 code is its file id as digits, three for each codeword, as
  ISO/IEC 15438 (H.2.2) asks. Before, the codewords were read as text, so that different files could
  have the same id: both 27 and 28 gave `A`, and now give `027` and `028`.
- `inspect` no longer lists a code that was read under `undecoded` as well, nor the search windows
  and candidates of the EAN and UPC scanner that is gone. Its raw diagnostics no longer hold a
  `recovery` nor the flags `unfinished`, `localizationLimited` and `workLimited`, which had the
  same value for nearly every picture, and results always have a `mode`.

### Fixed

- `rect` never starts below 0 when a barcode's outline reaches over the left or upper image border.
  Cropping with it could fail or give an empty picture before.
- The corners of every barcode's outline run clockwise, as documented, also those of PDF417 symbols on their
  head and of mirrored symbols.
- High sorts all its barcodes by support, as documented. Those it found only on an altered copy of the
  image came last before, however well they were supported.
- Python and the MCP server read transparent image files and Pillow images as they look on white. A
  black code on a transparent PNG was not found before; a white one no longer is. The alpha channel
  of a NumPy array is ignored, as before.
- QR Codes keep Katakana, Greek and Cyrillic in Hanzi mode, characters that are cut between two
  segments, and bytes outside the declared character set. With FNC1 in second position they are no
  longer marked as GS1, and their text starts with the application indicator.
- With `Code39` and `Code39Extended` selected, health industry labels (HIBC) stay Code 39 with their
  fields, instead of losing their first characters. `TelepenNumeric` gives the printed characters as
  payload bytes, as the Code 39 variants do.
- Aztec Codes are marked as GS1 only when FNC1 comes first, and a DotCode no longer when FNC1 follows
  its first two digits, which name an application.
- Micro QR Codes of size M3 with level M correct four damaged codewords instead of three.
- A C scanner works again after a panic, and a read without a valid outline no longer fails the whole
  scan. Python says which native library it cannot load and what to do about it.

## 1.8.1

Faster first-hit scans, an MCP server for AI assistants, a Python API reference
and a fix for bundlers that inline the JavaScript core into a `blob:` worker.
No API changes.

### Added

- Python: an MCP server for AI assistants, `tapirscan-barcode-mcp`, installed with
  `tapirscan[mcp]`. It scans images, generates SVG and PNG barcodes, and renders
  distorted test scenes. See the Python README.
- Python: an API reference, `bindings/python/API.md`, with every public function,
  class and field, generated from the docstrings by `scripts/python_api_reference.py`.
  CI checks that it is current.

### Changed

- From Medium up, inverted (light on dark) Code 128 and Code 93 barcodes are
  retried in images where nothing else was read, as retail barcodes already were.
- From Medium up, large images get the whole-image Code 39 sweep even when no
  retail format is selected, which finds more small Code 39 labels.
- Code 39, Code 93, DataBar, DataBar Expanded and rMQR can now end a first-hit
  scan early. From Medium up it also returns sooner when linear and 2D formats
  are selected together. An image with both a 2D code (such as QR Code or Data
  Matrix) and a linear barcode may now return the linear one.
- First-hit scans run the 2D readers before the linear sweeps, and QR Code before
  the other 2D readers, so QR codes are returned much sooner (about half the time
  in Medium and High in the browser build). Other 2D codes can take a few percent
  longer. An image with several 2D codes may now return its QR code.
  A first-hit scan that ends on a 2D read returns only that read, not any linear
  barcode found in the same image.
- DotCode can now end a first-hit scan early, which makes DotCode images up to a
  quarter faster in High.
- ITF and Codabar are now tried in the first localized pass of a first-hit scan and can
  end it once six rows agree, which makes their images about 40 % faster in Medium and
  High.
- In a first-hit scan, the group of 2D readers (Data Matrix, Aztec, PDF417 and others)
  stops at the first reader that reads when the groups run one after another, as in the
  WebAssembly build. Data Matrix images are about a quarter faster in Medium.
- EAN-8 is now tried in the first localized pass of a first-hit scan and can end it, which
  makes EAN-8 images up to four times faster in Medium when 2D formats are also selected.

### Fixed

- JavaScript: the core scanner now loads when a bundler inlines it into a `blob:`
  worker. Relative `wasmBaseUrl` values resolve against the page origin there,
  and `loadWasm` alone is enough. Before, both failed with "Invalid URL".

## 1.8.0

A first-hit scan option, styled QR codes, QR payload builders, a Python format
enum and fixes for non-ASCII text. Writer users and a few others need changes:
[upgrading from 1.7.0](docs/API_MIGRATION.md#upgrading-from-170).

### Added

- A per-call `stopAfterFirst` (`stop_after_first`) scan option in every binding,
  off by default: `scan` and `inspect` return at most one barcode. The search
  ends early for 2D codes and for well supported EAN-13, UPC-A and Code 128
  reads; other formats are scanned as before and cut to one result.
- Retail barcodes in color images: additional retries recover some more reads.
  In Medium, disputed reads are checked against the original pixels.
- Python: `tapirscan.BarcodeFormat`, an enum of the format names, accepted
  wherever a format is named, including by the writer
  ([#2](https://github.com/kleinicke/tapirscan/issues/2)).
- Writer: styled QR Codes in `tapirscan/write` (JavaScript) and `tapirscan.write`
  (Python): `moduleShape` / `module_shape` (`square`, `rounded`, `dots`),
  `eyeShape` / `eye_shape` (`square`, `rounded`, `circle`), `eyeColor` /
  `eye_color` and a centred `logo` (raw RGBA, at most 4096 * 4096 pixels; it
  makes error correction level H unless `ecc` is given), for `image` and `svg`.
  Only square eyes are read by every reader: OpenCV's detectors do not read
  `rounded` or `circle` eyes (Tapirscan, zxing-cpp and zbar do). A color with
  alpha is composited over the background, which is composited over white, for
  the 3:1 contrast check. Styles with too little
  contrast, a logo that hides finder, timing or format modules or too much of the error
  correction, and styles on other formats are `invalid_option`. See
  [Styled QR codes](docs/GENERATING_BARCODES.md#styled-qr-codes).
- Writer: `verify` in both bindings renders a code at 2.5, 3 and 4 px per module,
  upright and rotated 15 degrees, with and without a mild blur, and reads each
  render back with the Tapirscan scanner (loaded only when `verify` is called).
  It is a self-check, not a replacement for testing on target phones.

- Writer: QR payload builders, `writer.payload.wifi({ ssid, password, security,
hidden })` in JavaScript and `payload.wifi(...)` in Python, and likewise
  `url`, `vcard`, `mecard`, `mailto`, `matmsg`, `tel`, `sms`, `geo`, `event`,
  `epc` (Girocode), `swiss_qr` / `swissQr` and `upn_qr` / `upnQr`. They return the
  text to encode as a QR Code, reject invalid input with `invalid_data` or
  `invalid_option` and escape each format. The variants `SwissQR` and `EPCQR`
  fix error correction level M and the size limits; `swiss_cross` /
  `swissCross` draws the Swiss cross on a `SwissQR` code in `image` and `svg`;
  the encoder picks the smallest version that carries it (10 for a short bill;
  12, 14 and 16 are skipped). Rust: `Options::swiss_cross`. Pixels sent to the
  writer ABI without `logo_width` and `logo_height` are an `invalid_option`.
  The pure Rust logic is `tapirscan_write::payload`. See
  [QR payloads](docs/GENERATING_BARCODES.md#qr-payloads).
  The builders are strict and never alter input: a key given twice, a list where
  one value is expected (or a bare string where a list is expected), text
  outside ISO 8859-2 (`UPNQR`) or the Swiss Latin set, a lone surrogate, a Swiss
  bill over 997 UTF-8 bytes and event times such as `12:345Z` are errors; line
  breaks are normalised to LF; all-hex Wi-Fi SSIDs and passwords are quoted; an
  EPC `RF` reference must be a valid ISO 11649 reference; `geo` `query` is a
  documented vendor extension. Limits: vCard and VEVENT lines are not folded at
  75 octets, events have no `UID` / `DTSTAMP` unless given (strict importers may
  require them), `url` and `tel` are checked loosely, the Swiss K address is
  still written although guidelines v2.4 removed it, and no byte-exact UPN QR
  specimen was available (layout and control sum follow the ZBS standard).
  Specification rules: the Swiss character set is that of guidelines 4.1.1, a
  QR-IBAN or QRR needs `CHF`, amounts have no leading zeros (`0.00` is only for
  the "DO NOT USE FOR PAYMENT" notice), a UPN reference has no spaces and UPN
  text no leading or trailing spaces, a WPA password is 8 to 63 UTF-8 bytes (or
  64 hex) and SAE 1 to 128, `tel` writes `#` as `%23`, and `host:port` is not a
  URL. JavaScript and Python write numbers as the same plain decimal text. The
  Wi-Fi quoting of numeric values follows ZXing and is not verified on devices.

### Fixed

- Writer: non-ASCII text came back garbled (`cafÃ©`) from Data Matrix, PDF417,
  MicroPDF417, Aztec, MaxiCode, DotCode and Code 128, because the UTF-8 bytes
  were written without saying so.
- Reading text without an ECI: Western European text in QR Codes could come back
  as Japanese (`Straße` as `Straﾟe`). UTF-8 in Data Matrix, PDF417, MicroPDF417,
  Aztec, MaxiCode and DotCode came back garbled (`StraÃŸe`). Windows-1252
  punctuation such as `’` and `€` is now read.

### Changed

- Python: `barcode.format`, `composite.linear_format` and `ScanEntry.format` are
  `BarcodeFormat` members. They still equal their names; `repr` differs.
- Reading Japanese text without an ECI needs two kanji or kana in a row, or three
  half-width kana. Shorter pieces, such as the `円` in `100円`, are now read as
  Windows-1252. `payload_bytes` has the bytes.
- Reading binary data without an ECI from Data Matrix, PDF417, MicroPDF417,
  Aztec, MaxiCode, DotCode and Micro QR: `text` is no longer always one character
  per byte, so use `payload_bytes` to get the bytes.
- Writer: non-ASCII text is now written as ECI 26 (UTF-8) in QR, rMQR, Data
  Matrix, PDF417, MicroPDF417, Aztec, MaxiCode, Han Xin and DotCode, unless
  `eci`, `multibyte`, `gs1` or a `variant` says otherwise. Code 128 writes it as
  ISO 8859-1 and rejects other characters with `invalid_data`. This applies to
  JavaScript and Python strings and Rust's `encode_str`; bytes and ASCII text
  give the same symbols as before. zxing-cpp misreads most MicroPDF417 symbols
  with this ECI. See
  [non-ASCII text](docs/GENERATING_BARCODES.md#non-ascii-text).
- Writer ABI version 11 (was 8): new request keys `text`, `module_shape`,
  `eye_shape`, `eye_color`, `logo_*` and `swiss_cross`, and the operation
  `payload`; logo pixels travel in the request's pixel buffer.
- Rust: `RenderOptions` is no longer `Copy` (its style can own the logo pixels);
  pass it by reference or clone it.

## 1.7.0

The scanner API only changes in some structured content fields. The writer has a
new, incompatible scene API; see
[upgrading from 1.6.0](docs/API_MIGRATION.md#upgrading-from-160).

### Breaking changes

- Structured content: some fields of formerly experimental kinds are renamed.

  | Kind              | Before                                     | After                                            |
  | ----------------- | ------------------------------------------ | ------------------------------------------------ |
  | `Leitcode`, `DPD` | `postcode`                                 | `postalCode`                                     |
  | `Mailmark2D`      | `returnPostcode`, `returnToSender`         | `returnPostalCode`, `serviceType`                |
  | `EPCPayment`      | `name`, `purpose`, `text`                  | `creditorName`, `purposeCode`, `message`         |
  | `UPNQR`           | `payerIban`, `payerReference`, `payerName` | `debtorIban`, `debtorReference`, `debtorName`    |
  | `UPNQR`           | `payerStreet`, `payerCity`                 | `debtorStreet`, `debtorTown`                     |
  | `UPNQR`           | `name`, `street`, `city`                   | `creditorName`, `creditorStreet`, `creditorTown` |

  The `UPNQR` `amount` is now a decimal number such as `12.50` with `currency`
  `EUR` (was eleven digits of cents), and both are absent for a blank amount.

- Structured content: `SwissQRBill`, `EPCPayment`, `HIBC`, `UPNQR`,
  `Mailmark2D`, `UPUS10` and `DPD` check more of their standards, so some
  malformed texts that had content are now plain; see
  [validation](docs/CONTENT.md#validation).

- Writer ABI 8 replaces ABI 2: rebuild the writer library or WASM with the
  bindings.
- Writer: `scene()` is exact and draws nothing at random on its own. Every code
  needs `at`. The new `randomScene()` (JavaScript), `random_scene()` (Python),
  `augment::random::scene` (Rust) and ABI operation `random_scene` draw the open
  options from a seed and return an exact scene that you can store, edit and
  render. `random`, `randomEffects`, codes without `at` and a number of
  occluders move there. Random scenes no longer rotate codes in the image plane,
  and seeds give other scenes than before.
- Writer: renamed or replaced scene options (JavaScript names; Python and the
  ABI follow):

  | Before               | After                                     |
  | -------------------- | ----------------------------------------- |
  | `modulePx`           | `moduleSize`, also in the ground truth    |
  | `color: true`        | `channels: 4`                             |
  | label `"none"`       | label `"transparent"`                     |
  | `occlude: 2`         | `occluders: [{ kind, at, size }]`         |
  | `shine`              | `specular: { strength, position, width }` |
  | `glare: 0.5`         | `glare: { strength, x, y, radius }`       |
  | `halftone` in pixels | `halftone` as a period in modules         |

- Writer: `damage` is the damaged share of the symbol area (flipped cells only
  with `damageKind: "cells"`) and `gradient` keeps the mean brightness.
- Writer: every option has one range, and a value outside it is an
  `invalid_option` error instead of being clamped or ignored. This includes a
  module size that is not above 0 and a non-finite rotation. Images are limited
  to 16384 pixels a side.
- Writer in Rust: `render::gray`, `render::rgba` and `svg::to_svg` return a
  `Result`, and `RenderOptions::module_size` and `bar_height` are `Option<f32>`.
  `rotation` is `rotate`; the `Code` fields `center`, `module_px`, `curvature`,
  `mirrored`, `inverted`, `occlusions` and `shine` are `at`, `module_size`,
  `curve`, `mirror`, `invert`, `occluders` and `specular`; `Scene::color` is
  `channels`; code colors are RGBA. Build codes with `Code::new(symbol, x, y)`.

### Added

- Writer: exact output size with `width` and `height` (pixels, after rotation)
  and `snap` for whole pixels per module; see
  [exact output size](docs/GENERATING_BARCODES.md#exact-output-size). One side
  keeps the aspect ratio; both make a linear code fill the image and center
  anything else on padding.
- Writer: physical module size with `moduleMm` and `dpi` (the SVG gets its size
  in millimeters; PNG files carry no resolution metadata) and `padding` in
  pixels around the image.
- Writer: optional human-readable text (`human_readable` / `humanReadable`) in a
  built-in font, the same in PNG, SVG and scenes, with the GS1 layout for EAN,
  UPC and add-ons (also on the linear part of a GS1 Composite), extended guard
  bars on EAN/UPC symbols (`guard_bars` / `guardBars`, on unless set to false)
  and Code 39 `asterisks`. Symbols report the printed line as `printed` beside
  the scanned `text`, and so does scene ground truth.
- Writer scenes: transparent backgrounds and `RRGGBBAA` colors, crumpled paper,
  codes on displays, drawn bottles, codes partly off the canvas (random scenes),
  kinds of damage and occluders, paper grain, ragged edges, faded ink, a movable
  shadow and gradient, chromatic aberration, warmth and tint, a seed per code,
  and a `flatten` helper for transparent renders.
- Writer scene ground truth: `outline` (the symbol edge following curve, warp
  and crumple), `covered` (share under occluders) and `visible`.
- Structured content: all kinds and their field names are now stable. New
  fields: street, building number, postal code and town of structured
  `SwissQRBill` addresses; `HIBC` `expiryFormat`, `manufactureDate` and
  `supplemental`.
- Datalogic 2 of 5 (`Datalogic25`, opt-in), read and written.
- `DotCode` reading (opt-in; the writer already drew it): turned and inverted
  symbols, 5 to 200 dot columns and rows. Mirrored symbols are not read, and
  small, blurred or merged dots are missed more often than other 2D codes,
  most of all in Low, which searches with fewer thresholds.

### Changed

- `MicroPDF417` is no longer marked experimental. It stays opt-in: no format
  group includes it. [Its limits](docs/FORMATS.md#micropdf417) are listed with
  the formats.
- `MicroPDF417` and GS1 Composite reading follows the module width as it changes
  along a row: symbols turned about their vertical axis, which were mostly missed
  from about 30 degrees, are now read up to about 50 degrees in rendered tests.
- Writer: `MicroPDF417` symbols whose data starts in byte compaction state the
  latch (901) where the symbol has room. Byte compaction is the symbology's
  default, but some other readers assume PDF417's text compaction and returned
  wrong text. Such symbols have other codewords than before.
- Writer scenes: a `curve`d label now looks like one on a bottle. The middle
  column keeps its shape, the top and bottom edges curve towards each other at
  the sides, and the sides are shaded (`sideShade`). The same input gives other
  pixels than before, and 2D and postal codes on strong curves read somewhat
  less often (Han Xin most, from about 55 degrees).
- Writer: `image` and `svg` now agree on the size for fractional module sizes,
  and the SVG of a rotated code is centered like the image.
- Python writer: `WrittenImage.pixel_image()` composites transparent pixels over
  white.

### Fixed

- Structured content: VINs with the letters R to Z in weighted positions were
  checked with wrong letter values, so valid VINs had no content and some
  invalid ones did.
- Structured content: `AAMVA` licenses lost the first element of a subfile in
  some layouts, and `DL` or `ID` inside a value could cut it.
- Structured content: `HIBC` supplemental data and secondary data with a `/`
  link character were read wrongly.
- Writer: random scenes no longer override a value you set to its default, such
  as `contrast` 1 or `damage` 0.
- Writer: a `DotCode` macro message that implies its trailer no longer encodes
  the trailer a second time.
- EAN-13, UPC-A and EAN-8 symbols with a left digit clearly printed in the
  wrong (even) parity where only odd parity is allowed are no longer read. For EAN-13 that is
  the first left digit, for EAN-8 any of the four.

## 1.6.0

Native consumers must rebuild for ABI 8, and a scanner with default options now
reads the `common` formats, which takes longer per frame than the retail
formats of 1.5.0. Select `retail` to keep the previous behavior. Reads, geometry
and timing can differ from 1.5.0. See the
[migration notes](docs/API_MIGRATION.md#upgrading-from-150).

### Breaking changes

- **The default formats are now `common` in every binding**, no longer
  retail only: EAN13, UPCA, EAN8, UPCE, Code128, Code39, ITF, QRCode and
  DataMatrix. **Scanning with the defaults takes noticeably longer per frame.** If you only need EAN/UPC, select
  `retail` explicitly to keep the previous behavior and speed.
- Format masks are 64-bit in every binding. Native consumers must rebuild for
  ABI 8 (`uint64_t` format fields and masks; every structure starts with a
  `struct_size` the caller sets, so later fields can be added without a new
  ABI); the raw
  WebAssembly adapter is ABI 4 and takes masks as low and high 32-bit halves.
  Existing formats keep their bits, the EAN add-on policy stays a separate
  option, and the JavaScript API is unchanged. See the
  [migration guide](docs/API_MIGRATION.md).

### Added

- A barcode writer, separate from the scanner: `tapirscan/write` in JavaScript
  (its own `wasm/write.wasm`, loaded on first use) and `tapirscan.write` in
  Python wheels. It draws every format the scanner reads, GS1 Composite
  components, application variants such as ITF-14 and SSCC-18, and `DotCode`
  and `DXFilmEdge`, and builds synthetic test scenes with ground truth. The
  writer API is a preview and may still change in minor releases. Every
  rejected payload or option is a `WriteError` with a code shared by Rust,
  JavaScript and Python (`invalid_data`, `data_too_long`, `invalid_option`,
  `unsupported`, `internal`); unknown option names, wrongly typed values,
  `image` channel counts other than 1 and 4, and scene colors that are not
  opaque are errors. A seeded image or scene repeats exactly with the same
  writer build; native builds on other platforms may differ slightly. See
  [Generating barcodes](docs/GENERATING_BARCODES.md).
- Royal Mail 4-State Customer Code (`RM4SCC`, bit 4294967296), `KIX`
  (8589934592), `AustraliaPost` (17179869184), `JapanPost` (34359738368) and
  `IntelligentMail` (68719476736). They are selected only by name and share one
  bar reader, so selecting several costs about as much as one. `RM4SCC` text is
  reported without the verified check character. `KIX` has none: it reads only
  Dutch address-shaped text from rows with a quiet zone at both ends. See
  [the format notes](docs/FORMATS.md#four-state-postal-codes).
- Han Xin Code (`HanXin`, bit 137438953472), versions 1 to 84, selected only by
  name. The Unicode, GS1 and URI modes are not read, and strong perspective
  loses large symbols. See [the format notes](docs/FORMATS.md#han-xin-code).
- Telepen (`Telepen`, bit 268435456) and rectangular Micro QR (`RMQRCode`, bit
  2147483648), selected only by name. `TelepenNumeric` reads ASCII-start
  Telepen labels as digit pairs.
- Experimental MicroPDF417, selected explicitly as `MicroPDF417`, including
  symbols tilted away from the camera. It is not in `all` or `2D`.
- Experimental `ScanSession` in the JavaScript, Python, Java, Android, Swift,
  Flutter, C++ and Rust bindings: it keeps the state of a scanning workflow
  (duplicates, quantities, undo). Every binding accepts a decoded barcode.
- Experimental camera controls in JavaScript: zoom, torch, continuous focus and
  tap-to-focus where the browser supports them. iPhone and iPad browsers
  (WebKit) support zoom and torch but no focus controls. `CameraScanner` asks
  for continuous autofocus by default (`autoFocus: false` turns it off).
- Python wheels and native release archives for Linux on musl (Alpine 3.13+ and
  other musl 1.2+ distributions) on x86_64 and ARM64, a `win_arm64` wheel and a
  `windows-arm64` native library, which the Dart build hook downloads.
- Android: the AAR also ships `armeabi-v7a` and `x86` libraries and supports
  API 21+ (was API 24+, 64-bit only). Apps with minSdk 21 to 23 need core
  library desugaring for `Optional`. Flutter builds for 32-bit Android, and the
  release adds `android-arm` and `android-ia32` native archives. The C ABI and
  the C++ wrapper build on 32-bit targets; sizes that do not fit the address
  space return `TAPIRSCAN_ERROR_ARGUMENT`.
- Postal formats `Mailmark` (Royal Mail 4-state C and L, bit 549755813888),
  `POSTNET` (4398046511104), `PLANET` (8796093022208) and `KoreaPost`
  (2199023255552), and `Code11` (1099511627776). All are opt-in: selected only
  by name, in no group, not even `all`. Selections without them run no extra
  work. See [the format notes](docs/FORMATS.md#format-matrix).
- GS1 Composite (`GS1Composite`, bit 17592186044416, opt-in): an EAN/UPC,
  DataBar, DataBar Expanded or GS1-128 symbol with its CC-A, CC-B or CC-C
  component is reported once, as the combined GS1 element string of both parts
  (ISO/IEC 24723), with `composite` naming the linear symbol's format and
  where its element string ends. A DataBar or GS1-128 symbol takes a component
  only when its linkage flag is set. Selecting it also reads the linear
  symbol's format. See [the format notes](docs/FORMATS.md#gs1-composite).
- Experimental content kinds `Leitcode`, `Identcode`, `UPUS10`, `DPD`,
  `UPNQR` and `Mailmark2D`. Barcode content now also uses the barcode's format:
  14 ITF digits are a GTIN-14 (`GS1`) when the GS1 check digit holds, else a
  Deutsche Post `Leitcode`. C adds `tapirscan_parse_barcode_content`; the other
  bindings use it in their barcode overloads. Variants such as ITF-14, SSCC-18
  and LOGMARS stay settings of their symbology, not formats; see
  [the content notes](docs/CONTENT.md#variants-of-a-symbology).

### Reading

- QR codes: more large symbols on paper that is not quite flat, more symbols
  seen at a steep angle, more symbols beside an already read one and on sheets
  of several codes, and more large symbols in frames up to Full HD. High and
  Very High also try one more threshold on frames with finder patterns, which
  mostly helps synthetic codes with cropped quiet zones. Medium retries large
  symbols whose data did not decode. The sheet cases cost High more time on large frames it already reads fully.
- Data Matrix: more small symbols in busy frames and more symbols in frames
  where nothing was read, from Medium up, and High no longer misses frames
  that Medium reads. Frames without a code cost Medium a little more time, large unread frames most. High and Very High list a few more
  undecoded Data Matrix candidates.
- Medium reads more of what High reads: PDF417 symbols the row reader cannot
  finish (large label photos take longer where this applies), and
  Micro QR symbols in frames where nothing was read, which adds a little time to such frames. MaxiCode and Micro QR symbols that are found but not
  read get a crop retry.
- Sheets of many small linear symbols: when a frame above 1536 pixels already
  read at least six distinct values, Medium, High and Very High scan it again in
  overlapping tiles with the selected non-retail linear formats, which reads more symbols and takes longer on such sheets.
- Very small EAN-13 and UPC-A symbols (about one pixel per module): Medium
  rescans unread boxes from enlarged crops.
- Low reads more Data Matrix, QR and blurred, oversampled or faint EAN/UPC
  symbols. Medium also retries Micro QR evidence, loses fewer linear reads when
  more formats are selected, and reads more UPC-E.
- Code 128: FNC3 sets reader initialization (`readerInitialization` true) and
  is not part of the text; FNC2 is dropped from the text.
- MSI Plessey (opt-in) tolerates more bar spread from print gain at about 3
  pixels per module, which Belgian pharmacy CNK labels need. Low no longer
  returns the same MSI symbol twice.

### Speed and reliability

- Faster Low and Medium, most for QR-only scans, large retail photos and selections with several 2D formats. Low retail scans take as long as before.
- Browser scanners recover instead of failing for good: a WASM engine failure
  (out of memory, stack overflow) fails that one scan and the next scan starts a
  fresh engine, also in the core `Scanner`; a worker that reports an error after
  loading is replaced on the next scan. `CameraScanner` skips a failed frame and
  stops only when the scanner is disposed or after three failures in a row.
- Faster first frames and video hand-over in the browser: an idle scanner warms
  up once loaded in Low and Medium, so its first camera frame takes much less time; `<video>` and `VideoFrame` inputs reach the worker as `VideoFrame`s, which is faster. Results are unchanged.
- `CameraScanner` pauses scanning while the video is paused in Safari too, and a
  custom worker file that imports the worker module with a top-level `await` no
  longer leaves the scanner waiting forever.
- The Vite development server setup note and the worker start error cover Vite 5
  too: it needs the same `optimizeDeps` line.

### Fixed

- JavaScript: an error thrown while the browser worker reads image rows is
  passed on unchanged instead of being reported as a scanner engine failure.
- Far fewer false EAN-8 and UPC-E reads on postal barcodes, in every selection
  that includes retail formats: reads of about one pixel per module are dropped
  when the bars change along their own height. A very small share of real reads
  of that size is lost.
- Retail polygons keep the scan line's axis only within four degrees of the
  bars, and DataBar Expanded joins stacked rows only when they lie under the
  rows above, so rotated reads no longer report tilted or trapezoid outlines.
- A linear read's outline is no longer turned away from the bars when their
  spacing happens to match the samples that estimate its angle.
- Far fewer wrong `DataBar` values from stacked DataBar Expanded and stacked
  DataBar symbols: a `DataBar` half is only accepted when its characters have the
  module width of its finder, and a stacked half seen on only two rows only
  joins one whose module widths change alike.
- No more garbled `DataBarExpanded` values from turned or scaled stacked symbols: rows are joined only when each is read in the direction a
  stacked symbol prints it.
- `DataBarExpanded` symbols with a further element after a letter field, such
  as company or logistics data (AI 90–99, 240, 8005), are read instead of
  being dropped.
- No more wrong `DataBar` values from mirrored stacked DataBar halves on dense sheets: a mirrored pair is only taken when no upright pair is found.
- Stacked DataBar, stacked DataBar Expanded and their GS1 Composites read far
  more often when the image is turned or sheared a few degrees, in every mode,
  and their outlines follow the bars instead of an axis-aligned box.

## 1.5.0

Native consumers need no rebuild: ABI 7 is unchanged. `1D` and `all` also read
GS1 DataBar Limited, and `2D` and `all` also read Micro QR. Swift calls in `async` code need
`await`, Rust code that builds or fully destructures result structs needs a
small change, Java record patterns of `Barcode` need the new component, and
exhaustive switches over formats and content kinds need the new members. Apps
that switch on `content.kind` can see new kinds. Reads,
geometry and timing can differ from 1.4.0. See the
[migration notes](docs/API_MIGRATION.md#upgrading-from-140).

### New

- Dart and Flutter package (preview) on pub.dev, over the C library through
  `dart:ffi`. Its build hook downloads a prebuilt library for 64-bit Android,
  iOS, macOS, Linux and Windows, or builds from source in a checkout; it is tested on macOS arm64, Linux x86_64 and
  an Android arm64 emulator. `scan` runs on a background isolate. See its
  [README](bindings/flutter/README.md).
- Prebuilt native libraries on each GitHub release: a zip per platform with the
  library, the C and C++ headers and a CMake package, the Android AAR and the
  Swift XCFramework, so C, C++, Java, Swift and Android apps need no Rust.
- GS1 DataBar Limited (`DataBarLimited`, in `1D` and `all`) and Micro QR M1–M4
  (`MicroQRCode`, in `2D` and `all`). Selecting `QRCode` alone reads no Micro
  QR.
- Opt-in formats, read only when selected by name: Extended (full-ASCII) Code 39
  (`Code39Extended`), IATA 2 of 5 (`IATA25`), Matrix 2 of 5 (`Matrix25`),
  Industrial (Standard) 2 of 5 (`Industrial25`) and Laetus Pharmacode
  (`Pharmacode`). No preset, `all` included, selects them.
- Codabar barcodes report their start and stop characters, such as `"AB"`, in the
  new optional result field `codabarStartStop` (`codabar_start_stop` in Python,
  Rust, C and C++); `text` still omits them. C reads it with the new
  `TAPIRSCAN_FIELD_CODABAR_START_STOP`; header, bindings and library must come
  from the same release.
- Structured content: new kind `ISBN` for 978 and 979 EAN-13 digits (not
  979-0 ISMN) and written forms such as `ISBN 978-…`, `ISBN-10: …` and
  `urn:isbn:`, with the fields `isbn13` and `isbn10`. More payloads have
  content: `www.` addresses and
  `URLTO:`/`MEBKM:` bookmarks (`URL`, with a `title`), bare e-mail addresses and
  `SMTP:` (`Email`), `mms:` links (`SMS`, which now keeps a `subject`) and
  `BIZCARD:` contacts. Leading whitespace no longer hides a prefix. `http(s)`
  URLs need a host and no whitespace, `SMTP:` needs a valid address, an empty
  `TEL:` has no content, and an ISBN label that names the length needs that
  many digits.
- Swift: `scan` and `inspect` for pixel arrays and `CGImage` have `async`
  overloads that run on a detached task. In async code Swift selects them, so
  existing calls there need `await`.
- Rust: the result structs `Barcode`, `ScanResult`, `InspectionResult`,
  `StructuredAppend`, `UndecodedRegion`, `Diagnostics`, `Content` and `Field`
  are `#[non_exhaustive]`, so later fields are not breaking changes. Get them by
  scanning, deserializing or `parse_content`.
- JavaScript: `tapirscan/browser/low`, `/medium`, `/high` and `/very-high` emit
  one mode's WASM into application builds instead of all eight files.
- JavaScript: `tapirscan/support` exports `browserSupported()` and
  `wasmSupported()`, which report whether a runtime can scan; the module imports
  nothing else. Scanners created where WebAssembly SIMD (or a browser's module
  workers, `OffscreenCanvas` or `createImageBitmap`) is missing download nothing and reject with the
  `ScannerError` code `"unsupported"`.
- JavaScript: the browser `worker` option starts the scanner's worker from
  application code, with the new `tapirscan/browser/<mode>/worker` modules, so
  Angular production builds can bundle it.
- JavaScript: `tapirscan/camera` (preview) adds `CameraScanner`, an optional
  camera loop for any browser scanner, with `scanInterval`, a scan `region`, the
  torch and camera choice. `onDetect` fires once per appearance of a barcode,
  after `confirmations` consecutive reads. Pausing the `<video>` pauses
  scanning. Without `onError`, failures go to `reportError`. `start()` waits for
  a camera request of an earlier call that is still pending.

### Scanner behavior

Read comparisons below describe the development evaluation sets. They do not
guarantee that every symbol of these kinds is read on an arbitrary image. See the
[evaluation protocol](docs/BENCHMARKS.md).

- EAN-2 and EAN-5 supplements (`eanAddOnPolicy` `read` and `require`): other
  formats read exactly as with `ignore` (before, `read` lost Code 128, Code 93,
  Code 39, Codabar and ITF reads and took longer). Supplements are read next to
  more blurred, low-resolution and perspective-distorted EAN/UPC symbols, and
  reported only when two independent reads agree.
- Read small, densely packed QR codes, such as label sheets with dozens of
  symbols, in every mode; High and Very High read more QR codes in shaded or
  blurred photos.
- Medium, High and Very High read a second QR code beside one already read
  whose small finder pattern the first pass missed, as in 4K video frames.
- Read small QR codes over a wider range of sizes and rotations, also in frames
  resampled to another aspect (a 4:3 camera image stretched to 16:9) or seen at
  an angle.
- Read sheets with more than two dozen Data Matrix, Aztec or linear symbols
  (EAN/UPC, Code 128, Code 39, Code 93, ITF, Codabar, DataBar) per frame, in
  every mode. Frames without such sheets scan as fast as before.
- Read single small Aztec symbols at more rotations, and large full-range Aztec
  symbols that are slightly turned or warped. High and Very High read Data
  Matrix symbols squashed to 0.6 of their width, and more EAN-13 symbols on
  label sheets.
- Fewer wrong Code 39 characters in blurred symbols at about one pixel per
  module.
- ITF reads need one narrow/wide model across the symbol, and yield to Code 39
  where the same bars form better-fitting Code 39 characters, so Code 39, Code 32
  and PZN symbols cut by a crop or the image edge are no longer read as ITF.
- Read Code 39 and Codabar symbols with one or two data characters (they need
  full ten-module quiet zones), Code 93 and Code 128 symbols with ink spread,
  and Code 93 with three-module quiet zones or perspective-scaled stop
  characters.

### Fixed

- JavaScript: creating a browser `Scanner` without `wasmBaseUrl` no longer
  throws in Deno without `--location`.

### Performance

- Low and Medium scan as fast as 1.4.0, and frames with QR codes up to about 4%
  slower. High and Very High take about 6–11% longer when QR Code or Data Matrix
  is selected and are unchanged with only linear formats. These are WebAssembly timings in
  Chrome on the development evaluation sets; other images, devices and format
  selections can differ.
- Micro QR in `2D` and `all` makes Low and Medium about 3–5% slower on QR
  images with those selections.

### Packaging

- Python: wheel builds, including from a `TAPIRSCAN_NATIVE_DIR`, need the
  `native-build.json` that `scripts/build_native.py` writes beside the library,
  and fail if the library was built from other sources.
- Concurrent native and WASM builds of one checkout wait for each other.

### Docs

- Browser deployment, camera recipes, and migration guides from ZXing, ZBar,
  Quagga, html5-qrcode and flutter_zxing.

## 1.4.0

Native consumers must rebuild for ABI 7; existing C, C++, Java, Python and
JavaScript calls keep working. Rust code that builds `ScannerOptions` with every
field or matches `Format` exhaustively needs a small change. Reads,
geometry and timing can differ from 1.3.0. See the
[migration notes](docs/API_MIGRATION.md#upgrading-from-130).

### New

- Swift package (iOS 15+, macOS 12+) and Android AAR (API 24+, arm64-v8a and
  x86_64), built from source with `scripts/build_apple.py` and
  `scripts/build_android.py`. Both scan camera frames in place: bi-planar YUV
  `CVPixelBuffer`s on Apple platforms, CameraX Y planes on Android.
- Structured content in every binding: GS1 element strings and Digital Link,
  URLs, email, phone, SMS, geo, Wi-Fi, contacts, calendar events, Swiss
  QR-bills, EPC payments, HIBC, VINs and AAMVA driver's licenses. Every binding
  except JavaScript adds `parse_content`; JavaScript, Python, Rust and Swift
  barcodes also carry `content`. Every JSON form of a barcode (Rust serde, the C scan JSON, Python
  `as_dict()`, JavaScript) includes `content`. Swiss
  QR-bill, EPC, HIBC, VIN and AAMVA parsing is experimental. See
  [structured content](docs/CONTENT.md).
- Opt-in formats `Code32` and `PZN` (pharmacy numbers in Code 39) and
  `MSIPlessey` (with a mod-10 check digit). No preset, `all` included, selects
  them; C adds `TAPIRSCAN_FORMATS_OPT_IN`. See
  [format coverage](docs/FORMATS.md#pharmacy-numbers-in-code-39-code32-pzn).
- PDF417 reads Macro PDF417 control blocks (reported as structured append),
  ECI 925 and 926.
- Images up to 256 megapixels and 65,535 pixels per side (was 32 megapixels).
  Images above 32 megapixels are scanned as an area-averaged grayscale copy, with
  results in the supplied image's coordinates.
- Python: `tapirscan.scan_many(images, ...)` scans a batch on worker threads and
  returns results in input order.
- Browser: `scan(pixels, { transfer: true })` hands the pixel buffer to the worker
  instead of copying it; the buffer is detached.
- Rust: `Format` and `ContentKind` are `#[non_exhaustive]`, and `Format::ALL` is
  a slice, so later formats and kinds are not breaking changes.
- Rust: `Image::try_from(&dynamic_image)` borrows an 8-bit `image::DynamicImage`
  without copying, and `Format` implements `Display` with the names used by every
  binding (`EAN13`, `QRCode`).

### Scanner behavior

Read comparisons below describe the development evaluation sets. They do not
guarantee that a higher effort mode reads every symbol a lower mode can read on
an arbitrary image. See the [evaluation protocol](docs/BENCHMARKS.md).

- **Linear formats** read nearly the same whatever else is selected, follow rotated
  and warped bars from Medium up, and find small Code 128 fields on large label
  photos and sheets far more often. ITF tolerates ink spread. Codabar and
  Code 93 selections without retail formats read at least what Low reads from
  Medium up. High and Very High read at least what Medium reads on Code 128,
  Code 39 and ITF, including small fields on large label sheets. From Medium up,
  boxes where a symbol was seen but not read get the extra work Low spends there,
  and selections with retail and other linear formats read rotated UPC-E that
  only Low read before.
- **Retail:** High and Very High read at least what Medium reads on retail
  photos. Medium reads more labels on large photos with many EAN-13 or UPC-A
  symbols. Low no longer reports a UPC-E or EAN-8 decoded from part of an EAN-13
  or UPC-A it also reads.
- **QR Code** reads more distorted, blurred, shadowed, tiny and large-frame
  symbols. In mixed selections QR runs as its own reader group and reads
  almost like a QR-only scan. Once Low has read two QR symbols, it searches as
  long as Medium for more. Reading EAN add-ons does not change 2D reads; it
  only adds supplement decoding time.
- **Data Matrix** reads more phone photos, industrial marks and foreshortened,
  tiny, blurred and large close-up symbols.
- **PDF417** reads more perspective, blurred and border-clipped symbols. When two
  different payloads decode at the same place, the one needing more corrections
  is dropped.
- **Aztec** reads small symbols from Medium up.
- **MaxiCode:** High and Very High retry large unread frames on reduced copies,
  as Medium does.
- **Textures:** the tested striped, checkered, ringed and noisy backgrounds no
  longer produce false linear reads, and the QR, Aztec and MaxiCode finders bound their
  work on such textures instead of taking seconds per frame. A frame whose finder
  budget binds is reported as unfinished.

### Performance

- Native builds (C, C++, Java, Python, Rust, Swift, Android) run a scan's 1D
  formats and enabled 2D readers on separate threads. Threaded and sequential
  results matched in the development comparisons. See the
  [input and threading guidance](docs/PERFORMANCE.md).
  The scanner option `parallel` turns this off per scanner, and
  `TAPIRSCAN_THREADS=1` for the process. In C, the new
  `tapirscan_scanner_options.parallel` field is zero
  (`TAPIRSCAN_PARALLEL_DEFAULT`) when an initializer leaves it out. Rust
  `ScannerOptions` literals need `..ScannerOptions::default()`. Python's `scan_many` defaults to
  `parallel=False`, since its worker threads already keep the cores busy.
- WebAssembly stays single-threaded.
- x86-64 native libraries target x86-64-v2 (SSE4.2, POPCNT).
  CPUs without x86-64-v2 support can now fail with an
  illegal instruction; see [migration notes](docs/API_MIGRATION.md#upgrading-from-130).
- Faster QR, Aztec, Data Matrix and PDF417 search and retail localization, with
  unchanged results in the paired development comparisons for those optimizations.
- High and Very High run more recoveries and can take noticeably longer on frames
  they leave unread, especially with `all` formats.
- When QR shares the scan with other formats, High and Very High run the
  foreground-threshold and equalized/inverted QR recoveries on frames above
  262,144 pixels only where a QR candidate stayed unread. This saves recovery
  work but can miss symbols that leave no candidate; see the
  [development comparison](https://github.com/kleinicke/tapirscan/commit/a20fae3).
- QR-only scans in High and Very High were slower than in 1.3.0 on the
  [tested retail photos without QR codes](https://github.com/kleinicke/tapirscan/commit/107c3b8).
- Cheaper inputs: Python converts BGR, float and tensor inputs faster (CUDA
  tensors on the GPU) and scans immutable `bytes` in place; Python and Java reuse
  one pixel buffer per scanner; browsers copy `ImageData` as bytes and decode
  large `Blob`s in bands; WebAssembly streams images above 32 megapixels into a
  reduced copy, and scanners created from loaded WASM reuse its compiled module.

### Fixed

- An integer overflow in the WebAssembly QR retry on very large images.

### Docs

- [Fast end-to-end scanning](docs/PERFORMANCE.md): input paths, copy costs and
  threading guidance, linked from every binding guide.

## 1.3.0

**Breaking API changes in every binding.** `scan` returns decoded values and
their locations; `inspect` returns the detailed report. Native consumers must
rebuild for ABI 6. See the [migration guide](docs/API_MIGRATION.md).

### Application API

- `scan` returns `values`, `barcodes` (text, format, polygon and rectangle) and
  `best`. `inspect` adds timing, unread regions and diagnostics, replacing the
  `debug` option. The `unfinished` result flag is removed; it was set on nearly
  every scan and gave no useful signal.
- The extended-budget scan option is removed: it did not change results in
  Medium, High or Very High.
- Supplement policies are lowercase like the modes: `"ignore"`, `"read"` and
  `"require"`.
- Per-call formats override the scanner's formats in every binding. Rectangles
  are integers in every binding. Python and JavaScript errors share the same
  `code` names.
- The free `best()` function and direct iteration, indexing and `len` on Python
  and Rust results are removed; use `result.best` and `result.barcodes`.
- JavaScript adds `tapirscan/browser`: scan files, images, video frames, canvases
  and bitmaps in a bundled worker. Construction is synchronous, scans return
  promises, and server rendering is supported. Next.js and Vite production builds
  bundle the worker and WASM; Vite 6/7 development servers need one
  [configuration line](bindings/javascript/README.md#browser-apps-react-and-svelte).
- C, C++ and Java share the scanner, options and result model of the other
  bindings. One native library contains all four effort modes. ABI 6 provides
  caller-owned error details, typed access and on-demand JSON. C scanner options
  have an explicit initializer; C++ rejects temporary image buffers.
- Rust mode features only add modes: all four are default features, and
  smaller builds disable the defaults and list their modes.
- Data Matrix, PDF417, Aztec and MaxiCode report `reader_initialization` as
  false when the symbol has no reader-initialization flag; other formats leave it
  unavailable.
- Java accepts `MemorySegment` pixels without copying. Python wheels bundle the
  native library. Rust barcodes implement serde `Serialize`. JavaScript and
  Python expose typed format identifiers.
- JavaScript adds experimental Turbo presets `2`, `4`, `8` and `16` for faster
  1D scanning, including Retail, in both the core and the browser entry. They may change in minor releases; see
  Turbo presets.

### Scanner behavior

- Linear barcodes are localized by bar-segment voting, and areas grown along the
  bars merge duplicate reads of one label; separate labels with equal values stay
  separate.
- New recovery passes target low contrast, camera shake, defocus and small print
  on retail labels. High and Very High read EAN-8 and UPC-E in the retail scan;
  Very High adds subpixel recovery for small EAN-13 symbols.
- QR Code and Aztec add recovery passes for difficult symbols.
- On the maintainer's development image sets these changes found more barcodes
  with fewer duplicates; they are not a published benchmark.
- Reads, geometry, ordering and latency can differ from 1.2.2. Higher effort
  does not guarantee more reads on every image.

### Known issues

- A linear barcode decoded along a slightly diagonal scanline can get an outline
  tilted by a few degrees, extending a few pixels past the bars at two corners.
  Decoded values are unaffected.

### Packaging

- All implemented linear and 2D formats are supported, with documented
  [variant limitations](docs/FORMATS.md).
- Packages include the complete MIT and Apache 2.0 license texts, correcting the
  license files in the 1.2.2 artifacts.

## 1.2.2 — 2026-09-25

- Public `low` now uses the original Turbo policy across all bindings; higher
  effort modes remain available. Low prioritizes speed and can miss difficult
  symbols; Medium remains the default API mode. The previous Low is
  TS-Low Classic in the demo. Experimental Turbo tiers remain demo-only.
- Demo cards pause without disappearing; More scanners controls visibility.
  Basic ZXing and ZXing-JS readers are separate optional comparisons.

- Speed up Medium, High and Very High recovery crops with pixel-identical integer interpolation and cached rows; retain existing APIs and scan behavior.

- Recover fuller barcode display outlines with bounded profile agreement when strict bar tracing fails, including high-resolution photos.

- Measure high-resolution linear barcode extents with adaptive cross-section spacing and outer-edge priority under the existing sample budget.

- Measure full visible linear-bar extents and reconcile competing interpretations through connected source-bar footprints.

- Reconcile crossing linear reads through distributed source-bar ownership while preserving earlier duplicate proofs.
- Suppress weak ITF interpretations when supported retail reads demonstrably occupy the same bars.

- Follow changing bar widths when consolidating folded linear observations.
- Reuse well-resolved EAN8/UPC-E coverage before enlarged detail rescans, while
  retaining recovery for small or weakly supported symbols.

- Recover additional strongly sheared retail labels with bounded sparse envelope fits.
- Consolidate more warped linear observations using continuous ink and paper evidence,
  while preserving separate equal-value labels and existing work limits.
- Specialize exact RGB/RGBA luminance conversion and borrow packed grayscale inputs
  for additional format readers.

- Preserve unchanged generated package and adapter inputs during refresh; serialize
  supported package builds and provide experimental WASM assets outside release identities.
- Clarify candidate scanning, mode budgets and frame reconciliation; reuse retail
  conversion storage and remove fixed sampling-list heap allocations.
- Support Chromium comparisons and retained public outputs for labeled experiments.

- Make release WASM identities independent of checkout paths.
- Maintain production algorithms directly in `core/src` with explicit effort-mode
  features; originally preserve recipes under `historical/` (subsequently moved
  to the experiment archive).
- Separate profile sampling, decoding, observation association, retry planning and
  physical identity/conflict resolution into concrete stages.
- Assemble native results on typed data, including supplements, ordering and unread
  regions. JSON serialization is limited to outputs and optional diagnostics.

## 1.2.1 — 2026-09-19

- Enable retail formats (EAN13, UPCA, EAN8 and UPCE) by default across all public
  bindings. Explicit EAN13 selection retains its existing reader path.
- Keep Medium effort and ignored supplements as defaults; native ABI 4 is unchanged.

## 1.2.0 — 2026-09-17

**Breaking changes:** this early-library minor release intentionally changes the
application APIs. Existing callers should follow the migration guide below.

- Mark all retail formats (EAN13, UPCA, EAN8 and UPCE) as supported. Formats
  outside the retail group remain experimental.
- Unify JavaScript, Python and standalone Rust around scan results with decoded
  instances, undecoded proposal geometry and truthful work-limit status.
- Replace finish-candidates booleans with a format-independent extended-budget flag
  while retaining the concise `best` selection helper. Align Rust metadata absence and bounds.
- Medium shares primary EAN/UPC profile evidence when EAN8 or UPCE is enabled,
  with bounded short-code recovery. EAN8-only uses the same recovery as retail
  selection. EAN13-only and opt-in supplement policies retain their reader paths.
- See [migration](docs/API_MIGRATION.md) for intentional breaking changes. Native
  ABI 4 is unchanged; shared retail recipes have new immutable tags.
- Rust supports `scan(image)` with defaults and `scan_with_options(image, options)`
  for explicit settings. `best` remains the selection helper across bindings.

## 1.1.0 — 2026-09-17

- Standalone Rust crate with one-shot scanning, reusable scanners, all four runtime
  modes, borrowed raw/image buffers and owned typed results. Packaging reproduces
  pinned engines with no local path dependencies; default EAN-13 results avoid a
  JSON round trip. Cross-language parity covers metadata and undecoded evidence.

- Optional per-scan `finish_candidates` / `finishCandidates` lets selected
  EAN13/UPC-A candidates continue beyond shared frame budgets. Default scanning
  stays bounded; per-candidate effort and other limits still apply.
- Retail decoding shares grayscale/template work and coverage calculations.
  Source-pixel evidence consolidates duplicate linear observations while preserving
  separate products and different supplements.
- The demo supports candidate continuation alongside camera, comparison and
  ground-truth label controls.

- One-shot `scan()` and reusable scanners return all decoded instances with
  immutable results, source-image geometry, support, timing and work-limit status.
- Python accepts Pillow images, NumPy arrays, PyTorch tensors and explicit pixel
  buffers. Float ranges and layouts are explicit; optional BGR input supports OpenCV.
- Format identifiers and presets select EAN/UPC, linear and matrix readers.
  Additional readers are experimental; effort modes control EAN13/UPCA, Common1D
  and QR Code search.
- QR High adds threshold/sharpen recovery; Very High adds bounded curved-grid
  recovery. Common1D improves low-contrast and scanline decoding; strong mixed-format
  reads can avoid redundant deep EAN retries. QR-only packed RGBA uses direct WASM upload.
- Strict Clippy checks cover the base core, selected mode recipes, additional readers
  and native bindings in routine validation.
- Optional `Ignore`, `Read` and `Require` policies control EAN/UPC supplements.
  Supplement text is separate; polygons describe the main barcode.
- Results expose available payload bytes, GS1 and structured-append metadata.
  `.best` selects the highest numeric support, not cross-format confidence.
- Python `as_dict()` provides JSON-compatible public results. Optional diagnostics
  expose typed undecoded regions and reader-specific search evidence.
- JavaScript supports configurable WASM loading, immutable scanner configuration,
  synchronous reusable scans, and browser worker/camera examples.
- Native consumers use ABI 4, with version checks and descriptive errors.
- CI validates supplement association and geometry with a pinned test encoder,
  alongside cross-language and installation checks.

See the [Python](bindings/python/README.md), [JavaScript](bindings/javascript/README.md)
and [native binding](docs/NATIVE_BINDINGS.md) guides for the current API. Publication
steps are in [the release checklist](docs/RELEASING.md).
