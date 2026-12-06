//! Renders at an exact size (`RenderOptions::width` and `height`) read back.

use tapirscan_write::{Format, Options, Padding, RenderOptions, encode_str, render, svg};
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
        o.rotate = rotation;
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

fn qr() -> tapirscan_write::Symbol {
    encode_str(Format::QrCode, "PHYSICAL-1", &Options::default()).expect("encode")
}

#[test]
fn module_mm_and_dpi_set_the_module_size() {
    let symbol = qr();
    let mut mm = RenderOptions::default();
    mm.module_mm = Some(0.5);
    mm.dpi = Some(254.0);
    // 0.5 mm at 254 dpi is 5 pixels per module.
    let mut px = RenderOptions::default();
    px.module_size = Some(5.0);
    let a = render::gray(&symbol, &mm).expect("mm");
    let b = render::gray(&symbol, &px).expect("px");
    assert_eq!((a.width, a.height, &a.data), (b.width, b.height, &b.data));
    assert!(
        read_image(&a, Format::QrCode)
            .iter()
            .any(|r| r.text == symbol.text)
    );

    let svg = svg::to_svg(&symbol, &mm).expect("svg");
    assert_eq!(a.width, 145, "29 modules with the quiet zone");
    assert!(svg.contains("width=\"14.5mm\" height=\"14.5mm\""), "{svg}");
    assert!(svg.contains(&format!("viewBox=\"0 0 {} {}\"", a.width, a.height)));
}

#[test]
fn module_mm_conflicts_are_rejected() {
    let symbol = qr();
    for edit in [
        (|o: &mut RenderOptions| o.module_mm = Some(0.5)) as fn(&mut RenderOptions),
        |o| o.dpi = Some(300.0),
        |o| {
            o.module_mm = Some(0.5);
            o.dpi = Some(300.0);
            o.module_size = Some(2.0);
        },
        |o| {
            o.module_mm = Some(0.5);
            o.dpi = Some(300.0);
            o.width = Some(200);
        },
        |o| {
            o.module_mm = Some(0.0);
            o.dpi = Some(300.0);
        },
        |o| {
            o.module_mm = Some(0.5);
            o.dpi = Some(f32::NAN);
        },
    ] {
        let mut o = RenderOptions::default();
        edit(&mut o);
        assert!(render::gray(&symbol, &o).is_err(), "{o:?}");
        assert!(svg::to_svg(&symbol, &o).is_err(), "{o:?}");
    }
}

#[test]
fn padding_surrounds_the_symbol_in_the_background_color() {
    let symbol = qr();
    let mut plain = RenderOptions::default();
    plain.module_size = Some(4.0);
    let inner = render::gray(&symbol, &plain).expect("plain");
    let mut padded = plain;
    padded.padding = Padding {
        left: 3,
        right: 5,
        top: 7,
        bottom: 11,
    };
    let image = render::gray(&symbol, &padded).expect("padded");
    assert_eq!(
        (image.width, image.height),
        (inner.width + 8, inner.height + 18)
    );
    for y in 0..image.height {
        for x in 0..image.width {
            let inside = (3..3 + inner.width).contains(&x) && (7..7 + inner.height).contains(&y);
            let want = if inside {
                inner.data[(y - 7) * inner.width + x - 3]
            } else {
                255
            };
            assert_eq!(image.data[y * image.width + x], want, "({x}, {y})");
        }
    }
    assert!(
        read_image(&image, Format::QrCode)
            .iter()
            .any(|r| r.text == symbol.text)
    );
    // The SVG has the same size and shifts the symbol.
    let svg = svg::to_svg(&symbol, &padded).expect("svg");
    assert!(svg.contains(&format!("viewBox=\"0 0 {} {}\"", image.width, image.height)));
    assert!(svg.contains("translate(3 7)"), "{svg}");
}

#[test]
fn padding_counts_towards_the_exact_size() {
    let symbol = qr();
    let mut o = RenderOptions::default();
    o.width = Some(300);
    o.height = Some(200);
    o.padding = Padding::uniform(10);
    let image = render::gray(&symbol, &o).expect("fits");
    assert_eq!((image.width, image.height), (300, 200));
    o.width = Some(20);
    assert!(render::gray(&symbol, &o).is_err(), "no room left");
}

#[test]
fn translucent_ink_composites_over_the_background() {
    let symbol = qr();
    let mut o = RenderOptions::default();
    o.module_size = Some(4.0);
    o.foreground = [200, 0, 0, 128];
    o.background = [0, 0, 200, 255];
    let image = render::rgba(&symbol, &o).expect("rgba");
    let px = |i: usize| &image.data[i * 4..i * 4 + 4];
    let colors: std::collections::BTreeSet<_> = (0..image.width * image.height)
        .map(|i| px(i).to_vec())
        .collect();
    // Bare background, and ink at half strength over it (no hard edges here).
    assert!(colors.contains(&vec![0, 0, 200, 255]));
    assert!(colors.contains(&vec![100, 0, 100, 255]), "{colors:?}");
}
