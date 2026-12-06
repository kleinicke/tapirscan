# Release notes

## Unreleased

### Breaking changes

- Writer: render options are checked in the Rust core, so every binding and
  Rust callers get the same `invalid_option` errors. `render::gray`, `rgba`
  and `svg::to_svg` return a `Result`; `RenderOptions::module_size` and
  `bar_height` are `Option<f32>`; a module size that is not above 0 or a
  non-finite rotation is an error instead of being clamped, and images are
  limited to 16384 pixels a side. The bar height may be fractional.
- Writer: the augmentation scene is exact. The core does what its parameters
  say; hidden random draws became explicit parameters, and only texture
  realisations (noise, grain, warp waves, creases, damage marks, occluder,
  clutter and decoy shapes) stay random, each from its own seed. Each code has a
  `seed`, by default the scene seed mixed with a key of its format and text
  (identical codes numbered), so inserting or reordering codes does not change
  the others. In the Rust core `at` is required (`Code::new(symbol, x, y)`),
  `Scene` no longer places codes or retries, and `off_canvas`, placement and the
  tilt/curve roll compensation moved to `augment::random` (`Loose`,
  `RandomScene`).
- Writer: a separate random layer draws the open options from a seed and
  returns an explicit exact scene: `augment::random::scene(&spec, seed)` in
  Rust, `randomScene()` in JavaScript, `random_scene()` in Python and the ABI
  operation `random_scene` (which returns the scene as JSON). `scene()` no
  longer takes random keys (`random`, `randomEffects`, `offCanvas`, a number in
  `occluders`, `occluderKind`, `occluderSize`, a code without `at`); these move
  to `randomScene()`. Each open option is a number, `"auto"` (drawn at the
  strength of `random`, 0.5 by default) or a `[lo, hi]` range (`Draw` in Rust).
  The drawn values are the same in all bindings for the same seed. Seeds accept
  a number, a `bigint` or decimal digits up to 2^64 - 1 (an int or digits in
  Python). Also renamed or changed in every binding and the ABI:
  - `modulePx` / `module_px` is `moduleSize` / `module_size` (also in the
    ground truth), and `rotation` is `rotate`.
  - The scene option `color` is `channels` (1 or 4); a transparent background
    needs 4. The code label colour `"none"` is `"transparent"`.
  - SVG output keeps a partly transparent colour as `fill-opacity`.
  - Scene backgrounds (solid, gradient, texture) and the code `foreground` and
    `background` take `RRGGBB` or `RRGGBBAA`; a colour with alpha below 255
    needs `channels` 4. Ink alpha composites over the label, then the scene.
    Bottle colours stay opaque. The random layer draws opaque colours unless a
    colour is given.
  - `render::rgba` composites a non-opaque colour as ink over the background,
    so edge pixels over a transparent background keep the ink colour.
  - New render options `moduleMm` + `dpi` (module size in millimetres at a
    resolution; an error with `moduleSize`, `width` or `height`; the SVG gets
    `mm` width and height with `dpi`) and `padding` (pixels, one or four values,
    outside the quiet zone, after `rotate`, counted in `width` and `height`).
    Not done: PNG `pHYs` resolution metadata.
  - Golden-hash tests pin the pixels of each major effect
    (`writer/roundtrip/tests/golden.rs`).
  - The ABI JSON of `random_scene` is itself the serialisation of the exact scene.
  - The writer ABI version is 8.
- Writer: changed options (JavaScript, Python and ABI keys), all ranges checked:
  - `glare` is one spot `{ strength, x, y, radius }` (fractions of the canvas
    width, height and shorter side), no longer a number.
  - `shine` is replaced by `specular` `{ strength, position, width }` (position
    across the label width, or a surface angle on a curved label) and
    `sideShade`; a flat label gets a real straight stripe at `position`.
  - `gradient` is mean-neutral and takes `gradientAngle` (also `angle` on a
    gradient background); `shadow` takes `shadowAngle`, `shadowOffset` and
    `shadowSoftness`.
  - `whiteBalance` is replaced by `warmth` and `tint`.
  - New explicit options: `seed`, `bottle` as an object (cap colour, body,
    shoulder, neck and cap proportions), `halftoneAngles`, `samples`,
    `damageMix`; `occluders` is a list of `{ kind, at, size }` (a number still
    only in `randomScene()` a number draws that many), replacing `occluderAt`;
    the occluder kind `mixed` is gone.
- Writer: `image` and `svg` now agree on the size for fractional module sizes
  (the canvas rounds up), and the SVG of a rotated code is centred like the
  image.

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

### Added

- Writer: exact output size with `width` and `height` (pixels, after
  rotation) and `snap` for whole pixels per module; see
  [exact output size](docs/GENERATING_BARCODES.md#exact-output-size). One side
  keeps the aspect ratio; both make a linear code fill the image (module size
  from the width, bars take the remaining height) and centre anything else on
  padding. Together with `moduleSize`/`barHeight`, or with a module size under
  1 px, they are an error.
- Structured content: all kinds and their field names are now stable. New
  fields: street, building number, postal code and town of structured
  `SwissQRBill` addresses; `HIBC` `expiryFormat`, `manufactureDate` and
  `supplemental`.
- Writer: optional human-readable text (`human_readable` / `humanReadable`) in a
  built-in font, the same in PNG, SVG and scenes, with the GS1 layout for EAN,
  UPC and add-ons (also on the linear part of a GS1 Composite), extended guard
  bars on EAN/UPC symbols (`guard_bars` / `guardBars`, on unless set to false)
  and Code 39 `asterisks`. Symbols report the printed line as
  `printed` beside the scanned `text`, and so does scene ground truth.
- Datalogic 2 of 5 (`Datalogic25`, opt-in), read and written.
- `DotCode` reading (opt-in; the writer already drew it): turned and inverted
  symbols, 5 to 200 dot columns and rows. Mirrored symbols are not read, and
  small, blurred or merged dots are missed more often than other 2D codes,
  most of all in Low, which searches with fewer thresholds.
- Writer scenes: a `transparent` background (`Background::Transparent`) gives
  an image with a real alpha channel in which only codes and decoys are opaque.
- Writer scenes: crumpled paper (`crumple`), codes on displays (`screen`), drawn
  bottles (`bottle`), codes partly off the canvas (`off_canvas`), damage and
  occluder kinds (`damage_kind`, `occluder_kind`), `chromatic` aberration,
  `white_balance`, a `visible` ground-truth field and a `flatten` helper for
  transparent renders (camelCase names in JavaScript).
- Writer scenes: paper grain (`grain`), ragged ink edges (`rough_edges`) and
  faded ink (`fade`); occluder size and place (`occluder_size`, `occluder_at`);
  ground truth `outline` (the symbol edge following curve, warp and crumple)
  and `covered` (share under occluders, also on linear codes that still have a
  clean scan line).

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
  the sides, and the sides are shaded without `shine`. The same input gives
  other pixels than before, and 2D and postal codes on strong curves read
  somewhat less often (Han Xin most, from about 55 degrees).
- Writer scenes: `random` no longer rotates codes in the image plane; set
  `rotate` for that. Seeds give other scenes than before.
- Writer scenes: `halftone` is now a period in modules (was pixels), `damage`
  the damaged share of the symbol area (flipped cells only for kind `cells`)
  and `occlude` is renamed to `occluders`. `jpeg_quality` subsamples chroma on
  color images and `salt_pepper` moves one channel with a little spread.
  Halftone also screens pure black and white, which it used to leave solid.
- Writer scenes: every option has one range and a value outside it is an error
  instead of being clamped or ignored (for example `damage` above 1, negative
  `blur`, `curve` above 80, `bottle` on a flat label). `jpeg_quality` is 0
  (off) or 1-100, and 100 now compresses. `decoys` is 0-255 and documented as
  an upper bound.
- Writer scenes in Rust: the `Code` fields are named like their builders
  (`rotate`, `curve`, `mirror`, `invert`, `occluders`), the options `random`
  draws are `Option`s and `Effects::random` returns a `Result`.
- Writer ABI 4: rebuild the writer library or WASM with the bindings.
- Python writer: `WrittenImage.pixel_image()` composites transparent pixels
  over white.

### Fixed

- Structured content: VINs with the letters R to Z in weighted positions were
  checked with wrong letter values, so valid VINs had no content and some
  invalid ones did.
- Structured content: `AAMVA` licenses lost the first element of a subfile in
  some layouts, and `DL` or `ID` inside a value could cut it.
- Structured content: `HIBC` supplemental data and secondary data with a `/`
  link character were read wrongly.
- Writer scenes: `random` no longer overrides a value you set to its default,
  such as `contrast` 1 or `damage` 0.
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
  (duplicates, quantities, undo). Every binding accepts a decoded barcode; see
  [scan sessions](docs/SCAN_SESSIONS.md).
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
  Micro QR and DataBar symbols in frames where nothing was read, which adds a little time to such frames. MaxiCode and Micro QR symbols that are found but not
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
  [Turbo presets](bindings/javascript/README.md#experimental-turbo-presets).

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
