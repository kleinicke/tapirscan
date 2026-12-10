# tapirscan-write

Barcode writer and seeded augmentation for Tapirscan. It encodes every format the
reader reads, draws symbols at exact or fractional pixel sizes, and places one or
more codes on a synthetic photo with ground truth for each. Pure Rust, no
dependencies, no `unsafe`.

The writer is separate from the reader: building or using it never changes the
reader's WASM, native library or packages. Its API is a preview: names and
options may still change between minor releases.

- JavaScript: `tapirscan/write` ([README](../bindings/javascript/README.md#generating-barcodes))
- Python: `tapirscan.write` ([README](../bindings/python/README.md#generating-barcodes))
- Both bindings also draw styled QR Codes (shapes, eye color, logo) and have a
  `verify` self-check, see
  [Styled QR codes](../docs/GENERATING_BARCODES.md#styled-qr-codes).
- All options, application variants, scenes and migration notes:
  [Generating barcodes](../docs/GENERATING_BARCODES.md)

## Encode and draw

```rust
use tapirscan_write::{encode, render, svg, Format, Options, RenderOptions};

let mut options = Options::default();
options.ecc = Some(1);
let symbol = encode(Format::QrCode, b"https://example.com", &options)?;
let mut drawing = RenderOptions::default();
drawing.module_size = Some(2.5);
let rgba = render::rgba(&symbol, &drawing)?;
let document = svg::to_svg(&symbol, &RenderOptions::default())?;
drawing.rotate = 30.0;
let png: Vec<u8> = render::gray(&symbol, &drawing)?.to_png();
# Ok::<(), tapirscan_write::Error>(())
```

`encode` returns a `Symbol`: a module matrix (2D and stacked codes), bar widths
(linear codes), four-state bars (postal codes) or a hexagon grid (MaxiCode), plus
the scanned text, the printed line and the quiet zone the format needs. `Options` holds the
[symbol options](../docs/GENERATING_BARCODES.md#symbol-options).
A field the format or its variant does not use, and an out-of-range value,
return `Error::InvalidOption`; nothing is silently ignored. Stacked DataBar and
the Aztec Rune are variants (`Variant::Stacked`, `StackedOmni`, `Rune`).

`Options`, `RenderOptions`, `Effects` and the result types are
`#[non_exhaustive]` so that fields can be added: start from `Default::default()`
and set fields, or use the `Code` and `Scene` builders. `Error::code()` is the
stable code (`invalid_data`, `data_too_long`, `invalid_option`) that the
JavaScript and Python bindings report too. `Format` lists the written formats;
it and the ABI's error codes and version are generated from
`config/writer.json`.

`RenderOptions::module_size` may be fractional: edges are anti-aliased by exact
area coverage, so a 2.5 px module renders as alternating 2 and 3 px columns with
gray edges, like a camera would see it. `rotate` turns the code clockwise
(degrees) on a canvas grown to fit; multiples of 90 are exact. `Image::to_png`
writes a lossless PNG (gray or RGBA) without dependencies.

`render` and `svg` check the options and return `Error::InvalidOption` for a
module size that is not above 0, a non-finite rotation or an image larger than
`render::MAX_SIDE` (16384) pixels a side. `RenderOptions::width` and `height`
fix the size of the final image instead of `module_size`: one of them keeps the
aspect ratio; both fill the image with a linear code at a quarter turn (the bars
take the remaining height) and otherwise draw the largest symbol that fits,
centred on background padding. Setting them together with `module_size` or
`bar_height` is an error, as is a module size under 1 px; `snap` rounds the
module size down to whole pixels. See
[exact output size](../docs/GENERATING_BARCODES.md#exact-output-size).

`RenderOptions::human_readable` draws the symbol's `printed` line in a built-in
font, with retail digits in their places and longer EAN/UPC guard bars
(`guard_bars`); scene codes take the same through `Code::human_readable`. See
[printed text and guard bars](../docs/GENERATING_BARCODES.md#printed-text-and-guard-bars).

## Styled QR Codes

`RenderOptions::style` changes how a QR Code is drawn, never which modules are
dark: `module_shape` (`Square`, `Rounded`, `Dots`), `eye_shape` (`Square`,
`Rounded`, `Circle`, for the finder and alignment patterns), `eye_color` and a
centred `logo`. It works for the raster output, the SVG (paths and arcs, the
logo as an embedded PNG) and with `rotate`, `width`/`height`, padding and
fractional module sizes; a transparent `background` stays transparent.

```rust
use tapirscan_write::{EyeShape, Format, Logo, ModuleShape, Options, RenderOptions, encode_str, render};

let mut options = Options::default();
options.logo = true; // error correction defaults to H, an explicit `ecc` wins
options.version = Some(20);
let symbol = encode_str(Format::QrCode, "https://example.com", &options)?;

let mut drawing = RenderOptions::default();
drawing.style.module_shape = ModuleShape::Rounded;
drawing.style.eye_shape = EyeShape::Circle;
drawing.style.eye_color = Some([200, 60, 10, 255]);
let mut logo = Logo::new(2, 2, vec![20, 120, 190, 255].repeat(4)); // RGBA pixels
logo.size = 0.15; // of the symbol's side
drawing.style.logo = Some(logo);
let image = render::rgba(&symbol, &drawing)?;
# Ok::<(), tapirscan_write::Error>(())
```

`encode_str` writes non-ASCII text with ECI 26 (UTF-8), in Code 128 as
ISO 8859-1; `encode` writes bytes as given. See
[non-ASCII text](../docs/GENERATING_BARCODES.md#non-ascii-text).

Guard rails return `Error::InvalidOption`: styles are for QR Code only (Micro
QR, rMQR and every other format reject them); a styled code needs a contrast of
at least 3:1 for the foreground and the eye color against the background (the
background is composited over white, an ink with alpha over the background) and an
eye color on the foreground's side of it; and a logo must not touch a function
pattern ("logo needs a larger symbol"), have more than 4096 * 4096 pixels, cover more than half of the share the
error-correction level recovers (3.5 % of the modules at L, 7.5 % M, 12.5 % Q,
15 % H) or damage more than half the error capacity of any Reed-Solomon block.
`EyeShape::Square` is the only shape every reader handles: `Rounded` and
`Circle` are read by Tapirscan, zxing-cpp and zbar but not by OpenCV's
detectors, so use them only when you know the readers (measured by hand with
zxing-cpp 3.2.1, OpenCV 5.1.0 and zbar 0.23.95, not by the tests). A default
`Style` draws the plain code, byte for byte. Scenes
(`augment`) do not take styles. `cargo run -p tapirscan-write --example
qr_style -- OUTDIR` writes a gallery with a `manifest.json`.

## QR payloads

`payload::build(kind, &fields)` writes the text of common QR payloads: kinds
`url`, `wifi`, `vcard`, `mecard`, `mailto`, `matmsg`, `tel`, `sms`, `geo`,
`event`, `epc` (Girocode), `swiss_qr` (Swiss QR bill) and `upn_qr`. Fields are
snake_case names with string values; a repeated name is a repeated field.
Invalid input is an `Error::InvalidData` (or `InvalidOption` for an unknown
field or a flag that is not a boolean), never a silently changed payload. A key
given twice is an error unless the field repeats (`to`, `cc`, `bcc`, `number`,
`alternative_scheme`, `phone`, `email`, `url` and their `_type`). Line breaks are
normalised to LF; see the notes and limits in
[QR payloads](../docs/GENERATING_BARCODES.md#strict-input-no-silent-changes).

```rust
use tapirscan_write::payload::{self, Fields};

let mut fields = Fields::new();
fields.push("ssid", "Cafe");
fields.push("password", "correct horse");
let text = payload::build("wifi", &fields)?;
assert_eq!(text, "WIFI:T:WPA;S:Cafe;P:correct horse;;");
# Ok::<(), tapirscan_write::Error>(())
```

Encode the text with `Options::variant` set to `Variant::EpcQr` (level M, at
most 331 bytes) or `Variant::SwissQr` (level M, at most version 25) for the
payment kinds, and set `Style::swiss_cross` to draw the Swiss cross on a
`SwissQr` code (set `Options::swiss_cross` too, so the encoder picks the smallest
version that carries the cross: 10 for a short bill; 12, 14 and 16 do not
fit). See
[QR payloads](../docs/GENERATING_BARCODES.md#qr-payloads).

## Scenes: several codes, ground truth (feature `augment`)

```rust
use tapirscan_write::augment::{Background, Code, Effects, Scene};
use tapirscan_write::{encode, Format, Options};

let qr = encode(Format::QrCode, b"hello", &Options::default())?;
let ean = encode(Format::Ean13, b"400638133393", &Options::default())?;
let mut effects = Effects::default();
effects.blur = 0.8;
effects.noise = 4.0;
effects.jpeg_quality = 70;
let sample = Scene::new(1920, 1080)
    .seed(7)
    .background(Background::Clutter)
    .add(Code::new(qr, 600.0, 500.0).module_size(4.0).rotate(20.0).tilt(15.0, -10.0))
    .add(Code::new(ean, 1300.0, 600.0).module_size(2.0).curve(30.0))
    .effects(effects)
    .render()?;
for truth in &sample.codes {
    println!("{} {:?} {:.1}px", truth.text, truth.corners, truth.module_size);
}
# Ok::<(), tapirscan_write::Error>(())
```

The canvas is plain white unless `background` says otherwise;
`Background::Transparent` gives an image with a real alpha channel; readers
ignore alpha, so `Image::flatten` it over a color before reading. `curve`
wraps a label around a bottle.

Codes take their own distortions and the whole image camera effects; each
`Truth` has the format, text, corners, outline, module size, the share covered
by occluders and a readability margin measured on the final image. Every option
has one range, and `render` (like `Effects::random`) returns an error for values
outside it instead of clamping them.

A scene is exact: it does what its parameters say, and every `Code` needs its
centre. Randomness is left only to textures (noise, grain, warp waves, crumple
creases, damage marks, occluder and clutter shapes), each seeded by the code's
`seed`, which defaults to the scene seed mixed with a key of the code's format
and text, so adding or reordering codes leaves the others unchanged. For
generated data, `RandomScene` takes `Loose` codes, draws their open options
(position, tilt, curvature, damage and the like; never an image-plane rotation)
and returns it: `augment::random::scene(&spec, seed)` gives the exact `Scene`
(positions, per-code seeds, effects) to store, edit and render, and
`RandomScene::render` draws and renders in one go. Each open option is a
`Draw`: `Auto` (the default, drawn at the code's `random` strength), `Fixed`
or a `Range`. The guide lists the
[distortions](../docs/GENERATING_BARCODES.md#per-code),
[image effects and backgrounds](../docs/GENERATING_BARCODES.md#whole-image) and
[ground-truth fields](../docs/GENERATING_BARCODES.md#ground-truth).

## Formats

All reader formats: EAN-13, UPC-A, EAN-8, UPC-E (with EAN-2/EAN-5 add-ons),
Code 128, Code 39, Code 39 Extended, Code 32, PZN, Code 93, ITF, Industrial 2 of
5, IATA 2 of 5, Matrix 2 of 5, Datalogic 2 of 5, Codabar, MSI Plessey, Telepen, Telepen Numeric,
Pharmacode, GS1 DataBar (Omnidirectional, Stacked, Stacked Omnidirectional),
DataBar Limited, DataBar Expanded (and Expanded Stacked), QR Code, Micro QR, rMQR,
Data Matrix (with DMRE), Aztec, PDF417, MicroPDF417, MaxiCode, Han Xin, RM4SCC,
KIX, Australia Post, Japan Post, Intelligent Mail, Royal Mail Mailmark 4-state
(barcodes C and L), Code 11, Korea Post, POSTNET and PLANET.

The one format the reader does not read is DX film edge.
`composite` adds a GS1 Composite component (CC-A, CC-B or CC-C) above EAN/UPC,
any DataBar or GS1-128.

`variant` selects an
[application profile](../docs/GENERATING_BARCODES.md#application-variants)
of a base format, such as ITF-14, SSCC-18 or HIBC.

`multibyte` (or ECI 20 for QR and rMQR, ECI 29/31/32 for Han Xin) treats the
payload as Shift JIS or GB 18030 and uses Kanji or the region, double-byte and
four-byte modes, like Zint's `--fullmultibyte`. Known limit: MicroPDF417
always uses byte compaction for non-text bytes.

## Tests

```bash
cargo test --features augment
```

`roundtrip/` encodes every format through the writer and reads it back with the
reader crate, and compares symbols with Zint 2.16: `$ZINT` if set, else `zint`
on `PATH`. Without Zint the comparisons are skipped, except when `CI` is set,
where they fail. The crate needs the prepared reader package first:

```bash
python3 scripts/prepare_rust.py build/crates/tapirscan --refresh
cargo test --release --manifest-path writer/roundtrip/Cargo.toml
```

`abi/` is the C and WASM ABI the bindings use (`scripts/build_writer.py`).

## License

MIT OR Apache-2.0.
