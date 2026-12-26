# API migration

## Upgrading from 1.8.1

The scanner's native ABI is unchanged.

- Barcodes gain the optional `symbologyIdentifier` (`symbology_identifier`), and C the
  copy field `TAPIRSCAN_FIELD_SYMBOLOGY_IDENTIFIER`. Java constructor calls and record patterns
  of `Barcode` need the new last component.
- High and Very High are one mode, named High. The name `very-high` is gone in every
  language; write `high`.
- `parallel` is on or off, and on by default (JavaScript has no such option). The environment variable
  `TAPIRSCAN_THREADS` no longer changes the default: servers that set it to `0` or `1`
  switch `parallel` off when they create a scanner.
- JavaScript: one scanner WASM file, `scan.wasm`, has every mode and format.
  The import names of single modes, such as `tapirscan/browser/low` and
  `tapirscan/wasm/low.wasm`, still work and load that file: 3.2 MB (1.2 MB with
  gzip), where Low had 2.7 MB, Medium 3.3 MB and High 3.4 MB. If you copy files to
  your own server, copy `scan.wasm` in place of the old files; in `dist/`, `browser.js` and
  `browser-worker.js` replace `browser-very-high.js` and the workers of single
  modes. Apps that read only EAN and UPC codes load less than before with the new
  `tapirscan/browser/retail`: 0.9 MB (0.33 MB with gzip). `loadWasm` gets the URL of `scan.wasm`
  in every mode, so change loaders and caches that look for the old names.
- JavaScript: the experimental Turbo presets are gone. Use `mode: "low"`.
- The preview `ScanSession` is only in JavaScript, where nothing changes. In the other
  languages, keep the format and text of each accepted barcode in a set, or in a map
  to its quantity.
- The group `all` now has 40 formats instead of 18, among them the postal codes and rare formats
  without a check. **What was `all` is `extended`**, so write that to read the same formats as
  before. `common1D` is gone: use `["retail", "Code128", "Code39", "ITF"]`, or the same four with
  `|` or in a set in the other languages. The [table](FORMATS.md#format-matrix) has every group.
- Writer: rebuild a self-built writer library or WASM (writer ABI 12). For MaxiCode, `primary` with
  mode 4, 5 or 6 is an error, and `text` contains the address.
- MCP server: use `high` for the mode `very-high` and `retail,Code128,Code39,ITF` for the formats
  `common1D`. `save_to` must end in `.svg` or `.png`, which decides what is written.
- [Some codes give another result](#results-that-change), and [Python](#python),
  [JavaScript](#javascript) and the [other languages](#rust-c-c-java-android-swift-and-dart)
  rename or remove a few things.

The [release notes](../CHANGELOG.md#200) have the details.

### Results that change

- `MSIPlessey` also returns codes whose last digit is no valid check digit, from one digit on. If your
  labels have a check digit, check it yourself.
- ITF codes of two digits are read, too. If your codes have a fixed length, check it.
- QR Codes, Aztec Codes and DotCodes with FNC1 in second position are no longer marked as GS1, and the
  text of such a QR Code starts with its application indicator.
- The sequence id of a Macro PDF417 code, `id` of the structured append, has new values:
  `027` where it was `A`. If you store ids, don't compare old with new ones.
- With `Code39` and `Code39Extended` selected, a health industry label (HIBC) is a `Code39` with the
  text `+A123…`. It was a `Code39Extended` with the text `a123…`.
- `rect` no longer starts below 0 when a corner lies outside the image.
- Python and the MCP server: transparent parts of a Pillow image or file count as white. A light code
  on transparent ground is no longer read, so lay it on a dark ground first. The alpha channel of an
  array is ignored, as before.

### Python

Programs that use `scan`, `result.values` and `result.barcodes` run unchanged. The other
old names are gone. The error for a missing attribute, such as `result.best` or
`tapirscan.inspect`, names the new one. Python 3.10 is still supported.

| In 1.8.1                                                                       | Now                                                                                                           |
| ------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------- |
| `result.best`                                                                  | `result[0] if result else None`; the barcodes are sorted by `support`                                         |
| `for barcode in result.barcodes`                                               | `for barcode in result` also works, as do `len(result)` and `result[0]`                                       |
| A result is always true                                                        | `if result:` is false when nothing was read                                                                   |
| `result.image` of `inspect`                                                    | `result.image_size`, also of `scan`                                                                           |
| `result.as_dict()`: `best`, `image`                                            | `barcodes[0]` of the dictionary, if there is one; `image_size`                                                |
| `tapirscan.inspect(image, mode=...)`                                           | `Scanner(mode).inspect(image)`                                                                                |
| `result.diagnostics.to_raw_dict()`                                             | `result.diagnostics`, a plain dict; its typed fields are gone                                                 |
| `region.format == "Unknown"`                                                   | `region.format is None`                                                                                       |
| `scan(image, stop_after_first=True)`                                           | `scan_first(image)`, which returns a `Barcode` or None; also `Scanner.scan_first`                             |
| `inspect(..., stop_after_first=True)`, `scan_many(..., stop_after_first=True)` | Removed                                                                                                       |
| `scan_many(images)` returns a list of results                                  | It yields pairs, each when it is due: `for image, result in scan_many(images)`                                |
| `scan_many(..., parallel=True)`                                                | Removed; set the number of threads with `workers`                                                             |
| `parallel=None`                                                                | `parallel=True`, the default                                                                                  |
| `layout="auto"`, `"CHW"`                                                       | Delete it; the shape decides, and one that fits both, such as (3, 640, 3), is read as height, width, channels |
| `value_range="auto"`, `"0_255"`, `"0_1"`                                       | Delete `"auto"`; `value_range=(0, 255)`, `(0, 1)`                                                             |
| `retail_formats`, `common_formats`, `linear_formats`, `matrix_formats`         | `FORMAT_GROUPS["retail"]`, `["common"]`, `["1D"]`, `["2D"]`; or the name of the group in `formats`            |
| `common_linear_formats`, `formats="common1D"`                                  | `formats=["retail", "Code128", "Code39", "ITF"]`                                                              |
| `Format` (type)                                                                | `FormatName`; the type of `barcode.format` is `BarcodeFormat`                                                 |
| `for field in content`, `field.name`, `field.value`                            | `for name, value in content.fields`; iterating over `content` gives the names, as with a dict                 |
| `Barcode(text, polygon, format)`                                               | `Barcode(text, format, polygon=polygon)`                                                                      |
| `ScanResult(barcodes)`                                                         | `ScanResult(barcodes, image_size)`                                                                            |
| `InspectionResult(barcodes, mode, elapsed_ms, undecoded, image, diagnostics)`  | `InspectionResult(barcodes, image_size, mode, elapsed_ms, undecoded, diagnostics)`                            |
| `ScanSession` and `ScanEntry`                                                  | Keep a `set` or `collections.Counter` of `(barcode.format, barcode.text)`                                     |
| `library_dir=...`, `TAPIRSCAN_LIBRARY_DIR`, `write.library_path`               | Removed; the package uses the library that it was installed with                                              |
| `ScannerError` for pixels that can't be scanned                                | `ImageError`, a `ValueError`                                                                                  |
| `ScannerError.code`                                                            | `ScannerError.status`                                                                                         |
| An `OSError` or `RuntimeError` for a missing or unsuitable native library      | `ImportError`                                                                                                 |
| `mode="very-high"`                                                             | `mode="high"`                                                                                                 |
| `barcode.gs1 is None`, `barcode.reader_initialization is None`                 | Never; both are plain booleans, false where the format has no such mark                                       |
| `ContentField`, `Diagnostics`, `Layout`, `ValueRange` (types)                  | Removed                                                                                                       |
| `from tapirscan.results import ...`, `.formats`, `.content`, `.inputs`         | `from tapirscan import ...`                                                                                   |
| `write.VerifyOptions` (type)                                                   | `write.RenderOptions`                                                                                         |
| `WrittenImage.save("code.jpg")` wrote a PNG                                    | It raises a `ValueError`; use `flatten().to_pil().convert("RGB").save("code.jpg")`                            |
| `write.image(...)` with a color, a logo or a transparent background was gray   | It is RGBA; `channels=1` makes it gray                                                                        |
| `write.encode(..., gs1=True).text` had brackets                                | `printed` has them for bar codes such as GS1-128. For 2D codes it is empty: keep the text that you passed in  |
| `Logo(64, 64, rgba)`, `Logo.from_image(...)`, `logo={"width": 64, ...}`        | `logo="logo.png"` or `Logo("logo.png", size=0.25)`, with any picture that `scan` takes                        |
| `from tapirscan.write import scene, Code`, and the other names for test scenes | `from tapirscan.write.scenes import scene, Code`                                                              |
| `Code("QRCode", "x", (320, 240))`                                              | `Code("QRCode", "x", at=(320, 240))`                                                                          |
| `seed="123"` in a scene                                                        | `seed=123`                                                                                                    |
| `pip install tapirscan[pillow]`                                                | `pip install tapirscan`, which installs Pillow                                                                |

`scan` now opens files itself. If you replace `Image.open(path)` by the path, photos are
turned upright as their EXIF orientation says, and positions refer to the upright image;
a Pillow image is still scanned as it is.

### JavaScript

TypeScript reports most old names, but not the error codes, `gs1 === undefined` and fields of
`diagnostics`. Plain JavaScript reports none, so also search your code for `inspection.image` and
`"Unknown"`: they give `undefined`, or never match.

| In 1.8.1                                                                      | Now                                                                                                          |
| ----------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------ |
| `inspection.image`                                                            | `result.imageSize`, also of `scan`                                                                           |
| `region.format === "Unknown"`                                                 | `region.format === undefined`                                                                                |
| `inspection.diagnostics.regions.searchWindows`                                | Removed, with the search that it described                                                                   |
| `inspection.diagnostics.regions.undecoded`                                    | `inspection.undecoded`                                                                                       |
| `inspection.diagnostics.regions.proposals`                                    | `inspection.diagnostics.localization?.proposals`                                                             |
| `retailFormats`, `commonFormats`, `linearFormats`, `matrixFormats`            | `formatGroups.retail`, `.common`, `["1D"]`, `["2D"]`; or the name of the group in `formats`                  |
| `commonLinearFormats`, `formats: "common1D"`                                  | `formats: ["retail", "Code128", "Code39", "ITF"]`                                                            |
| `mode: "very-high"`                                                           | `mode: "high"`                                                                                               |
| `tapirscan/browser/very-high`, `tapirscan/wasm/very-high.wasm`                | `tapirscan/browser/high`, `tapirscan/wasm/scan.wasm`                                                         |
| `Image`, `RegionEvidence` (types)                                             | `PixelImage`; `RegionEvidence` is gone                                                                       |
| The error codes `"abi_mode"`, `"abi_turbo"`                                   | `"abi_version"` for every WASM file of another version                                                       |
| `barcode.gs1 === undefined`, `barcode.readerInitialization === undefined`     | Never; both are always `true` or `false`                                                                     |
| `experimentalTurbo: 2`                                                        | `mode: "low"`                                                                                                |
| `writer.image(...)` with a color, a logo or a transparent background was gray | It is RGBA; `channels: 1` makes it gray                                                                      |
| `writer.encode(..., { gs1: true }).text` had brackets                         | `printed` has them for bar codes such as GS1-128. For 2D codes it is empty: keep the text that you passed in |

### Rust, C, C++, Java, Android, Swift and Dart

| In 1.8.1                                                                            | Now                                                                                                                              |
| ----------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------- |
| `VeryHigh`, `VERY_HIGH`, `veryHigh`                                                 | `High`, `HIGH`, `high`. A C program that still passes 3 gets the error "unknown scanner mode"                                    |
| `Formats::ALL`, `Format.ALL`, `all()`                                               | `EXTENDED`, `extended()`; `ALL` now has 40 formats                                                                               |
| `LINEAR`, `MATRIX`, `linear()`, `matrix()`                                          | `ONE_D`, `TWO_D`, `one_d()`, `two_d()`, in Swift and Dart `oneD` and `twoD`, in C `_1D` and `_2D`                                |
| `COMMON_1D`, `common_1d()`, `common1D`                                              | Combine `RETAIL` with Code 128, Code 39 and ITF                                                                                  |
| C: `TAPIRSCAN_FORMATS_OPT_IN`                                                       | `TAPIRSCAN_FORMATS_ALL` has these formats, except `CODE32`, `PZN`, `CODE39EXTENDED` and `TELEPEN_NUMERIC`, which you add by name |
| `parallel` left unset or null in C++, Java, Android, Swift and Dart                 | It is a plain boolean, `true` by default. In C, zero still means the default                                                     |
| The type of `gs1` and `reader_initialization` (`readerInitialization`) of a barcode | They are plain booleans, not optional ones. In C they are 0 or 1, never -1, and the JSON of a barcode always has them            |
| Java: the constructors of `Barcode` with fewer arguments                            | Pass all of them                                                                                                                 |
| Rust: the features `mode-low`, `mode-medium`, `mode-high`, `mode-very-high`         | Delete them; every build has all modes                                                                                           |
| Rust: the list `Format::ALL`                                                        | `Format::VALUES`; to scan for every kind of barcode, use the group `Formats::ALL`                                                |
| Rust: a `match` on `Mode` or `EanAddOnPolicy`                                       | Add a `_` arm: later versions can add values                                                                                     |
| Rust: `Error::Engine`                                                               | Removed, as no scan fails for that reason any more. `Error` is `#[non_exhaustive]`: a `match` on it needs a `_` arm              |
| Rust: `image.to_png()`, `png::png(&image)`                                          | `image.to_png(None)`, `png::png(&image, None)`; `Some(300.0)` states the dpi                                                     |
| Rust: `text` of a GS1 `Symbol` had brackets                                         | `printed` has them for bar codes such as GS1-128. For 2D codes it is empty: keep the text that you passed in                     |
| Java: the environment variable `TAPIRSCAN_LIBRARY_DIR`                              | `-Dtapirscan.library=FILE`, or the library search path of the system                                                             |

## Upgrading from 1.7.0

The scanner's native ABI is unchanged.

- Rust: `ScanOptions` has a new `stop_after_first` field. A struct literal needs
  `..ScanOptions::default()`.
- Writer: rebuild a self-built writer library or WASM (writer ABI 11). Rust's
  `RenderOptions` is no longer `Copy`; pass it by reference or clone it.
- Non-ASCII text is written as UTF-8 with an ECI, so those symbols differ from
  before.
- Python: format fields are `BarcodeFormat` members. They still equal their
  names.
- Binary data without an ECI: use `payload_bytes`, not `text`, to get the bytes.

The [release notes](../CHANGELOG.md#180) have the details.

## Upgrading from 1.6.0

The scanner's native ABI is unchanged. Two things can need changes:

- Structured content: code that reads fields of `Leitcode`, `DPD`, `Mailmark2D`,
  `EPCPayment` or `UPNQR` content uses the new names, and the `UPNQR` `amount`
  is now a decimal number with a `currency`.
- Writer: rebuild the writer library or WASM (writer ABI 8) and update scene
  code. `scene()` needs `at` on every code and takes no random keys; call
  `randomScene()` / `random_scene()` first for those.

The [release notes](../CHANGELOG.md#170) list every renamed field and option.

## Upgrading from 1.5.0

Format masks are 64-bit. Native ABI 8 replaces ABI 7: rebuild C, C++, Java,
Python, Swift, Android and Dart consumers against this release's header and
library.

- C: `tapirscan_format`, the `formats` fields of `tapirscan_scanner_options` and
  `tapirscan_scan_options`, and the `format` fields of `tapirscan_barcode` and
  `tapirscan_region` are `uint64_t`; `tapirscan_format_name` takes a `uint64_t`.
- C: every structure except `tapirscan_point` and `tapirscan_error` starts with
  `uint32_t struct_size`, which callers set to `sizeof` the structure, for
  inputs and for result structures alike; zero is rejected. Field orders
  changed, so positional initializers must be rewritten:
  `tapirscan_image image = {sizeof image, channels, length, width, height,
stride, pixels}`, `TAPIRSCAN_SCANNER_OPTIONS_INIT`,
  `TAPIRSCAN_SCAN_OPTIONS_INIT`, and `tapirscan_barcode barcode = {sizeof
barcode}` for outputs. See "Extending the ABI" in `tapirscan.h`.
- C++: `Format` and masks are `std::uint64_t`.
- Java and Android: `Format.bit()` returns `long`.
- Swift: masks are `UInt64`. Dart and Python read and write 64-bit fields.
- Raw WebAssembly: adapter ABI 4 passes masks as two 32-bit halves, in
  `tapirscan_create(mode, formats_low, formats_high, addon)` and
  `tapirscan_scan(handle, flags, formats_low, formats_high)`.
- Rust: `Formats` is built with `TryFrom<u64>` instead of `TryFrom<u32>`, and
  `Format` is `#[repr(u64)]`. Change integer casts to `format as u64`: `as u32`
  still compiles and silently loses the formats at bit 32 and above.
- JavaScript: calls are unchanged and numeric masks stay exact below 2^53. The
  `Format` and `ContentKind` types have new members.

The default format selection is now `common` (retail plus Code128, Code39,
ITF, QR Code and Data Matrix) instead of `retail`, in every binding and in C's
`TAPIRSCAN_SCANNER_OPTIONS_INIT`. A scanner built with default options reads
more formats and takes longer per frame; pass `retail` explicitly to keep the
1.5.0 behavior.

Existing formats keep their bits and groups. Every new format is opt-in and in
no group, so `1D`, `2D` and `all` return the same formats as before: `Telepen`,
`TelepenNumeric`, `MicroPDF417` and `RMQRCode` (bits 28 to 31), `RM4SCC`, `KIX`,
`AustraliaPost`, `JapanPost`, `IntelligentMail` and `HanXin` (bits 32 to 37),
and `Mailmark`, `Code11`, `KoreaPost`, `POSTNET`, `PLANET` and `GS1Composite`
(bits 39 to 44). The EAN add-on policy stays a separate option.

Barcodes gain the optional `composite`, set for GS1 Composite reads. Java record
patterns of `Barcode` need the new last component.

Exhaustive switches over the format and content-kind enums need the new members
or a default. The new formats are the sixteen above; the new content kinds are
`Leitcode`, `Identcode`, `UPUS10`, `DPD`, `UPNQR` and `Mailmark2D`.

- Java: `switch` expressions over `Format` or `ContentKind` need the new
  constants, such as `RMQR_CODE`, `GS1_COMPOSITE`, `UPU_S10` and `MAILMARK_2D`.
- Android: a Kotlin `when` or Java `switch` over `org.tapirscan.android.Format`
  or `ContentKind` needs the new members or an `else`/`default` branch.
- C++: a `switch` over `Format` or `ContentKind` warns under `-Wswitch` until it
  covers the new values or has a `default`.
- Swift: a `switch` over `Format` or `ContentKind` needs the new cases or a
  `default`.
- Dart: a `switch` over `Format` or `ContentKind` needs the new values or a
  wildcard case.
- TypeScript: a `switch` that checks the `Format` or `ContentKind` union for
  exhaustiveness needs the new strings or a `default`.

Apps that switch on `content.kind` can see the new kinds for text that had other
or no content before; `Leitcode` and `Identcode` come only from ITF barcodes, as
described under
[variants of a symbology](CONTENT.md#variants-of-a-symbology).

## Upgrading from 1.4.0

Native ABI 7 is unchanged, so 1.4.0 native consumers load the new library
without rebuilding.

`DataBarLimited` (bit 8388608) joins `1D` and `all`, and `MicroQRCode`
(bit 16777216) joins `2D` and `all`, so those selections can return the new
formats and take a little longer on QR images. Selecting `QRCode` alone reads no
Micro QR. C's `TAPIRSCAN_FORMATS_LINEAR`, `TAPIRSCAN_FORMATS_MATRIX` and
`TAPIRSCAN_FORMATS_ALL` change value; recompile code that uses them.

The other new formats are opt-in, selected only by name: `Industrial25`
(bit 2097152), `Pharmacode` (bit 4194304), `Code39Extended` (bit 33554432),
`IATA25` (bit 67108864) and `Matrix25` (bit 134217728). C's
`TAPIRSCAN_FORMATS_OPT_IN` grows from 1835008 to 243007488.

Barcodes gain the optional `codabarStartStop` (`codabar_start_stop`), and C the
copy field `TAPIRSCAN_FIELD_CODABAR_START_STOP`. Only a library from this release
knows that field: header, binding and library must come from the same release.
Java record patterns of `Barcode` need the new last component.

Rust needs source changes where code relied on the exact shape of result types:

- The result structs `Barcode`, `ScanResult`, `InspectionResult`,
  `StructuredAppend`, `UndecodedRegion`, `Diagnostics`, `Content` and `Field` are
  `#[non_exhaustive]`. Get them from a scan, deserialization or `parse_content`
  instead of a struct literal, and end patterns that destructure them with `..`.
  (`Format` and `ContentKind` were already `#[non_exhaustive]`.)

Exhaustive switches over the format and content-kind enums need the new members
or a default:

- Java: a `switch` expression over `Format` handles `INDUSTRIAL25`, `PHARMACODE`,
  `DATA_BAR_LIMITED`, `MICRO_QR_CODE`, `CODE39EXTENDED`, `IATA25` and `MATRIX25`,
  and one over `ContentKind` handles `ISBN`.
- C++: a `switch` over `Format` or `ContentKind` warns under `-Wswitch` until it
  covers the new values or has a `default`.
- Swift: a `switch` over `Format` or `ContentKind` needs the new cases or a
  `default`.
- Android: a Kotlin `when` or Java `switch` over `org.tapirscan.android.Format`
  or `ContentKind` needs the new members or an `else`/`default` branch.

Structured content recognizes more payloads, so apps that switch on
`content.kind` can see other kinds for the same text:

- 978 and 979 EAN-13 numbers (except 979-0, ISMN) and `ISBN …` or `urn:isbn:`
  text are `ISBN` instead of having no content.
- Bare e-mail addresses and `SMTP:` are `Email`; `www.` addresses and
  `URLTO:`/`MEBKM:` bookmarks are `URL`; `mms:` links are `SMS`; `BIZCARD:` is
  `Contact`. Leading whitespace no longer hides a prefix.
- `SMS` content can have a `subject` field and `URL` content a `title` field
  (from `mms:` links and `URLTO:`/`MEBKM:` bookmarks).
- Some text loses its content: `http(s)` URLs without a host or with
  whitespace, and an empty `TEL:`.

Swift: `scan` and `inspect` for `[UInt8]` pixels and `CGImage` have `async`
overloads. Inside an `async` function Swift selects them, so
`try scanner.scan(image)` there no longer compiles; write
`try await scanner.scan(image)`. Synchronous code and the `CVPixelBuffer`
overloads are unchanged.

Python wheel builds check the native library against the `native-build.json`
that `scripts/build_native.py` writes beside it. A `TAPIRSCAN_NATIVE_DIR` must
contain that file from a build of identical sources; see
[installing local packages](DEVELOPMENT.md#install-local-packages).

## Upgrading from 1.3.0

Version 1.4.0 is an explicit exception to the
[minor-release compatibility policy](../CONTRIBUTING.md#api-stability).
It keeps the 1.4.0 version number despite the Rust source changes below.

Rebuild native consumers. C++, Python and Java check the ABI version when
they load the library. C callers should compare `tapirscan_abi_version()` with
`TAPIRSCAN_ABI_VERSION` before creating a scanner. Headers, binding and library
must come from the same release. Native ABI 7 adds the [content parsing](CONTENT.md) functions and a
fourth `tapirscan_scanner_options` field, `parallel`. Its zero value is
`TAPIRSCAN_PARALLEL_DEFAULT`, so C and C++ initializers written for 1.3.0, with
three values or designated fields, keep their behaviour after recompiling; code
that hard-codes the struct size or layout must be updated. The other functions
are unchanged. The new formats `Code32`, `PZN` and `MSIPlessey` are opt-in: no
preset, `all` included, selects them.

Rust needs source changes where code relied on the exact shape of public types:

- `ScannerOptions` has a new `parallel` field, so a struct literal that names
  every 1.3.0 field fails with E0063. Add `..ScannerOptions::default()`; build
  `ScanOptions` the same way, since option structs may gain fields with default
  values in minor releases:

  ```rust
  let scanner = Scanner::new(ScannerOptions {
      mode: Mode::High,
      formats: Format::Ean13 | Format::QrCode,
      ean_add_on_policy: EanAddOnPolicy::Ignore,
      ..ScannerOptions::default()
  });
  ```

- `Format` and `ContentKind` are `#[non_exhaustive]`: a `match` on them needs a
  wildcard arm.
- `Format::ALL` is a slice (`&[Format]`) instead of an array; use `.len()` and
  iteration instead of a fixed array type.

Python and JavaScript callers need no source changes. Java and C++ need small ones:

- Java: an exhaustive `switch` over `Format` handles `CODE32`, `PZN` and
  `MSI_PLESSEY`, or has a `default`.
- C++: a `switch` over `Format` warns under `-Wswitch` until it covers the new
  values or has a `default`.
- C and C++: use `TAPIRSCAN_SCANNER_OPTIONS_INIT` or a designated initializer
  for `tapirscan_scanner_options`.

Two runtime changes affect every native binding:

- Native scans use extra threads by default. A server that runs one scanner per
  core can turn `parallel` off.
- The x86-64 native libraries require x86-64-v2. On an older CPU the process
  crashes with an illegal instruction instead of failing to load.

## Upgrading from 1.2.2

Version 1.3.0 changes the application API in every binding, as an explicit
early-library exception to the [compatibility policy](../CONTRIBUTING.md#api-stability).
Pin 1.2.2 until your callers are migrated. Medium effort, retail formats and
ignored supplements remain the defaults. Scanner improvements may change reads,
geometry, ordering and runtime.

### Scan and inspect

`scan` returns a lightweight result with `values`, `barcodes` and `best`
(properties in JavaScript and Python; `values()` and `best()` in Rust, C++ and
Java). Each barcode has its text, format, polygon and enclosing rectangle.
`inspect` returns the same fields plus timing, unread regions and diagnostics.
C reads the same barcodes through count and copy accessors, with polygons but
no `best` or rectangle helper; see the [C guide](../bindings/c/README.md).

```js
const result = await scan(image);
console.log(result.values);
for (const barcode of result.barcodes) {
  console.log(barcode.text, barcode.polygon, barcode.rect);
}
```

```python
result = tapirscan.scan(image)
print(result.values)
for barcode in result.barcodes:
    print(barcode.text, barcode.polygon, barcode.rect)
```

| In 1.2.2                                    | In 1.3.0                                                         |
| ------------------------------------------- | ---------------------------------------------------------------- |
| Timing or `undecoded` on a scan result      | Call `inspect` instead of `scan`                                 |
| `debug` scan option and `result.debug`      | Call `inspect` and read `result.diagnostics`                     |
| `unfinished` result flag                    | Removed; it was set on nearly every scan                         |
| `extended_budget` / `extendedBudget`        | Removed; it did not change results in Medium, High or Very High  |
| Free `best(barcodes)` function              | `result.best`                                                    |
| Iterating, indexing or `len` on a result    | `result.barcodes` (Python and Rust)                              |
| Python `if result:` (false when empty)      | `if result.barcodes:`; a result object is always truthy          |
| Supplement policy `"Ignore"`, `"Read"`, ... | Lowercase: `"ignore"`, `"read"`, `"require"` (JavaScript/Python) |
| Python `report.to_raw_dict()`               | `report.diagnostics.to_raw_dict()`                               |
| Python `ScannerError.code` as a number      | `.code` is a string shared with JavaScript; `.status` the number |
| Rust, C++, Java `rect()` as floating point  | Integer `Rect { left, top, width, height }`                      |

Separate barcodes with the same text remain separate entries, including in
`values`. `best` keeps the first read on equal support; support is not a
cross-format confidence. JavaScript `JSON.stringify(result)` and Python
`result.as_dict()` of a scan contain only `barcodes`, `values` and `best`.

In JavaScript, per-call `formats` now override the scanner's formats for that
call instead of having to be a subset of them.

JavaScript also changes two package details:

- The `formatBits` export is removed. Select formats by name (`"EAN13"`,
  `"QRCode"`, or groups such as `"retail"`); the bit values remain internal.
- The WASM files are renamed from `<mode>-release-1.2.2-….wasm` to `low.wasm`,
  `medium.wasm`, `high.wasm`, `very-high.wasm` and `experimental-turbo2.wasm` to
  `-turbo16.wasm`, importable as `tapirscan/wasm/<name>.wasm`. Update copy steps,
  `wasmBaseUrl` hosting and custom `loadWasm` URLs. `tapirscan/browser` needs no
  setup.

### Browser applications

The new `tapirscan/browser` entry accepts files and browser image sources and
scans in a bundled worker: `new Scanner(options)`, then `await scanner.scan(source)`.
The core `tapirscan` entry still uses `await Scanner.create(options)` and
synchronous scans over decoded pixels. See
[browser setup](../bindings/javascript/README.md#browser-apps-react-and-svelte).

### Native bindings

C, C++ and Java now use native ABI 6: one library containing all four modes,
the same options and result model as the other bindings, caller-owned error
details and typed result access. Rebuild native consumers against the 1.3.0
headers and library; see the [C](../bindings/c/README.md),
[C++](../bindings/cpp/README.md) and [Java](../bindings/java/README.md) guides.
