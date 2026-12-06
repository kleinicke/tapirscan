//! Renders at an exact size (`RenderOptions::width` and `height`) read back.

use tapirscan_write::{Format, Options, RenderOptions, encode_str, render};
use tapirscan_write_roundtrip::read_image;

fn read_back(format: Format, text: &str, options: &RenderOptions) -> (usize, usize) {
    let symbol = encode_str(format, text, &Options::default()).expect("encode");
    let image = render::gray(&symbol, options).expect("renders");
    let reads = read_image(&image, format);
    assert!(
        reads.iter().any(|b| b.text == symbol.text),
        "{format:?} {}x{:?}: {reads:?}",
        image.width,
        options.height
    );
    (image.width, image.height)
}

#[test]
fn exact_sizes_read_back() {
    let sized = |width, height, rotation| {
        let mut o = RenderOptions::default();
        o.width = width;
        o.height = height;
        o.rotation = rotation;
        o
    };
    for (format, text, options, size) in [
        (
            Format::Ean13,
            "4006381333931",
            sized(Some(1000), Some(100), 0.0),
            (1000, 100),
        ),
        (
            Format::Ean13,
            "4006381333931",
            sized(Some(100), Some(1000), 90.0),
            (100, 1000),
        ),
        (
            Format::Code128,
            "EXACT-128",
            sized(Some(600), Some(80), 180.0),
            (600, 80),
        ),
        (
            Format::QrCode,
            "https://example.com/exact",
            sized(Some(100), Some(1000), 0.0),
            (100, 1000),
        ),
        (
            Format::DataMatrix,
            "EXACT-DM",
            sized(Some(300), Some(200), 30.0),
            (300, 200),
        ),
        (
            Format::QrCode,
            "snap",
            {
                let mut o = sized(Some(333), None, 0.0);
                o.snap = true;
                o
            },
            (333, 0),
        ),
    ] {
        let (w, h) = read_back(format, text, &options);
        assert_eq!(w, size.0, "{format:?}");
        if size.1 != 0 {
            assert_eq!(h, size.1, "{format:?}");
        }
    }
}
