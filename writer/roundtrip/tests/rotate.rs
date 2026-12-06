//! Rotated plain renders (`RenderOptions::rotation`) read back.

use tapirscan_write::{Format, Options, RenderOptions, encode_str, render};
use tapirscan_write_roundtrip::read_image;

#[test]
fn rotated_renders_read_back() {
    let cases = [
        (Format::QrCode, "https://example.com/rotate"),
        (Format::DataMatrix, "ROTATE-123"),
        (Format::Aztec, "rotated aztec"),
        (Format::Pdf417, "rotated pdf417 text"),
        (Format::Ean13, "4006381333931"),
        (Format::Code128, "ROT-128"),
        (Format::MaxiCode, "ROTATED MAXICODE"),
    ];
    let mut misses = Vec::new();
    for (format, text) in cases {
        let symbol = encode_str(format, text, &Options::default()).expect("encode");
        for deg in [0.0, 15.0, 30.0, 45.0, 90.0, 137.0, 180.0, 270.0, -60.0] {
            let module_size = if format == Format::MaxiCode { 5.0 } else { 3.0 };
            for rgba in [false, true] {
                let mut opts = RenderOptions::default();
                opts.module_size = Some(module_size);
                opts.rotation = deg;
                let img = if rgba {
                    render::rgba(&symbol, &opts).expect("renders")
                } else {
                    render::gray(&symbol, &opts).expect("renders")
                };
                let reads = read_image(&img, format);
                if !reads.iter().any(|b| b.text == symbol.text) {
                    misses.push(format!("{format:?} {deg} rgba={rgba}"));
                }
            }
        }
    }
    assert!(misses.is_empty(), "not read: {misses:?}");
}
