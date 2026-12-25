use tapirscan::{
    EanAddOnPolicy, Error, Format, Formats, Image, Mode, ScanOptions, Scanner, ScannerOptions,
};

const TEXT: &str = "4006381333931";
const BITS: &str = "10100011010100111010111101111010001001011001101010100001010000101000010111010010000101100110101";

fn fixture(pair: bool) -> (Vec<u8>, usize, usize) {
    let (width, height) = (480, if pair { 420 } else { 180 });
    let mut pixels = vec![255; width * height];
    for top in if pair { vec![30, 270] } else { vec![30] } {
        for y in top..top + 120 {
            for (x, bit) in BITS.bytes().enumerate() {
                if bit == b'1' {
                    pixels[y * width + 50 + x * 4..y * width + 54 + x * 4].fill(0);
                }
            }
        }
    }
    (pixels, width, height)
}

#[test]
fn default_formats_are_common() {
    assert_eq!(ScannerOptions::default().formats, Formats::COMMON);
}

#[test]
#[cfg_attr(not(feature = "mode-medium"), ignore = "scans in Medium, the default")]
fn micro_pdf417_is_explicit_only() {
    assert_ne!(Formats::ALL | Format::MicroPdf417, Formats::ALL);
    assert_ne!(Formats::MATRIX | Format::MicroPdf417, Formats::MATRIX);
    for format in [Format::Telepen, Format::RmQrCode] {
        assert_ne!(Formats::ALL | format, Formats::ALL);
        assert_ne!(
            Formats::LINEAR | Formats::MATRIX | format,
            Formats::LINEAR | Formats::MATRIX
        );
    }
    let pixels = [255; 64 * 64];
    let mut scanner = Scanner::new(ScannerOptions {
        formats: Format::MicroPdf417.into(),
        ..ScannerOptions::default()
    });
    assert_eq!(
        scanner
            .scan(Image::gray(&pixels, 64, 64))
            .unwrap()
            .barcodes
            .len(),
        0
    );
}

/// Modes compiled into this test build: Low alone with `--no-default-features`.
fn compiled_modes() -> &'static [Mode] {
    if cfg!(feature = "mode-medium") {
        &[Mode::Low, Mode::Medium, Mode::High]
    } else {
        &[Mode::Low]
    }
}

#[test]
fn modes_left_out_of_the_build_fail_clearly() {
    let (pixels, width, height) = fixture(false);
    for mode in [Mode::Low, Mode::Medium, Mode::High] {
        let result = Scanner::new(ScannerOptions {
            mode,
            ..ScannerOptions::default()
        })
        .scan(Image::gray(&pixels, width, height));
        if compiled_modes().contains(&mode) {
            assert!(result.is_ok(), "{mode:?}");
        } else {
            assert!(matches!(result, Err(Error::InvalidOptions(_))), "{mode:?}");
        }
    }
}

#[test]
fn all_modes_preserve_instances_and_inspection_parity() {
    assert_eq!(BITS.len(), 95);
    for &mode in compiled_modes() {
        let mut scanner = Scanner::new(ScannerOptions {
            mode,
            ..ScannerOptions::default()
        });
        for pair in [false, true] {
            let (pixels, width, height) = fixture(pair);
            let image = Image::gray(&pixels, width, height);
            let result = scanner.scan(image).unwrap();
            assert_eq!(
                result
                    .barcodes
                    .iter()
                    .map(|b| b.text.as_str())
                    .collect::<Vec<_>>(),
                vec![TEXT; if pair { 2 } else { 1 }],
                "{mode:?}"
            );
            let report = scanner.inspect(image).unwrap();
            assert_eq!(report.image_size, [width, height]);
            assert_eq!(report.mode, mode);
            assert!(report.diagnostics.is_some());
            let plain = scanner.scan(image).unwrap();
            assert_eq!(plain.barcodes, report.barcodes);
            assert_eq!(
                plain.values().collect::<Vec<_>>(),
                report.values().collect::<Vec<_>>()
            );
            assert_eq!(plain.best(), report.best());
            for (a, b) in plain.barcodes.iter().zip(&report.barcodes) {
                assert_eq!(a.text, b.text);
                assert_eq!(a.format, b.format);
                assert_eq!(a.polygon, b.polygon);
                assert_eq!(a, b);
                assert_eq!(a.rect(), b.rect());
                let rect = a.rect();
                assert!(rect.left >= 0 && rect.top >= 0 && rect.width > 0 && rect.height > 0);
            }
        }
    }
}

#[test]
#[cfg_attr(not(feature = "mode-medium"), ignore = "scans in Medium, the default")]
fn padded_rgb_rgba_and_rotated_pixels() {
    let (pixels, width, height) = fixture(false);
    let mut scanner = Scanner::default();
    for channels in [3, 4] {
        let stride = width * channels + 7;
        let mut rgb = vec![37; (height - 1) * stride + width * channels];
        for y in 0..height {
            for x in 0..width {
                let i = y * stride + x * channels;
                rgb[i..i + 3].fill(pixels[y * width + x]);
                if channels == 4 {
                    rgb[i + 3] = 0;
                }
            }
        }
        let image = if channels == 3 {
            Image::rgb(&rgb, width, height)
        } else {
            Image::rgba(&rgb, width, height)
        }
        .with_stride(stride);
        assert_eq!(
            scanner
                .scan(image)
                .unwrap()
                .barcodes
                .iter()
                .map(|b| b.text.as_str())
                .collect::<Vec<_>>(),
            [TEXT]
        );
    }
    let mut rotated = vec![255; pixels.len()];
    for y in 0..height {
        for x in 0..width {
            rotated[x * height + height - 1 - y] = pixels[y * width + x];
        }
    }
    assert_eq!(
        scanner
            .scan_with_options(Image::gray(&rotated, height, width), ScanOptions::default())
            .unwrap()
            .barcodes
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>(),
        [TEXT]
    );
}

#[test]
#[cfg_attr(not(feature = "mode-medium"), ignore = "scans in Medium, the default")]
fn errors_do_not_poison_scanner_and_results_own_data() {
    let mut scanner = Scanner::default();
    for image in [
        Image::gray(&[], 0, 0),
        Image::rgb(&[], usize::MAX, 10),
        Image::gray(&[0; 9], 3, 3).with_stride(2),
        Image::gray(&[], 3, 3),
        Image::gray(&[], 8192, 8192),
        Image::rgba(&[], 3, 3).with_stride(usize::MAX),
    ] {
        assert!(matches!(scanner.scan(image), Err(Error::InvalidImage(_))));
    }
    let white = [255; 64 * 64];
    let image = Image::gray(&white, 64, 64);
    assert!(
        scanner
            .scan_with_options(
                image,
                ScanOptions {
                    formats: Some(Format::QrCode.into()),
                    ..ScanOptions::default()
                }
            )
            .unwrap()
            .barcodes
            .is_empty(),
        "expected no barcodes"
    );
    let empty = scanner.scan(image).unwrap();
    assert!(empty.barcodes.is_empty(), "{:?}", empty.barcodes);
    assert_eq!(empty.barcodes.len(), 0);
    assert!(Formats::try_from(0).is_err());
    assert!(Formats::try_from(65536).is_err());
    let result = {
        let (pixels, width, height) = fixture(false);
        scanner
            .scan_with_options(Image::gray(&pixels, width, height), ScanOptions::default())
            .unwrap()
    };
    drop(scanner);
    assert_eq!(result.barcodes.into_iter().next().unwrap().text, TEXT);
}

#[test]
#[cfg_attr(not(feature = "mode-medium"), ignore = "scans in Medium, the default")]
fn formats_and_supplement_policy_are_independent_of_effort() {
    let (pixels, width, height) = fixture(false);
    let image = Image::gray(&pixels, width, height);
    let mut scanner = Scanner::new(ScannerOptions {
        formats: Formats::RETAIL,
        ean_add_on_policy: EanAddOnPolicy::Read,
        ..ScannerOptions::default()
    });
    let result = scanner.scan(image).unwrap();
    assert_eq!(
        result
            .barcodes
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>(),
        [TEXT]
    );
    assert!(result.barcodes.first().unwrap().ean_add_on.is_none());
    let qr = scanner
        .scan_with_options(
            image,
            ScanOptions {
                formats: Some(Format::QrCode.into()),
                ..ScanOptions::default()
            },
        )
        .unwrap();
    assert!(qr.barcodes.is_empty(), "{:?}", qr.barcodes);
    assert_eq!(scanner.options().formats, Formats::RETAIL);
    assert_eq!(
        (Format::Ean13 | Format::QrCode) | Format::Code128,
        Formats::try_from(529).unwrap()
    );
}

#[cfg(feature = "image")]
#[test]
fn image_crate_buffers_work_without_pixel_copies() {
    let (pixels, width, height) = fixture(false);
    let image = image::GrayImage::from_raw(
        u32::try_from(width).unwrap(),
        u32::try_from(height).unwrap(),
        pixels,
    )
    .unwrap();
    assert_eq!(
        tapirscan::scan_with_options(&image, ScanOptions::default())
            .unwrap()
            .barcodes
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>(),
        [TEXT]
    );
    // A decoded DynamicImage in an 8-bit format is borrowed, not copied.
    let dynamic = image::DynamicImage::ImageLuma8(image);
    let borrowed = Image::try_from(&dynamic).unwrap();
    assert_eq!(
        tapirscan::scan(borrowed)
            .unwrap()
            .values()
            .collect::<Vec<_>>(),
        [TEXT]
    );
    let rgb = image::DynamicImage::ImageRgb8(dynamic.to_rgb8());
    assert_eq!(
        tapirscan::scan(Image::try_from(&rgb).unwrap())
            .unwrap()
            .values()
            .collect::<Vec<_>>(),
        [TEXT]
    );
    let deep = image::DynamicImage::ImageLuma16(dynamic.to_luma16());
    assert!(matches!(
        Image::try_from(&deep),
        Err(Error::InvalidImage(_))
    ));
}

#[test]
#[cfg_attr(not(feature = "mode-medium"), ignore = "scans in Medium, the default")]
fn one_shot_returns_owned_results_and_work_status() {
    let result = {
        let (pixels, width, height) = fixture(true);
        tapirscan::scan(Image::gray(&pixels, width, height)).unwrap()
    };
    assert_eq!(result.barcodes.len(), 2);
    assert_ne!(result.barcodes[0].polygon, result.barcodes[1].polygon);
    assert_eq!(result.barcodes.first().unwrap().text, TEXT);
    let blank = [255; 64 * 64];
    assert!(
        tapirscan::scan_with_options(Image::gray(&blank, 64, 64), ScanOptions::default())
            .unwrap()
            .barcodes
            .is_empty(),
        "expected no barcodes"
    );
}

#[test]
fn format_operators_combine_in_either_order() {
    use tapirscan::{Format, Formats};
    assert_eq!(
        Format::QrCode | Formats::RETAIL,
        Formats::RETAIL | Format::QrCode
    );
}

/// Every polygon in reduced-scan diagnostics lies in the supplied image, and the raw
/// read matches the public barcode.
fn assert_diagnostics_in_source_coordinates(
    raw: &serde_json::Value,
    barcode: &tapirscan::Barcode,
    [width, height]: [usize; 2],
) {
    fn polygons<'a>(value: &'a serde_json::Value, out: &mut Vec<&'a serde_json::Value>) {
        match value {
            serde_json::Value::Array(items) => items.iter().for_each(|item| polygons(item, out)),
            serde_json::Value::Object(object) => {
                for (key, item) in object {
                    match key.as_str() {
                        "polygon" => out.push(item),
                        _ => polygons(item, out),
                    }
                }
            }
            _ => {}
        }
    }
    #[allow(clippy::cast_precision_loss)] // test image sizes are far below 2^52
    let (width, height) = (width as f64, height as f64);
    let points = |polygon: &serde_json::Value| -> Vec<[f64; 2]> {
        polygon
            .as_array()
            .unwrap()
            .iter()
            .map(|point| [point[0].as_f64().unwrap(), point[1].as_f64().unwrap()])
            .collect()
    };
    let mut all = Vec::new();
    polygons(raw, &mut all);
    let proposals = raw["localization"]["proposals"].as_array().unwrap();
    assert!(!proposals.is_empty(), "expected localization proposals");
    for [x, y] in all.into_iter().flat_map(points) {
        assert!((-1.0..=width + 1.0).contains(&x), "x {x} outside {width}");
        assert!((-1.0..=height + 1.0).contains(&y), "y {y} outside {height}");
    }
    let read = raw["scan"]["barcodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|read| read["text"] == barcode.text.as_str())
        .unwrap();
    for (a, b) in points(&read["polygon"]).iter().zip(barcode.polygon) {
        assert!(
            (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6,
            "{a:?} {b:?}"
        );
    }
}

#[test]
#[cfg_attr(not(feature = "mode-medium"), ignore = "scans in Medium, the default")]
fn images_above_the_working_size_report_source_coordinates() {
    // 20× the fixture is 34.6 MP, above the 32 MP working size.
    let (small, small_width, small_height) = fixture(false);
    let (width, height) = (small_width * 20, small_height * 20);
    let pixels: Vec<u8> = (0..height)
        .flat_map(|y| {
            let row = &small[y / 20 * small_width..][..small_width];
            (0..width).map(move |x| row[x / 20])
        })
        .collect();
    let result = tapirscan::inspect(Image::gray(&pixels, width, height)).unwrap();
    assert_eq!(result.image_size, [width, height]);
    assert_eq!(result.values().collect::<Vec<_>>(), [TEXT]);
    // The bars span x 1000..8600 and y 600..3000 in the supplied image; the
    // polygon follows the symbol's width and lies within its bar height.
    let rect = result.barcodes[0].rect();
    assert!((rect.left - 1000).abs() <= 40, "{rect:?}");
    assert!((rect.left + rect.width - 8600).abs() <= 40, "{rect:?}");
    assert!(
        rect.top >= 560 && rect.top + rect.height <= 3040,
        "{rect:?}"
    );
    assert!(rect.height >= 1200, "{rect:?}");
    let raw = &result.diagnostics.as_ref().unwrap().raw;
    let scanned = raw["scannedImageSize"].as_array().unwrap();
    assert!(scanned[0].as_u64().unwrap() * scanned[1].as_u64().unwrap() <= 32 << 20);
    assert_diagnostics_in_source_coordinates(raw, &result.barcodes[0], [width, height]);
    // Rows delivered in uneven chunks give the same report as the whole image.
    let delivery = std::time::Instant::now();
    let mut rows = tapirscan::RowInput::new(width, height, 1).unwrap().unwrap();
    for chunk in pixels.chunks(width * 777) {
        rows.push_rows(chunk).unwrap();
        // The caller's time between pushes is not scan time.
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(rows.remaining_rows(), 0);
    let streamed = Scanner::default()
        .inspect_rows(rows, ScanOptions::default(), true)
        .unwrap();
    let waited = std::time::Duration::from_millis(100) * height.div_ceil(777).try_into().unwrap();
    assert!(
        streamed.elapsed + waited <= delivery.elapsed(),
        "{:?} includes the delivery",
        streamed.elapsed
    );
    assert_eq!(streamed.barcodes, result.barcodes);
    assert_eq!(
        format!("{:?}", streamed.undecoded),
        format!("{:?}", result.undecoded)
    );
    assert_eq!(streamed.image_size, result.image_size);
    let streamed_raw = streamed.diagnostics.unwrap().raw;
    assert_eq!(streamed_raw["scannedImageSize"], raw["scannedImageSize"]);
    assert_diagnostics_in_source_coordinates(&streamed_raw, &result.barcodes[0], [width, height]);
    // Images that fit are scanned whole; incomplete or excess rows are rejected.
    assert!(tapirscan::RowInput::new(4000, 3000, 4).unwrap().is_none());
    assert!(tapirscan::RowInput::new(width, height, 2).is_err());
    let mut partial = tapirscan::RowInput::new(width, height, 1).unwrap().unwrap();
    assert!(partial.push_rows(&pixels[..=width]).is_err());
    partial.push_rows(&pixels[..width]).unwrap();
    assert!(
        Scanner::default()
            .inspect_rows(partial, ScanOptions::default(), false)
            .is_err()
    );
}

#[test]
fn formats_display_their_schema_names() {
    use tapirscan::Format;
    for format in Format::ALL {
        assert_eq!(format.to_string(), format.as_str());
    }
    assert_eq!(Format::QrCode.to_string(), "QRCode");
}

#[test]
fn caller_built_extreme_geometry_saturates() {
    let barcode: tapirscan::Barcode = serde_json::from_value(serde_json::json!({
        "text": "example", "format": "QRCode", "support": 1,
        "polygon": [[-3e9, -3e9], [3e9, -3e9], [3e9, 3e9], [-3e9, 3e9]]
    }))
    .unwrap();
    let rect = barcode.rect();
    assert_eq!((rect.left, rect.top), (0, 0));
    assert_eq!((rect.width, rect.height), (i32::MAX, i32::MAX));
}

#[test]
fn enclosing_bounds_start_inside_the_image() {
    let barcode: tapirscan::Barcode = serde_json::from_value(serde_json::json!({
        "text": "example", "format": "QRCode", "support": 1,
        "polygon": [[-3.5, -2.0], [6.5, -2.0], [6.5, 4.0], [-3.5, 4.0]]
    }))
    .unwrap();
    let rect = barcode.rect();
    assert_eq!((rect.left, rect.top, rect.width, rect.height), (0, 0, 7, 4));
}

#[test]
fn metadata_absence_and_enclosing_pixel_bounds() {
    let barcode: tapirscan::Barcode = serde_json::from_value(serde_json::json!({
        "text": "example", "format": "QRCode", "support": 1,
        "polygon": [[1.2, 2.7], [5.8, 2.7], [5.8, 9.1], [1.2, 9.1]]
    }))
    .unwrap();
    assert_eq!(barcode.gs1, None);
    assert_eq!(barcode.reader_initialization, None);
    assert_eq!(
        barcode.rect(),
        tapirscan::Rect {
            left: 1,
            top: 2,
            width: 5,
            height: 8
        }
    );
    let known: tapirscan::Barcode = serde_json::from_value(serde_json::json!({
        "text": "example", "format": "QRCode", "support": 1,
        "gs1": false, "readerInitialization": true,
        "polygon": [[1.0, 2.0], [5.0, 2.0], [5.0, 9.0], [1.0, 9.0]]
    }))
    .unwrap();
    assert_eq!(known.gs1, Some(false));
    assert_eq!(known.reader_initialization, Some(true));
}

#[test]
#[cfg_attr(not(feature = "mode-medium"), ignore = "scans in Medium, the default")]
fn best_selects_first_highest_support() {
    let (pixels, width, height) = fixture(true);
    let image = Image::gray(&pixels, width, height);
    let mut result = tapirscan::scan(image).unwrap();
    let inspected = tapirscan::inspect(image).unwrap();
    assert_eq!(result.best(), inspected.best());
    result.barcodes[0].support = 7;
    result.barcodes[1].support = 7;
    // Ties keep the first read.
    assert!(std::ptr::eq(
        result.best().unwrap(),
        &raw const result.barcodes[0]
    ));
    result.barcodes[1].support = 8;
    assert!(std::ptr::eq(
        result.best().unwrap(),
        &raw const result.barcodes[1]
    ));
    result.barcodes.clear();
    assert!(result.best().is_none());
}

#[test]
fn barcode_serialization_round_trips_and_omits_absent_metadata() {
    let json = serde_json::json!({
        "text": "example", "format": "QRCode", "support": 1,
        "polygon": [[1.0, 2.0], [5.0, 2.0], [5.0, 9.0], [1.0, 9.0]],
        "bytes": [0, 255], "gs1": false,
        "structuredAppend": {"index": 1, "count": 2, "id": null, "parity": 7}
    });
    let barcode: tapirscan::Barcode = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&barcode).unwrap(), json);
}

#[test]
fn barcode_serialization_carries_content_in_payload_order() {
    let wifi = serde_json::json!({
        "text": "WIFI:S:Cafe;T:WPA;P:se:cret\\;;;", "format": "QRCode", "support": 1,
        "polygon": [[1.0, 2.0], [5.0, 2.0], [5.0, 9.0], [1.0, 9.0]]
    });
    let barcode: tapirscan::Barcode = serde_json::from_value(wifi).unwrap();
    let json = serde_json::to_value(&barcode).unwrap();
    assert_eq!(
        json["content"],
        serde_json::json!({
            "kind": "WiFi",
            "fields": [
                {"name": "ssid", "value": "Cafe"},
                {"name": "security", "value": "WPA"},
                {"name": "password", "value": "se:cret;"},
            ]
        })
    );
    // The serialized content is the typed one, and deserializing ignores it.
    assert_eq!(
        json["content"],
        serde_json::to_value(barcode.content()).unwrap()
    );
    let round: tapirscan::Barcode = serde_json::from_value(json).unwrap();
    assert_eq!(round, barcode);

    // Plain text has no content key, and the GS1 flag selects element strings.
    let mut plain = barcode.clone();
    plain.text = "plain text".into();
    assert!(
        serde_json::to_value(&plain)
            .unwrap()
            .get("content")
            .is_none()
    );
    let mut gs1 = barcode;
    gs1.text = "0109506000134352".into();
    assert!(serde_json::to_value(&gs1).unwrap().get("content").is_none());
    gs1.gs1 = Some(true);
    assert_eq!(
        serde_json::to_value(&gs1).unwrap()["content"]["kind"],
        "GS1"
    );
}

/// Code 39 modules for `0CSSBD` (Code 32 of 012345676) and `-02532876` (PZN).
const CODE32_BITS: &str = "1001011011010101001101101011011010010101011010110010101101011001010110100101101010110010110100101101101";
const PZN_BITS: &str = "1001011011010100101011011010100110110101011001010110110100110101011011001010101011001010110110100101101010100101101101011001101010100101101101";

fn bars_image(bits: &str) -> (Vec<u8>, usize, usize) {
    let (width, height) = (bits.len() * 3 + 120, 90);
    let mut pixels = vec![255; width * height];
    for y in 15..75 {
        for (x, bit) in bits.bytes().enumerate() {
            if bit == b'1' {
                pixels[y * width + 60 + x * 3..y * width + 63 + x * 3].fill(0);
            }
        }
    }
    (pixels, width, height)
}

fn reads(formats: Formats, bits: &str) -> Vec<(Format, String, Option<Vec<u8>>)> {
    let (pixels, width, height) = bars_image(bits);
    let mut scanner = Scanner::new(ScannerOptions {
        formats,
        ..ScannerOptions::default()
    });
    let result = scanner.scan(Image::gray(&pixels, width, height)).unwrap();
    result
        .barcodes
        .into_iter()
        .map(|b| (b.format, b.text, b.payload_bytes))
        .collect()
}

/// Code 128 modules for "AB" in code set B: start, two characters, check symbol and
/// stop, written as bar and space widths.
fn code128_bits() -> String {
    "2112141113231311234111312331112"
        .bytes()
        .enumerate()
        .map(|(i, width)| {
            let bar = if i % 2 == 0 { "1" } else { "0" };
            bar.repeat(usize::from(width - b'0'))
        })
        .collect()
}

fn itf_bits(digits: &str) -> String {
    const WIDTHS: [&str; 10] = [
        "nnwwn", "wnnnw", "nwnnw", "wwnnn", "nnwnw", "wnwnn", "nwwnn", "nnnww", "wnnwn", "nwnwn",
    ];
    let widths = |c: char| WIDTHS[c.to_digit(10).unwrap() as usize].as_bytes();
    let run = |width: u8, module: &str| module.repeat(if width == b'w' { 3 } else { 1 });
    let mut bits = "1010".to_string();
    let digits: Vec<char> = digits.chars().collect();
    for pair in digits.chunks(2) {
        for (&bar, &space) in widths(pair[0]).iter().zip(widths(pair[1])) {
            bits += &run(bar, "1");
            bits += &run(space, "0");
        }
    }
    bits + "11101"
}

#[test]
fn first_hit_reads_linear_symbols_with_2d_formats_selected() {
    let pzn = || PZN_BITS.to_string();
    let cases = [
        (Format::Code128.into(), code128_bits(), "AB"),
        (Format::Itf.into(), itf_bits("12345678"), "12345678"),
        (Format::MsiPlessey.into(), msi_bits("1234567"), "1234567"),
        (Format::Code39.into(), pzn(), "-02532876"),
        (Format::Pzn.into(), pzn(), "02532876"),
        (Format::Code39 | Format::Pzn, pzn(), "02532876"),
    ];
    let frames = cases.map(|(formats, bits, text)| (formats, bars_image(&bits), text));
    // A Code 39 symbol that was not asked for lies above the pharmacy number.
    let passed_by = above(&bars_image(CODE32_BITS), PZN_BITS);
    let passed_by = (Format::Pzn.into(), passed_by, "02532876");
    for (formats, (pixels, width, height), text) in frames.into_iter().chain([passed_by]) {
        for &mode in compiled_modes() {
            for parallel in [false, true] {
                let mut scanner = Scanner::new(ScannerOptions {
                    mode,
                    formats: formats | Format::QrCode,
                    parallel,
                    ..ScannerOptions::default()
                });
                let first = ScanOptions {
                    stop_after_first: true,
                    ..ScanOptions::default()
                };
                let image = Image::gray(&pixels, width, height);
                let result = scanner.scan_with_options(image, first).unwrap();
                let texts: Vec<_> = result.barcodes.iter().map(|b| b.text.as_str()).collect();
                assert_eq!(texts, [text], "{mode:?} parallel={parallel}");
            }
        }
    }
}

#[test]
fn inverted_linear_symbols_are_read() {
    let (retail, retail_width, retail_height) = fixture(false);
    let frames = [
        (Format::Ean13, (retail, retail_width, retail_height), TEXT),
        (Format::Code128, bars_image(&code128_bits()), "AB"),
        (Format::Code39, bars_image(PZN_BITS), "-02532876"),
        (Format::Itf, bars_image(&itf_bits("12345678")), "12345678"),
    ];
    for (format, (mut pixels, width, height), text) in frames {
        for pixel in &mut pixels {
            *pixel = 255 - *pixel;
        }
        // On wide dark ground, and on a dark label with a margin of 24 pixels, six or
        // eight modules, that lies on a light table or fills the image.
        let light = |x: usize| (0..height).any(|y| pixels[y * width + x] == 255);
        let first = (0..width).find(|&x| light(x)).unwrap() - 24;
        let last = (0..width).rfind(|&x| light(x)).unwrap() + 24;
        let mut on_table = pixels.clone();
        for row in on_table.chunks_mut(width) {
            row[..first].fill(255);
            row[last + 1..].fill(255);
        }
        let cropped: Vec<u8> = pixels
            .chunks(width)
            .flat_map(|row| &row[first..=last])
            .copied()
            .collect();
        for (pixels, width) in [
            (&pixels, width),
            (&on_table, width),
            (&cropped, last + 1 - first),
        ] {
            for &mode in compiled_modes() {
                let mut scanner = Scanner::new(ScannerOptions {
                    mode,
                    formats: format.into(),
                    ..ScannerOptions::default()
                });
                let result = scanner.scan(Image::gray(pixels, width, height)).unwrap();
                let texts: Vec<_> = result.barcodes.iter().map(|b| b.text.as_str()).collect();
                assert_eq!(texts, [text], "{format:?} {mode:?} {width}");
            }
        }
    }
}

#[test]
fn inverted_symbols_are_read_above_each_other() {
    let (mut pixels, width, height) = retail_above(&code128_bits());
    for pixel in &mut pixels {
        *pixel = 255 - *pixel;
    }
    for &mode in compiled_modes() {
        let mut scanner = Scanner::new(ScannerOptions {
            mode,
            formats: Format::Ean13 | Format::Code128,
            ..ScannerOptions::default()
        });
        let result = scanner.scan(Image::gray(&pixels, width, height)).unwrap();
        let mut texts: Vec<_> = result.barcodes.iter().map(|b| b.text.as_str()).collect();
        texts.sort_unstable();
        assert_eq!(texts, [TEXT, "AB"], "{mode:?}");
    }
}

#[test]
#[cfg_attr(not(feature = "mode-medium"), ignore = "scans in Medium, the default")]
fn opt_in_pharmacy_formats_convert_code39_reads() {
    let code32 = reads(Format::Code32.into(), CODE32_BITS);
    assert_eq!(
        code32,
        [(Format::Code32, "012345676".into(), Some(b"0CSSBD".to_vec()))]
    );
    let pzn = reads(Format::Pzn.into(), PZN_BITS);
    assert_eq!(
        pzn,
        [(Format::Pzn, "02532876".into(), Some(b"-02532876".to_vec()))]
    );
    // Without the opt-in formats the same symbols stay plain Code 39 ...
    let plain = reads(Format::Code39.into(), PZN_BITS);
    assert_eq!(plain.len(), 1);
    assert_eq!(
        (plain[0].0, plain[0].1.as_str()),
        (Format::Code39, "-02532876")
    );
    // ... `ALL` does not include them, and a Code 39 read that is not a
    // pharmacy number is dropped when only the opt-in formats are selected.
    assert_eq!(reads(Formats::ALL, CODE32_BITS)[0].0, Format::Code39);
    assert_eq!(reads(Format::Code32.into(), PZN_BITS), Vec::new());
    // It is reported as an unread region of the selected format, never as Code 39.
    let (pixels, width, height) = bars_image(PZN_BITS);
    let mut scanner = Scanner::new(ScannerOptions {
        formats: Format::Code32.into(),
        ..ScannerOptions::default()
    });
    let inspection = scanner
        .inspect(Image::gray(&pixels, width, height))
        .unwrap();
    assert_eq!(inspection.barcodes.len(), 0);
    assert!(!inspection.undecoded.is_empty());
    for region in &inspection.undecoded {
        assert_eq!(region.format, Some(Format::Code32), "{region:?}");
    }
    assert_ne!(Formats::ALL | Format::Code32, Formats::ALL);
    assert_ne!(Formats::ALL | Format::Pzn, Formats::ALL);
    assert!(Formats::try_from(Format::Code32 as u64 | Format::Pzn as u64).is_ok());
}

#[test]
fn formats_above_bit_31_round_trip() {
    let bit = Format::Rm4scc as u64;
    assert!(bit > u64::from(u32::MAX));
    let formats = Formats::try_from(bit | Format::Ean13 as u64).unwrap();
    assert_eq!(formats, Format::Rm4scc | Format::Ean13);
    assert_ne!(Formats::ALL | Format::Rm4scc, Formats::ALL);
    // Of the presets, only GS1 has an opt-in format.
    assert_eq!(
        Formats::GS1 | Formats::ALL,
        Formats::ALL | Format::Gs1Composite
    );
    assert_eq!(Format::Rm4scc.as_str(), "RM4SCC");
}

/// Code 39 modules for `+H+I`, Extended Code 39 of `hi` (Zint 2.16 `-b 9 -d hi`).
const EXTENDED_BITS: &str =
    "10010110110101001010010010110101001101010010100100101011010011010100101101101";

#[test]
#[cfg_attr(not(feature = "mode-medium"), ignore = "scans in Medium, the default")]
fn extended_code39_expands_shift_pairs_only_when_selected() {
    assert_eq!(
        reads(Format::Code39Extended.into(), EXTENDED_BITS),
        [(Format::Code39Extended, "hi".into(), Some(b"+H+I".to_vec()))]
    );
    let plain = reads(Formats::ALL, EXTENDED_BITS);
    assert_eq!((plain[0].0, plain[0].1.as_str()), (Format::Code39, "+H+I"));
    // Content without shift pairs stays Code 39 when Code 39 is selected too.
    let both = Format::Code39Extended | Format::Code39;
    assert_eq!(reads(both, PZN_BITS)[0].0, Format::Code39);
    assert_eq!(reads(both, EXTENDED_BITS)[0].0, Format::Code39Extended);
    assert_ne!(Formats::ALL | Format::Code39Extended, Formats::ALL);
    assert_eq!(Format::Code39Extended.as_str(), "Code39Extended");
}

/// MSI Plessey modules: a `1` start bit, four bits per digit and a `0` stop bit,
/// each bit three modules (`110` or `100`), then the closing bar.
fn msi_bits(text: &str) -> String {
    let bit = |one: bool| if one { "110" } else { "100" };
    let mut bits = String::from(bit(true));
    for digit in text.bytes().map(|b| b - b'0') {
        for shift in (0..4).rev() {
            bits.push_str(bit(digit & (1 << shift) != 0));
        }
    }
    bits.push_str(bit(false));
    bits.push('1');
    bits
}

#[test]
fn msi_plessey_is_read_in_every_mode_and_only_when_selected() {
    let (pixels, width, height) = bars_image(&msi_bits("80523442"));
    for &mode in compiled_modes() {
        let scan = |formats: Formats| {
            let mut scanner = Scanner::new(ScannerOptions {
                mode,
                formats,
                ..ScannerOptions::default()
            });
            let result = scanner.scan(Image::gray(&pixels, width, height)).unwrap();
            result
                .barcodes
                .into_iter()
                .map(|b| (b.format, b.text))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            scan(Format::MsiPlessey.into()),
            [(Format::MsiPlessey, "80523442".to_string())],
            "{mode:?}"
        );
        assert_eq!(scan(Formats::ALL), Vec::new(), "{mode:?}");
    }
    assert_ne!(Formats::ALL | Format::MsiPlessey, Formats::ALL);
    assert_eq!(Format::MsiPlessey.as_str(), "MSIPlessey");
}

/// Up to the bar behind a `0`, a part of an MSI Plessey symbol is like a whole one.
#[test]
fn an_msi_plessey_symbol_that_the_border_cuts_is_read_in_no_mode() {
    let (pixels, width, height) = bars_image(&msi_bits("80523442"));
    for digits in [4, 7] {
        let cut = 60 + 3 * (12 * digits + 8);
        let part: Vec<u8> = pixels
            .chunks_exact(width)
            .flat_map(|row| &row[..cut])
            .copied()
            .collect();
        for &mode in compiled_modes() {
            let mut scanner = Scanner::new(ScannerOptions {
                mode,
                formats: Format::MsiPlessey.into(),
                ..ScannerOptions::default()
            });
            let result = scanner.scan(Image::gray(&part, cut, height)).unwrap();
            assert!(result.barcodes.is_empty(), "{mode:?} {digits}");
        }
    }
}

/// Industrial 2 of 5 modules: bars only (wide `111`, narrow `1`), narrow spaces;
/// start wide-wide-narrow, five bars per digit with two wide, stop wide-narrow-wide.
fn industrial25_bits(text: &str) -> String {
    const PATTERNS: [&str; 10] = [
        "nnwwn", "wnnnw", "nwnnw", "wwnnn", "nnwnw", "wnwnn", "nwwnn", "nnnww", "wnnwn", "nwnwn",
    ];
    let bar = |wide: bool| if wide { "1110" } else { "10" };
    let mut bits: String = [true, true, false].map(bar).concat();
    for digit in text.bytes().map(|b| usize::from(b - b'0')) {
        for c in PATTERNS[digit].chars() {
            bits.push_str(bar(c == 'w'));
        }
    }
    bits.push_str("1110101110");
    bits
}

/// Pharmacode modules (narrow bar `1`, wide `111`, spaces `00`) of `value`.
fn pharmacode_bits(mut value: u32) -> String {
    let mut bars = Vec::new();
    while value > 0 {
        let wide = value.is_multiple_of(2);
        bars.push(if wide { "111" } else { "1" });
        value = (value - if wide { 2 } else { 1 }) / 2;
    }
    bars.reverse();
    bars.join("00")
}

#[test]
#[cfg_attr(not(feature = "mode-medium"), ignore = "scans in Medium, the default")]
fn industrial25_and_pharmacode_are_read_only_when_selected() {
    for (bits, format, text) in [
        (industrial25_bits("4711"), Format::Industrial25, "4711"),
        (pharmacode_bits(1234), Format::Pharmacode, "1234"),
    ] {
        let (pixels, width, height) = bars_image(&bits);
        for &mode in compiled_modes() {
            let scan = |formats: Formats| {
                let mut scanner = Scanner::new(ScannerOptions {
                    mode,
                    formats,
                    ..ScannerOptions::default()
                });
                let result = scanner.scan(Image::gray(&pixels, width, height)).unwrap();
                result
                    .barcodes
                    .into_iter()
                    .map(|b| (b.format, b.text))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                scan(format.into()),
                [(format, text.to_string())],
                "{mode:?}"
            );
            assert_eq!(scan(Formats::ALL), Vec::new(), "{mode:?}");
        }
        assert_ne!(Formats::ALL | format, Formats::ALL);
    }
    assert_eq!(Format::Industrial25.as_str(), "Industrial25");
    assert_eq!(Format::Pharmacode.as_str(), "Pharmacode");
    // A Pharmacode read follows the image's left-to-right order: mirrored bars
    // give the mirrored value.
    let mirrored: String = pharmacode_bits(1234).chars().rev().collect();
    let (pixels, width, height) = bars_image(&mirrored);
    let mut scanner = Scanner::new(ScannerOptions {
        formats: Format::Pharmacode.into(),
        ..ScannerOptions::default()
    });
    let result = scanner.scan(Image::gray(&pixels, width, height)).unwrap();
    let texts: Vec<_> = result.barcodes.iter().map(|b| b.text.as_str()).collect();
    assert_eq!(texts.len(), 1);
    assert_ne!(texts[0], "1234");
}

/// Module widths of IATA, Matrix or Datalogic 2 of 5 `text`, bars first.
fn two_of_five_bits(text: &str, format: Format) -> String {
    const PATTERNS: [&str; 10] = [
        "nnwwn", "wnnnw", "nwnnw", "wwnnn", "nnwnw", "wnwnn", "nwwnn", "nnnww", "wnnwn", "nwnwn",
    ];
    let matrix = format != Format::Iata25;
    let long = format == Format::Matrix25;
    let mut widths: Vec<usize> = if long {
        vec![4, 1, 1, 1, 1, 1]
    } else {
        vec![1, 1, 1, 1]
    };
    for digit in text.bytes().map(|b| usize::from(b - b'0')) {
        for c in PATTERNS[digit].chars() {
            widths.push(if c == 'w' { 3 } else { 1 });
            if !matrix {
                widths.push(1);
            }
        }
        if matrix {
            widths.push(1);
        }
    }
    widths.extend(if long {
        [4, 1, 1, 1, 1].as_slice()
    } else {
        [3, 1, 1].as_slice()
    });
    widths
        .iter()
        .enumerate()
        .map(|(i, &w)| (if i % 2 == 0 { "1" } else { "0" }).repeat(w))
        .collect()
}

#[test]
fn iata_matrix_and_datalogic_25_are_read_only_when_selected() {
    for format in [Format::Iata25, Format::Matrix25, Format::Datalogic25] {
        let (pixels, width, height) = bars_image(&two_of_five_bits("4711", format));
        for &mode in compiled_modes() {
            let scan = |formats: Formats| {
                let mut scanner = Scanner::new(ScannerOptions {
                    mode,
                    formats,
                    ..ScannerOptions::default()
                });
                let result = scanner.scan(Image::gray(&pixels, width, height)).unwrap();
                result
                    .barcodes
                    .into_iter()
                    .map(|b| (b.format, b.text))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                scan(format.into()),
                [(format, "4711".to_string())],
                "{mode:?}"
            );
            assert_eq!(scan(Formats::ALL), Vec::new(), "{mode:?}");
            assert_eq!(scan(Format::Industrial25.into()), Vec::new(), "{mode:?}");
        }
        assert_ne!(Formats::ALL | format, Formats::ALL);
    }
    assert_eq!(Format::Iata25.as_str(), "IATA25");
    assert_eq!(Format::Matrix25.as_str(), "Matrix25");
    assert_eq!(Format::Datalogic25.as_str(), "Datalogic25");
}

/// GS1 `DataBar` Limited 0123456789012 (Zint 2.16): element widths from the first bar.
const DATABAR_LIMITED: [u8; 45] = [
    1, 1, 1, 6, 3, 2, 1, 1, 1, 4, 1, 1, 1, 2, 1, 1, 1, 2, 1, 1, 1, 1, 2, 1, 1, 2, 2, 1, 1, 3, 3, 2,
    2, 1, 1, 1, 1, 1, 1, 1, 4, 4, 1, 1, 1,
];
/// Micro QR M1 "12345" (Zint 2.16).
const MICRO_QR_M1: [&str; 11] = [
    "#######.#.#",
    "#.....#.##.",
    "#.###.#.#..",
    "#.###.#....",
    "#.###.#.###",
    "#.....#..##",
    "#######.#..",
    ".........##",
    "##..###..##",
    ".#.#...##..",
    "####.....##",
];

#[test]
fn databar_limited_and_micro_qr_are_read_with_their_presets() {
    let bits: String = DATABAR_LIMITED
        .iter()
        .enumerate()
        .map(|(i, &w)| (if i % 2 == 0 { "1" } else { "0" }).repeat(usize::from(w)))
        .collect();
    let linear = bars_image(&bits);
    // The symbol upright, turned a quarter and mirrored.
    let (scale, margin) = (8, 4);
    let side = (11 + 2 * margin) * scale;
    let micro = |place: fn(usize, usize) -> (usize, usize)| {
        let mut matrix = vec![255; side * side];
        for (y, row) in MICRO_QR_M1.iter().enumerate() {
            for (x, cell) in row.bytes().enumerate() {
                if cell == b'#' {
                    let (px, py) = place(x, y);
                    for yy in 0..scale {
                        let at = ((py + margin) * scale + yy) * side + (px + margin) * scale;
                        matrix[at..at + scale].fill(0);
                    }
                }
            }
        }
        (matrix, side, side)
    };
    for ((pixels, width, height), format, text, family) in [
        (
            linear,
            Format::DataBarLimited,
            "0101234567890128",
            Format::DataBar,
        ),
        (
            micro(|x, y| (x, y)),
            Format::MicroQrCode,
            "12345",
            Format::QrCode,
        ),
        (
            micro(|x, y| (10 - y, x)),
            Format::MicroQrCode,
            "12345",
            Format::QrCode,
        ),
        (
            micro(|x, y| (10 - x, y)),
            Format::MicroQrCode,
            "12345",
            Format::QrCode,
        ),
    ] {
        for &mode in compiled_modes() {
            let scan = |formats: Formats| {
                let mut scanner = Scanner::new(ScannerOptions {
                    mode,
                    formats,
                    ..ScannerOptions::default()
                });
                let result = scanner.scan(Image::gray(&pixels, width, height)).unwrap();
                result
                    .barcodes
                    .into_iter()
                    .map(|b| (b.format, b.text))
                    .collect::<Vec<_>>()
            };
            let expected = [(format, text.to_string())];
            assert_eq!(scan(format.into()), expected, "{mode:?}");
            assert_eq!(scan(Formats::ALL), expected, "{mode:?}");
            assert_eq!(scan(family.into()), Vec::new(), "{mode:?}");
        }
    }
    assert_eq!(Formats::LINEAR | Format::DataBarLimited, Formats::LINEAR);
    assert_eq!(Formats::MATRIX | Format::MicroQrCode, Formats::MATRIX);
    assert_eq!(Format::DataBarLimited.as_str(), "DataBarLimited");
    assert_eq!(Format::MicroQrCode.as_str(), "MicroQRCode");
}

/// Han Xin version 3 "Hello 123" (Zint 2.16 `-b 116 --vers=3 --secure=3 --mask=3`).
const HAN_XIN: [&str; 27] = [
    "#######.#.##.##.#...#######",
    "#.......#..#..#.#.#.......#",
    "#.#####.#..##...#.#.#####.#",
    "#.#.....#..##..#........#.#",
    "#.#.###..#.#..#..#..###.#.#",
    "#.#.###..####.#..#..###.#.#",
    "#.#.###.##...#..#.#.###.#.#",
    ".........#####.###.........",
    "...#.############.#.#......",
    ".......#...##.##.##.#.#..#.",
    "..#.######....#.#.#...#.##.",
    "#########.##.#.#.#..#..#.#.",
    "#....#.#..#..###...##..##..",
    "...##.#.#.##..#..#.....#..#",
    ".#....#.###....#########..#",
    "#####..#..##..##.##.#.#..#.",
    "..###.#.##..#.....##.#.#..#",
    "########.##.#..##.#.#.#####",
    "......#.#.#..#..#.####.#...",
    "...........##.##.#.........",
    "#######.#..#.#....#.###.#.#",
    "......#...#..#..#...###.#.#",
    "#####.#....#..#.....###.#.#",
    "....#.#.....##.####.....#.#",
    "###.#.#.#.#..#..#.#.#####.#",
    "###.#.#.#..#....###.......#",
    "###.#.#..##..######.#######",
];

#[test]
fn han_xin_is_read_only_when_selected() {
    let (scale, margin) = (4, 4);
    let side = (27 + 2 * margin) * scale;
    let mut pixels = vec![255; side * side];
    for (y, row) in HAN_XIN.iter().enumerate() {
        for (x, cell) in row.bytes().enumerate() {
            if cell == b'#' {
                for yy in 0..scale {
                    let at = ((y + margin) * scale + yy) * side + (x + margin) * scale;
                    pixels[at..at + scale].fill(0);
                }
            }
        }
    }
    for &mode in compiled_modes() {
        let scan = |formats: Formats| {
            let mut scanner = Scanner::new(ScannerOptions {
                mode,
                formats,
                ..ScannerOptions::default()
            });
            let result = scanner.scan(Image::gray(&pixels, side, side)).unwrap();
            result
                .barcodes
                .into_iter()
                .map(|b| (b.format, b.text))
                .collect::<Vec<_>>()
        };
        let expected = [(Format::HanXin, "Hello 123".to_string())];
        assert_eq!(scan(Format::HanXin.into()), expected, "{mode:?}");
        assert_eq!(scan(Format::HanXin | Format::QrCode), expected, "{mode:?}");
        assert_eq!(scan(Formats::ALL), Vec::new(), "{mode:?}");
        assert_eq!(scan(Formats::MATRIX), Vec::new(), "{mode:?}");
    }
    assert_eq!(Format::HanXin as u64, 1 << 37);
    assert_ne!(Formats::ALL | Format::HanXin, Formats::ALL);
    assert_eq!(Format::HanXin.as_str(), "HanXin");
}

/// `DotCode` "Hello 123" (Zint 2.16 `-b 115`), one character per dot position.
const DOT_CODE: [&str; 15] = [
    "#.#...#.#...#.#.....#.",
    ".#.....#.#...#.....#.#",
    "..#.....#.#.#.....#.#.",
    ".#.....#...#.#.#...#.#",
    "..#.#.#.#.#.......#...",
    "...#.#.#...#.#.......#",
    "..#.#...#.......#...#.",
    "...#.#...#.....#.#.#.#",
    "#.#.#...#.#...#.....#.",
    ".#.#.......#.#.......#",
    "#...#.#...#.#...#.#...",
    ".#.#.#...#...#.......#",
    "....#.#.#.......#.#...",
    ".....#.#...#...#.#....",
    "#.#.#.#.....#.#.#.#...",
];

#[test]
fn dot_code_is_read_only_when_selected() {
    let (scale, margin) = (8, 3);
    let width = (22 + 2 * margin) * scale;
    let height = (15 + 2 * margin) * scale;
    let mut pixels = vec![255; width * height];
    for (y, row) in DOT_CODE.iter().enumerate() {
        for (x, _) in row.bytes().enumerate().filter(|&(_, cell)| cell == b'#') {
            // A disk of 0.4 modules radius, in doubled pixel coordinates.
            let centre = |cell: usize| 2 * (cell + margin) * scale + scale;
            for py in (y + margin) * scale..(y + margin + 1) * scale {
                for px in (x + margin) * scale..(x + margin + 1) * scale {
                    let dx = (2 * px + 1).abs_diff(centre(x));
                    let dy = (2 * py + 1).abs_diff(centre(y));
                    if 25 * (dx * dx + dy * dy) <= 16 * scale * scale * 4 {
                        pixels[py * width + px] = 0;
                    }
                }
            }
        }
    }
    for &mode in compiled_modes() {
        let scan = |formats: Formats| {
            let mut scanner = Scanner::new(ScannerOptions {
                mode,
                formats,
                ..ScannerOptions::default()
            });
            let result = scanner.scan(Image::gray(&pixels, width, height)).unwrap();
            result
                .barcodes
                .into_iter()
                .map(|b| (b.format, b.text))
                .collect::<Vec<_>>()
        };
        let expected = [(Format::DotCode, "Hello 123".to_string())];
        assert_eq!(scan(Format::DotCode.into()), expected, "{mode:?}");
        assert_eq!(scan(Format::DotCode | Format::QrCode), expected, "{mode:?}");
        assert_eq!(scan(Formats::ALL), Vec::new(), "{mode:?}");
        assert_eq!(scan(Formats::MATRIX), Vec::new(), "{mode:?}");
    }
    assert_eq!(Format::DotCode as u64, 1 << 38);
    assert_ne!(Formats::ALL | Format::DotCode, Formats::ALL);
    assert_eq!(Format::DotCode.as_str(), "DotCode");
}

/// A turned copy of a long strip would exceed the accepted side.
#[test]
fn every_mode_scans_a_strip_of_the_largest_side() {
    let pixels = vec![255_u8; 65_535 * 8];
    for &mode in compiled_modes() {
        let mut scanner = Scanner::new(ScannerOptions {
            mode,
            ..ScannerOptions::default()
        });
        assert!(scanner.scan(Image::gray(&pixels, 65_535, 8)).is_ok());
    }
}

/// A 16x16 Data Matrix ("TAPIRSCAN-DM-42") drawn at 80 pixels per module, low
/// contrast and heavily blurred, as in close-up phone photos. At this scale the
/// module-scale localizer finds nothing; High reads it on a smaller turned copy.
#[test]
fn high_reads_a_large_blurred_data_matrix() {
    const ROWS: [&str; 16] = [
        "1010101010101010",
        "1111010001001111",
        "1110010101000000",
        "1000010100110011",
        "1001010101000100",
        "1100101100010011",
        "1010010111010010",
        "1100110110100101",
        "1000000011001000",
        "1100110000010111",
        "1110100010011000",
        "1100011100110001",
        "1010110111001110",
        "1111100111000101",
        "1011000000100010",
        "1111111111111111",
    ];
    const MODULE: usize = 80;
    const RADIUS: usize = 30;
    let size = 22 * MODULE;
    let mut plane = vec![255_f32; size * size];
    for y in 0..16 * MODULE {
        for x in 0..16 * MODULE {
            let dark = ROWS[y / MODULE].as_bytes()[x / MODULE] == b'1';
            plane[(y + 3 * MODULE) * size + x + 3 * MODULE] = if dark { 60. } else { 190. };
        }
    }
    for _ in 0..2 {
        for vertical in [false, true] {
            let source = plane.clone();
            for line in 0..size {
                for at in 0..size {
                    let (lo, hi) = (at.saturating_sub(RADIUS), (at + RADIUS).min(size - 1));
                    let sum: f32 = (lo..=hi)
                        .map(|i| {
                            if vertical {
                                source[i * size + line]
                            } else {
                                source[line * size + i]
                            }
                        })
                        .sum();
                    let value = sum / f32::from(u16::try_from(hi - lo + 1).unwrap());
                    if vertical {
                        plane[at * size + line] = value;
                    } else {
                        plane[line * size + at] = value;
                    }
                }
            }
        }
    }
    // The blurred values stay within 60..=190, so the cast is exact.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let pixels: Vec<u8> = plane.iter().map(|&v| v.round() as u8).collect();
    if !cfg!(feature = "mode-medium") {
        return;
    }
    let mut scanner = Scanner::new(ScannerOptions {
        mode: Mode::High,
        formats: Format::DataMatrix.into(),
        ..ScannerOptions::default()
    });
    let result = scanner.scan(Image::gray(&pixels, size, size)).unwrap();
    assert_eq!(result.values().collect::<Vec<_>>(), ["TAPIRSCAN-DM-42"]);
    // The former fourth mode is an alias.
    assert_eq!(Mode::VeryHigh, Mode::High);
}

/// The 16x16 Data Matrix "TAPIRSCAN-DM-42" with a three-module quiet zone, drawn with
/// `module` pixels per module along each axis and blurred by `passes` box filters of `radius`.
fn blurred_data_matrix(
    module: [usize; 2],
    radius: usize,
    passes: usize,
) -> (Vec<u8>, usize, usize) {
    const ROWS: [&str; 16] = [
        "1010101010101010",
        "1111010001001111",
        "1110010101000000",
        "1000010100110011",
        "1001010101000100",
        "1100101100010011",
        "1010010111010010",
        "1100110110100101",
        "1000000011001000",
        "1100110000010111",
        "1110100010011000",
        "1100011100110001",
        "1010110111001110",
        "1111100111000101",
        "1011000000100010",
        "1111111111111111",
    ];
    let (width, height) = (22 * module[0], 22 * module[1]);
    let mut plane = vec![255_f32; width * height];
    for y in 0..16 * module[1] {
        for x in 0..16 * module[0] {
            let dark = ROWS[y / module[1]].as_bytes()[x / module[0]] == b'1';
            plane[(y + 3 * module[1]) * width + x + 3 * module[0]] = if dark { 60. } else { 190. };
        }
    }
    for vertical in [false, true].repeat(passes) {
        let source = plane.clone();
        let (lines, length) = if vertical {
            (width, height)
        } else {
            (height, width)
        };
        for line in 0..lines {
            for at in 0..length {
                let (lo, hi) = (at.saturating_sub(radius), (at + radius).min(length - 1));
                let sum: f32 = (lo..=hi)
                    .map(|i| {
                        if vertical {
                            source[i * width + line]
                        } else {
                            source[line * width + i]
                        }
                    })
                    .sum();
                let value = sum / f32::from(u16::try_from(hi - lo + 1).unwrap());
                if vertical {
                    plane[at * width + line] = value;
                } else {
                    plane[line * width + at] = value;
                }
            }
        }
    }
    // The blurred values stay within 60..=190, so the cast is exact.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let pixels = plane.iter().map(|&v| v.round() as u8).collect();
    (pixels, width, height)
}

fn read_texts(mode: Mode, pixels: &[u8], width: usize, height: usize) -> Vec<String> {
    let mut scanner = Scanner::new(ScannerOptions {
        mode,
        formats: Format::DataMatrix.into(),
        ..ScannerOptions::default()
    });
    let result = scanner.scan(Image::gray(pixels, width, height)).unwrap();
    result.barcodes.iter().map(|b| b.text.clone()).collect()
}

/// Strong perspective can shorten one axis of a square symbol to about 0.57 of the
/// other (here 14 by 8 pixels per module); the first localizer pass accepts only
/// 0.65 to 1.55, so a wider retry has to read it in every mode.
#[test]
fn foreshortened_data_matrix_reads_in_every_mode() {
    let (pixels, width, height) = blurred_data_matrix([14, 8], 2, 1);
    for &mode in compiled_modes() {
        assert_eq!(
            read_texts(mode, &pixels, width, height),
            vec!["TAPIRSCAN-DM-42"],
            "{mode:?}"
        );
    }
}

#[test]
fn parallel_option_leaves_results_unchanged() {
    let (pixels, width, height) = fixture(true);
    let image = Image::gray(&pixels, width, height);
    for &mode in compiled_modes() {
        let reports: Vec<_> = [true, false]
            .into_iter()
            .map(|parallel| {
                let mut scanner = Scanner::new(ScannerOptions {
                    mode,
                    formats: Formats::ALL,
                    parallel,
                    ..ScannerOptions::default()
                });
                assert_eq!(scanner.options().parallel, parallel);
                scanner.scan(image).unwrap().barcodes
            })
            .collect();
        assert_eq!(reports[0], reports[1], "{mode:?}");
        assert_eq!(reports[0].len(), 2, "{mode:?}");
    }
}

#[test]
fn threads_do_not_change_the_first_hit() {
    // A Data Matrix symbol and right of it a Micro QR Code, which a scan looks for first.
    let (matrix, width, height) = blurred_data_matrix([8, 8], 0, 0);
    let mut pixels = Vec::new();
    for (y, row) in matrix.chunks(width).enumerate() {
        pixels.extend_from_slice(row);
        let cells = MICRO_QR_M1.get((y / 8).wrapping_sub(5));
        pixels.extend((0..width).map(|x| {
            let cell = cells.and_then(|cells| cells.as_bytes().get((x / 8).wrapping_sub(5)));
            if cell == Some(&b'#') { 0 } else { 255 }
        }));
    }
    let image = Image::gray(&pixels, 2 * width, height);
    for &mode in compiled_modes() {
        for parallel in [true, false] {
            let mut scanner = Scanner::new(ScannerOptions {
                mode,
                formats: Format::DataMatrix | Format::MicroQrCode,
                parallel,
                ..ScannerOptions::default()
            });
            assert_eq!(scanner.scan(image).unwrap().barcodes.len(), 2, "{mode:?}");
            let first = ScanOptions {
                stop_after_first: true,
                ..ScanOptions::default()
            };
            let first = scanner.scan_with_options(image, first).unwrap();
            let texts: Vec<_> = first.values().collect();
            assert_eq!(texts, ["12345"], "{mode:?} parallel={parallel}");
        }
    }
}

/// The EAN-13 fixture with its bars sheared sideways by `shear` pixels per row.
fn sheared_fixture(shear: usize, width: usize, height: usize) -> Vec<u8> {
    let mut pixels = vec![255; width * height];
    for y in 30..height - 30 {
        let offset = (y - 30) * shear / 4;
        for (x, bit) in BITS.bytes().enumerate() {
            let left = 20 + offset + x * 3;
            if bit == b'1' && left + 3 <= width {
                pixels[y * width + left..y * width + left + 3].fill(0);
            }
        }
    }
    pixels
}

/// Engine diagnostics without the wall-clock fields, which differ between runs.
fn without_timing(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(object) => object
            .iter()
            .filter(|(key, _)| {
                !matches!(
                    key.as_str(),
                    "elapsedMs"
                        | "extraMs"
                        | "elapsed_ms"
                        | "sampling_ms"
                        | "interpretation_ms"
                        | "support_ms"
                )
            })
            .map(|(key, item)| (key.clone(), without_timing(item)))
            .collect(),
        serde_json::Value::Array(items) => items.iter().map(without_timing).collect(),
        other => other.clone(),
    }
}

/// A scan must not depend on what the same scanner scanned before. Stage storage is
/// reused across frames, so every frame is compared with a fresh scanner's result,
/// after frames and selections that leave localizer, retail and recovery state behind.
#[test]
fn reused_scanners_match_fresh_scanners() {
    let (pair, pair_width, pair_height) = fixture(true);
    let (code39, code39_width, code39_height) = bars_image(PZN_BITS);
    let tiny = sheared_fixture(2, 360, 200);
    let small = sheared_fixture(5, 500, 400);
    let blank = vec![255; 500 * 400];
    let frames = [
        (Image::gray(&pair, pair_width, pair_height), None),
        // Code 128 alone leaves the stripe raster of the EAN-13 pair behind.
        (
            Image::gray(&pair, pair_width, pair_height),
            Some(Formats::from(Format::Code128)),
        ),
        (Image::gray(&small, 500, 400), None),
        (Image::gray(&blank, 500, 400), None),
        (Image::gray(&code39, code39_width, code39_height), None),
        (Image::gray(&tiny, 360, 200), None),
        (Image::gray(&small, 500, 400), None),
    ];
    for &mode in compiled_modes() {
        for ean_add_on_policy in [EanAddOnPolicy::Ignore, EanAddOnPolicy::Read] {
            for formats in [Formats::RETAIL, Formats::ALL] {
                let options = ScannerOptions {
                    mode,
                    formats,
                    ean_add_on_policy,
                    ..ScannerOptions::default()
                };
                let mut reused = Scanner::new(options);
                for (index, (image, selection)) in frames.iter().enumerate() {
                    let scan = ScanOptions {
                        formats: *selection,
                        ..ScanOptions::default()
                    };
                    let a = reused.inspect_with_options(*image, scan).unwrap();
                    let b = Scanner::new(options)
                        .inspect_with_options(*image, scan)
                        .unwrap();
                    let context =
                        format!("{mode:?} {formats:?} {ean_add_on_policy:?} frame {index}");
                    assert_eq!(a.barcodes, b.barcodes, "{context}");
                    assert_eq!(
                        format!("{:?}", a.undecoded),
                        format!("{:?}", b.undecoded),
                        "{context}"
                    );
                    assert_eq!(
                        without_timing(&a.diagnostics.unwrap().raw),
                        without_timing(&b.diagnostics.unwrap().raw),
                        "{context}"
                    );
                }
            }
        }
    }
}

/// EAN-13 above a Code 39 symbol in one frame.
fn retail_and_code39_frame() -> (Vec<u8>, usize, usize) {
    retail_above(CODE32_BITS)
}

/// An EAN-13 above a second linear symbol with the given modules.
fn retail_above(bits: &str) -> (Vec<u8>, usize, usize) {
    above(&fixture(false), bits)
}

/// The `first` frame above a linear symbol with the given modules.
fn above(first: &(Vec<u8>, usize, usize), bits: &str) -> (Vec<u8>, usize, usize) {
    let &(ref upper, first_width, first_height) = first;
    let (other, other_width, other_height) = bars_image(bits);
    let width = first_width.max(other_width);
    let height = first_height + other_height + 20;
    let mut pixels = vec![255; width * height];
    for y in 0..first_height {
        pixels[y * width..y * width + first_width]
            .copy_from_slice(&upper[y * first_width..(y + 1) * first_width]);
    }
    for y in 0..other_height {
        let row = (first_height + 20 + y) * width;
        pixels[row..row + other_width]
            .copy_from_slice(&other[y * other_width..(y + 1) * other_width]);
    }
    (pixels, width, height)
}

#[test]
fn supplement_policies_leave_other_formats_unchanged() {
    // Enabling supplements may add them to retail results (and `require` may withhold
    // retail results without one), but every other result stays exactly the same.
    let frames = [
        fixture(true),
        bars_image(CODE32_BITS),
        retail_and_code39_frame(),
    ];
    let retail = |format: Format| {
        matches!(
            format,
            Format::Ean13 | Format::Upca | Format::Ean8 | Format::Upce
        )
    };
    for &mode in compiled_modes() {
        for formats in [
            Formats::RETAIL,
            Formats::ALL,
            Format::Ean13 | Format::Code39,
        ] {
            for (pixels, width, height) in &frames {
                let image = Image::gray(pixels, *width, *height);
                let scan = |ean_add_on_policy| {
                    Scanner::new(ScannerOptions {
                        mode,
                        formats,
                        ean_add_on_policy,
                        ..ScannerOptions::default()
                    })
                    .inspect(image)
                    .unwrap()
                    .barcodes
                };
                let ignored = scan(EanAddOnPolicy::Ignore);
                assert!(ignored.iter().all(|b| b.ean_add_on.is_none()));
                let read = scan(EanAddOnPolicy::Read);
                // These symbols carry no supplement.
                assert_eq!(read, ignored, "{mode:?} {formats:?} read");
                let required = scan(EanAddOnPolicy::Require);
                let others: Vec<_> = ignored.into_iter().filter(|b| !retail(b.format)).collect();
                assert_eq!(required, others, "{mode:?} {formats:?} require");
            }
        }
    }
}

#[test]
fn first_hit_respects_required_supplements_and_other_requested_formats() {
    let (pixels, width, height) = retail_and_code39_frame();
    let image = Image::gray(&pixels, width, height);
    for &mode in compiled_modes() {
        let mut scanner = Scanner::new(ScannerOptions {
            mode,
            formats: Format::Ean13 | Format::Code39,
            ean_add_on_policy: EanAddOnPolicy::Require,
            ..ScannerOptions::default()
        });
        let first = ScanOptions {
            stop_after_first: true,
            ..ScanOptions::default()
        };
        let expected = scanner.scan(image).unwrap().barcodes;
        assert_eq!(expected.len(), 1, "{mode:?}");
        assert_eq!(expected[0].format, Format::Code39);
        assert_eq!(
            scanner.scan_with_options(image, first).unwrap().barcodes,
            expected
        );
        assert_eq!(
            scanner.inspect_with_options(image, first).unwrap().barcodes,
            expected
        );
        let retail_only = ScanOptions {
            formats: Some(Formats::RETAIL),
            ..first
        };
        assert_eq!(
            scanner
                .scan_with_options(image, retail_only)
                .unwrap()
                .barcodes,
            Vec::new()
        );
    }
}

#[test]
fn compact_scans_preserve_inspected_barcodes() {
    let pair = fixture(true);
    let code32 = bars_image(CODE32_BITS);
    let pzn = bars_image(PZN_BITS);
    let frames = [
        (&pair, Formats::RETAIL),
        (&pair, Formats::ALL),
        (&code32, Formats::from(Format::Code32)),
        (&pzn, Formats::from(Format::Pzn)),
    ];
    for &mode in compiled_modes() {
        for ean_add_on_policy in [
            EanAddOnPolicy::Ignore,
            EanAddOnPolicy::Read,
            EanAddOnPolicy::Require,
        ] {
            for ((pixels, width, height), formats) in frames {
                let mut scanner = Scanner::new(ScannerOptions {
                    mode,
                    formats,
                    ean_add_on_policy,
                    ..ScannerOptions::default()
                });
                let image = Image::gray(pixels, *width, *height);
                let compact = scanner.scan(image).unwrap();
                let detailed = scanner.inspect(image).unwrap();
                let retail = formats == Formats::RETAIL || formats == Formats::ALL;
                if retail && ean_add_on_policy == EanAddOnPolicy::Require {
                    assert_eq!(detailed.barcodes, Vec::new());
                    assert!(!detailed.undecoded.is_empty(), "{mode:?} {formats:?}");
                } else {
                    assert_eq!(
                        detailed.barcodes.len(),
                        if retail { 2 } else { 1 },
                        "{mode:?} {formats:?} {ean_add_on_policy:?}"
                    );
                }
                assert_eq!(
                    compact.barcodes, detailed.barcodes,
                    "{mode:?} {formats:?} {ean_add_on_policy:?}"
                );
                assert_eq!(scanner.scan(image).unwrap().barcodes, detailed.barcodes);
            }
        }
    }
}

/// [`TEXT`] at 0.95 pixels per module, slightly blurred: too small to decode as it is.
fn tiny_retail() -> Vec<u8> {
    let (module, start, blur) = (0.95, 0.5, 0.03);
    let row: Vec<f64> = (0..200)
        .map(|column| {
            let left = (f64::from(column) - 40. - start) / module;
            let right = left + 1. / module;
            let dark: f64 = (0..)
                .zip(BITS.bytes())
                .filter(|&(_, bit)| bit == b'1')
                .map(|(at, _)| (right.min(f64::from(at) + 1.) - left.max(f64::from(at))).max(0.))
                .sum();
            220. - 180. * dark / (right - left)
        })
        .collect();
    let blurred: Vec<u8> = (0..row.len())
        .map(|x| {
            let before = row[x.saturating_sub(1)];
            let after = row[(x + 1).min(row.len() - 1)];
            // In 0..=220, so the rounded value fits a byte.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let value = ((1. - 2. * blur) * row[x] + blur * (before + after)).round() as u8;
            value
        })
        .collect();
    (0..100)
        .flat_map(|y| {
            if (25..70).contains(&y) {
                blurred.clone()
            } else {
                vec![220; 200]
            }
        })
        .collect()
}

/// Medium reads a retail code of about one pixel per module on an enlarged copy of its box.
#[test]
fn medium_reads_a_tiny_retail_code() {
    if !cfg!(feature = "mode-medium") {
        return;
    }
    let pixels: Vec<u8> = tiny_retail().iter().flat_map(|&v| [v, v, v]).collect();
    let mut scanner = Scanner::new(ScannerOptions {
        mode: Mode::Medium,
        formats: Format::Ean13.into(),
        ..ScannerOptions::default()
    });
    let result = scanner.scan(Image::rgb(&pixels, 200, 100)).unwrap();
    let texts: Vec<_> = result.barcodes.iter().map(|b| b.text.as_str()).collect();
    assert_eq!(texts, [TEXT]);
}
