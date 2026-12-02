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
- Guide and migration notes: [Generating barcodes](../docs/GENERATING_BARCODES.md)

## Encode and draw

```rust
use tapirscan_write::{encode, render, svg, Format, Options, RenderOptions};

let mut options = Options::default();
options.ecc = Some(1);
let symbol = encode(Format::QrCode, b"https://example.com", &options)?;
let mut drawing = RenderOptions::default();
drawing.module_size = 2.5;
let rgba = render::rgba(&symbol, &drawing);
let document = svg::to_svg(&symbol, &RenderOptions::default());
drawing.rotation = 30.0;
let png: Vec<u8> = render::gray(&symbol, &drawing).to_png();
# Ok::<(), tapirscan_write::Error>(())
```

`encode` returns a `Symbol`: a module matrix (2D and stacked codes), bar widths
(linear codes), four-state bars (postal codes) or a hexagon grid (MaxiCode), plus
the human-readable text and the quiet zone the format needs. `Options` holds the
format options (error correction, version, Aztec layers, rows and columns, mask,
ECI, GS1, Data Matrix shape and DMRE, Aztec compact, MaxiCode mode and primary
message, check digits, EAN/UPC add-ons, reader initialisation and structured
append). Ranges, and for `ecc`, `rows` and `columns` the unit, depend on the
format. A field the format or its variant does not use, and an out-of-range
value, return `Error::InvalidOption`; nothing is silently ignored. Stacked DataBar and the
Aztec Rune are variants (`Variant::Stacked`, `StackedOmni`, `Rune`).

`Options`, `RenderOptions`, `Effects` and the result types are
`#[non_exhaustive]` so that fields can be added: start from `Default::default()`
and set fields, or use the `Code` and `Scene` builders. `Error::code()` is the
stable code (`invalid_data`, `data_too_long`, `invalid_option`) that the
JavaScript and Python bindings report too. `Format` lists the written formats;
it and the ABI's error codes and version are generated from
`config/writer.json`.

`RenderOptions::module_size` may be fractional: edges are anti-aliased by exact
area coverage, so a 2.5 px module renders as alternating 2 and 3 px columns with
gray edges, like a camera would see it. `rotation` turns the code clockwise
(degrees) on a canvas grown to fit; multiples of 90 are exact. `Image::to_png`
writes a lossless PNG (gray or RGBA) without dependencies.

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
    .add(Code::new(qr).at(600.0, 500.0).module_px(4.0).rotate(20.0).tilt(15.0, -10.0))
    .add(Code::new(ean).at(1300.0, 600.0).module_px(2.0).curve(30.0))
    .effects(effects)
    .render()?;
for truth in &sample.codes {
    println!("{} {:?} {:.1}px", truth.text, truth.corners, truth.module_px);
}
# Ok::<(), tapirscan_write::Error>(())
```

Per code: position, module size, rotation, perspective tilt, cylinder curve,
paper warp, mirroring, inversion, opaque colors or no label, contrast, print growth
(ink spread), quiet zone, bar height, damage, occlusions, halftone print, a
glossy `shine` (specular stripe along a curved label) and a `random(strength)`
shortcut. Whole image: gradient light, vignette, shadow,
glare, defocus, Gaussian and motion blur, downsampling, Gaussian, shot and
salt-and-pepper noise, gamma and JPEG-like block quantisation, or
`Effects::random(seed, strength)`. Backgrounds: solid, gradient, texture,
clutter or your own image. `Scene::decoys(n)` adds barcode-like patches that are
not codes (their corners are in `Sample::decoys`).

Each `Truth` has the format, text, the four corners in pixels (top-left,
top-right, bottom-right, bottom-left of the symbol, quiet zone excluded), the
smallest module size after distortion (`module_px`) and the smallest bar or cell
after print growth and downsampling (`element_px`), and a readability margin
measured on the final image: `margin` (the weakest module centre's distance
from the local light/dark threshold, 1 clean, 0 on it, negative wrong),
`margin_p5`, `errors` (share of module centres on the wrong side) and
`contrast`. The same scene and seed give the same image with the same build.
WebAssembly builds agree across machines; native builds use the platform's math
library, so their pixels can differ slightly between platforms.

## Formats

All reader formats: EAN-13, UPC-A, EAN-8, UPC-E (with EAN-2/EAN-5 add-ons),
Code 128, Code 39, Code 39 Extended, Code 32, PZN, Code 93, ITF, Industrial 2 of
5, IATA 2 of 5, Matrix 2 of 5, Codabar, MSI Plessey, Telepen, Telepen Numeric,
Pharmacode, GS1 DataBar (Omnidirectional, Stacked, Stacked Omnidirectional),
DataBar Limited, DataBar Expanded (and Expanded Stacked), QR Code, Micro QR, rMQR,
Data Matrix (with DMRE), Aztec, PDF417, MicroPDF417, MaxiCode, Han Xin, RM4SCC,
KIX, Australia Post, Japan Post, Intelligent Mail, Royal Mail Mailmark 4-state
(barcodes C and L), Code 11, Korea Post, POSTNET and PLANET.

Formats the reader does not read: DotCode and DX film edge.
`composite` adds a GS1 Composite component (CC-A, CC-B or CC-C) above EAN/UPC,
any DataBar or GS1-128.

`variant` selects an application profile of a base format: data rules, check
digits and fixed options, with the symbol still reported as the base format
(as a reader reports it). ITF-14, Leitcode and Identcode over ITF (`bearer`
sets the ITF bearer box); LOGMARS and VIN over Code 39; UPU S10, DPD, SSCC-18
(NVE-18) and EAN-14 over Code 128; HIBC over Code 39, Code 128, Data Matrix,
QR, PDF417, MicroPDF417 and Aztec; UPNQR over QR; Mailmark 2D over Data Matrix;
DataBar Truncated over DataBar.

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
