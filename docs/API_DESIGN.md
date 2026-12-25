# Public API design

This page holds the semantic rules shared by every binding. The language guides
link here instead of repeating them. For moving from an earlier version see
[upgrading](API_MIGRATION.md); for field names per language see
[native bindings](NATIVE_BINDINGS.md#result-fields).

## Results

`scan` returns a lightweight `ScanResult`: decoded strings through `values` and
their locations through `barcodes`. Each barcode has a format, a source-image
polygon, `support` and optional payload metadata. Results are not iterable; use
`barcodes`. Python differs, see [below](#python).

Inspection is explicit and returns an `InspectionResult` with:

- `barcodes`: the same decoded instances as scanning with the same options.
- `undecoded`: localized regions without an accepted decode.
- Image size, selected mode and scan time.
- `diagnostics`: unstable engine evidence for advanced consumers. C and C++ expose it as JSON
  text, Rust as `serde_json::Value`.

In C, both operations return owned result handles. The count, barcode and copy
accessors work for either; summary and undecoded-region accessors need an
inspection result. JSON is serialized lazily: a barcode array for scans, a
schema-2 engine report for inspections. Barcode JSON includes the
[structured `content`](CONTENT.md#json) of its text, parsed only while
serializing.

### Semantic rules

- **Equal payloads stay separate.** Equal values at different locations are
  different barcodes.
- **Support is not confidence.** `support` is uncalibrated, reader-specific
  evidence. `best` returns the barcode with the largest support (first read wins
  ties; C and Python have no `best`). It is a convenience, not a most-reliable selection across formats or
  efforts, and it does not change scan work. Select by format, payload or
  position when that matters.
- **Undecoded regions are hints.** They can be false candidates, failed attempts
  or deferred work, and may overlap. An empty list does not guarantee that every
  barcode was found.
- **Geometry.** Polygons are in source-image pixels with a top-left origin, x
  rightward and y downward. `rect` encloses the polygon as integers: floor of the
  minimum to ceil of the maximum. A polygon can reach over the image border, but
  `rect` never starts below 0. C has no `rect`; compute bounds from the polygon.
- **Metadata.** The GS1 and reader-initialization flags are plain booleans, false
  for formats without such a mark. Payload bytes are the original decoded bytes when the
  reader reports them, never a re-encoding of the text. Supplements stay separate
  from the main text and polygon, and so do Codabar start and stop characters,
  which `text` omits and `codabarStartStop` reports. The
  [symbology identifier](FORMATS.md#symbology-identifiers) is never part of the text either.
- **No detection** is a successful empty result, never an error.
- **No deadline.** A call has no timeout and no retry-until-finished loop. Work
  is bounded by the effort mode.

## Images

The core APIs accept decoded pixels, not filenames, URLs or encoded images: gray8, RGB8 or
RGBA8, with alpha ignored. Limits, enforced by every binding:

- width and height 3 to 65,535 pixels each, at most 256 megapixels in total;
- the addressed layout, `(height - 1) * stride + width * channels` bytes, fits
  in the supplied buffer and in 1 GiB (a larger backing buffer, such as a
  frame around a crop, is accepted);
- stride is at least `width * channels`; 0 means packed rows where a binding
  accepts it.

Images above 32 megapixels are scanned as an area-averaged grayscale copy of
about 32 megapixels. Results, undecoded regions and the geometry in inspect
diagnostics stay in the supplied image's coordinates; diagnostics report the
scanned size as `scannedImageSize`. A barcode that is
small relative to such an image may be lost in the reduction; crop around it
for full resolution.

The browser entry also accepts files and browser image sources and decodes them
for you. For core APIs, decode image files and convert BGR, planar, float or 16-bit pixels before
scanning. Python also accepts image files, Pillow, NumPy and tensor inputs, JavaScript
`ImageData` or byte buffers, and Rust the `image` crate buffers; their guides
list the conversions.

## Configuration

Defaults are Medium effort, common formats and ignored supplements. Effort,
supplement policy and, in native bindings, `parallel` are fixed when a scanner is
created. A per-call `formats`
selection overrides the scanner's formats for that call only and never changes
the configuration, in every binding. Input validation and errors follow each
language's conventions.

The per-call `stopAfterFirst` option (`stop_after_first` in Rust, C and C++;
the function `scan_first` in Python) defaults to false. With it enabled, `scan` and `inspect` return zero or
one accepted barcode. The selected formats and supplement policy still apply.
The scan looks for the formats that are quick to rule out first, so it pays off
most with many formats selected and a readable code in the frame. A frame without
a code takes about as long as without the option. So does every frame with
supplements read or required, with `GS1Composite`, and with `PZN`, `Code32` or
`Code39Extended` selected without `Code39`. On a frame with several symbols the
selected item depends on search order. Inspection describes the work the engine
performed, which can include evidence for other candidates.

## Blocking and async

A scan is CPU work bounded by the effort mode. It is synchronous where the
caller controls threads: C, C++, Rust, Java, Android, Python, Swift and the Node
scanner. It is asynchronous where blocking the calling thread freezes a UI and
the binding can move the work itself: the browser scanner runs in a worker, and
Dart's `scan` runs on a background isolate (`scanSync` blocks). Swift adds
`async` overloads for arrays and `CGImage`s because Swift concurrency needs no
extra dependency; camera frames, which arrive on a capture queue, are scanned
synchronously there. Kotlin coroutines would add a dependency the Android
library does not have, and Python's `asyncio.to_thread` is one line, so their
guides show `withContext(Dispatchers.Default)` and `asyncio.to_thread` instead
of a second API.

## Python

Python follows the rules above, but where the language has a usual form for something,
it uses that:

- A `ScanResult` is a sequence of its barcodes: loop over it, index it, take its
  length, or test it with `if`. There is no `best`: the barcodes are sorted by
  `support`, so that `result[0]` is the best one.
- `Content` is a mapping from field name to value.
- `scan` opens image files itself and turns photos upright as their EXIF orientation
  says. Images that are already decoded are scanned as they are.
- An image that can't be scanned raises `ImageError`, a `ValueError`; a
  `ScannerError` is a failure of the engine.
- `scan_first` is a function and not an option, because it returns a barcode or None
  and not a result.
- One `Scanner` can be shared by threads, and its scans run at the same time. It
  keeps one native scanner for each scan that runs at once.
- `scan_many` is an iterator, so that a folder of any size needs little memory. It
  yields each image with its result.

## Ownership and lifetime

- Python copies input and releases a scanner with the object, or earlier with `close`
  or a `with` block.
- Rust borrows pixels synchronously and uses RAII.
- C++ and Java copy results into owned values; Java byte arrays are copied while
  native segments are read in place.
- C returns owned handles that the caller destroys.
- JavaScript initializes asynchronously, scans synchronously and releases WASM
  sessions with `dispose`. `tapirscan/browser` runs the same scanner in a
  bundled worker, accepts browser image sources (files, image, video and canvas
  elements, bitmaps) and returns promises.

Results outlive the scanner that produced them. See
[native bindings](NATIVE_BINDINGS.md) for the native ABI.
