//! A large sheet of symbols: once the full frame shows many distinct values,
//! the reader scans overlapping tiles and adds the small symbols it missed.

use tapirscan::{Barcode, EanAddOnPolicy, Image, Mode, ScannerOptions};
use tapirscan_write::{Format, Options, RenderOptions, encode, render};

const WIDTH: u16 = 4000;
const HEIGHT: u16 = 3000;
/// Symbols of each size, in rows of four.
const COUNT: u16 = 8;
const COLUMN: u16 = 950;

/// Draw a Code 128 symbol of `text` with its corner at `(x, y)`.
fn place(sheet: &mut [u8], text: &str, options: &RenderOptions, x: u16, y: u16) {
    let symbol = encode(Format::Code128, text.as_bytes(), &Options::default()).expect("encode");
    let image = render::gray(&symbol, options);
    let (width, x, y) = (usize::from(WIDTH), usize::from(x), usize::from(y));
    for row in 0..image.height {
        sheet[(y + row) * width + x..][..image.width]
            .copy_from_slice(&image.data[row * image.width..][..image.width]);
    }
}

/// A sheet of eight symbols with short, narrow bars, and optionally eight large
/// ones which the full frame reads.
fn sheet(with_large: bool) -> Vec<u8> {
    let mut sheet = vec![255u8; usize::from(WIDTH) * usize::from(HEIGHT)];
    let large = RenderOptions {
        module_size: 6.0,
        bar_height: Some(40),
        ..RenderOptions::default()
    };
    let small = RenderOptions {
        module_size: 2.0,
        bar_height: Some(7),
        ..RenderOptions::default()
    };
    for i in 0..COUNT {
        let (column, row) = (i % 4, i / 4);
        if with_large {
            let (x, y) = (100 + column * COLUMN, 100 + row * 450);
            place(&mut sheet, &format!("BIG-{i}"), &large, x, y);
        }
        let (x, y) = (300 + column * COLUMN, 1800 + row * 600);
        place(&mut sheet, &format!("SMALL-{i}"), &small, x, y);
    }
    sheet
}

fn scan(sheet: &[u8], mode: Mode) -> Vec<Barcode> {
    let mut scanner = tapirscan::Scanner::new(ScannerOptions {
        mode,
        formats: tapirscan::Format::Code128.into(),
        ean_add_on_policy: EanAddOnPolicy::Ignore,
        parallel: false,
    });
    let image = Image::gray(sheet, usize::from(WIDTH), usize::from(HEIGHT));
    scanner.scan(image).expect("scan").barcodes
}

fn small(barcodes: &[Barcode]) -> Vec<&Barcode> {
    barcodes
        .iter()
        .filter(|b| b.text.starts_with("SMALL-"))
        .collect()
}

#[test]
fn tiles_add_the_small_symbols_of_a_sheet() {
    // Without the large symbols the frame shows too few values for the tiles.
    assert_eq!(small(&scan(&sheet(false), Mode::Medium)).len(), 0);
    for mode in [Mode::Medium, Mode::High] {
        let found = scan(&sheet(true), mode);
        // Every symbol once, whether the frame, a tile or both read it.
        assert_eq!(found.len(), usize::from(2 * COUNT), "{mode:?}");
        let found = small(&found);
        assert_eq!(found.len(), usize::from(COUNT), "{mode:?}");
        // Tile reads are reported in the coordinates of the whole frame.
        for barcode in found {
            let i: u16 = barcode.text["SMALL-".len()..].parse().expect("index");
            let (x, y) = (300 + (i % 4) * COLUMN, 1800 + (i / 4) * 600);
            for point in barcode.polygon {
                let inside = |value: f64, start: u16, size: f64| {
                    (f64::from(start) - 8.0..f64::from(start) + size).contains(&value)
                };
                assert!(
                    inside(point[0], x, 320.0) && inside(point[1], y, 48.0),
                    "{}: {:?}",
                    barcode.text,
                    barcode.polygon
                );
            }
        }
    }
}
