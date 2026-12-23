//! Small 2D symbols that the readers cannot locate, read from their outlines or on enlarged
//! upright crops.
#[cfg(not(feature = "low"))]
use super::matrix_retries;
use super::{COMPILED_MODE, LOW, Thresholds, centre_inside, scan_reader_with};
use barcode_multiformat::blurred_matrix;
use barcode_multiformat::formats::{AZTEC, DATA_MATRIX, MAXI_CODE, MICRO_QR_CODE, QR_CODE};
use barcode_multiformat::qr_detect::decode_outlined;
use barcode_multiformat::regions::area;
use barcode_multiformat::small_symbols::{BLURRED, Blob, SHARP, find};
use barcode_multiformat::{Detection, Scan};

/// The formats read here, in the order they are tried.
const FORMATS: [u64; 5] = [QR_CODE, DATA_MATRIX, AZTEC, MICRO_QR_CODE, MAXI_CODE];
/// Crops that may fail in a row: most textured blobs of ordinary photos are print.
const PATIENCE: usize = if LOW { 1 } else { 2 };
/// The same on a sheet of equal symbols.
const SHEET_PATIENCE: usize = if LOW { 3 } else { 6 };
/// How many times more blobs may fail in a row to read from their outlines.
const OUTLINE_PATIENCE: usize = 2;
/// Outlines that look like a Micro QR symbol and may fail to read: in test photos at most
/// one does before the symbol is read.
const OUTLINE_TRIES: usize = if LOW { 2 } else { 4 };

/// Reads the textured blobs of the image that no read of `scans` covers in the `selected`
/// formats, or only one of them with `stop_after_first`.
pub(super) fn read(
    pixels: &[u8],
    size: [usize; 2],
    selected: u64,
    stop_after_first: bool,
    scans: &[Scan],
) -> Scan {
    let [width, height] = size;
    let mut barcodes: Vec<Detection> = Vec::new();
    let mut formats: Vec<u64> = FORMATS
        .into_iter()
        .filter(|format| selected & format != 0)
        .collect();
    let blobs = if formats.is_empty() {
        Vec::new()
    } else {
        find(pixels, width, height, SHARP)
    };
    if selected & MICRO_QR_CODE != 0 {
        read_outlined(pixels, size, &blobs, stop_after_first, scans, &mut barcodes);
        if stop_after_first && !barcodes.is_empty() {
            return found(barcodes);
        }
    }
    let (mut failures, mut work) = (0, blurred_matrix::WORK);
    for blob in blobs {
        let patience = if blob.on_sheet {
            SHEET_PATIENCE
        } else {
            PATIENCE
        };
        if failures >= OUTLINE_PATIENCE * patience
            || !blob.textured
            || is_read(&blob.quad, scans, &barcodes)
        {
            continue;
        }
        if let Some(read) = blurred_matrix::read(pixels, size, &blob, selected, &mut work) {
            let is_alone = area(&read.polygon).abs() > 0.5 * area(&blob.quad).abs();
            barcodes.push(read);
            failures = 0;
            if stop_after_first {
                break;
            }
            // The blob may hold two symbols that touch.
            if is_alone {
                continue;
            }
        } else {
            failures += 1;
            if failures > patience || blob.upright {
                continue;
            }
        }
        let Some(crop) = blob.crop(pixels, width, height) else {
            continue;
        };
        let mut images = Thresholds::new(&crop.pixels, crop.width, crop.height);
        for index in 0..formats.len() {
            let mut reads = read_crop(&mut images, [crop.width, crop.height], formats[index]);
            for read in &mut reads {
                read.polygon = read.polygon.map(|point| crop.to_image(point));
            }
            reads.retain(|read| !is_read(&read.polygon, scans, &barcodes));
            if reads.is_empty() {
                continue;
            }
            barcodes.append(&mut reads);
            // The symbols of a photo are often of one format.
            formats[..=index].rotate_right(1);
            failures = 0;
            break;
        }
        if stop_after_first && !barcodes.is_empty() {
            break;
        }
    }
    found(barcodes)
}

fn found(barcodes: Vec<Detection>) -> Scan {
    Scan {
        barcodes,
        regions: Vec::new(),
        unfinished: false,
        lines: 0,
    }
}

/// Whether a read covers the place `quad`.
fn is_read(quad: &[[f32; 2]; 4], scans: &[Scan], barcodes: &[Detection]) -> bool {
    let mut reads = scans.iter().flat_map(|scan| &scan.barcodes).chain(barcodes);
    reads.any(|read| centre_inside(quad, &read.polygon) || centre_inside(&read.polygon, quad))
}

/// Reads the Micro QR symbols whose finder blurs away from their outlines: those of the
/// `blobs`, and of the ones that stand out on a copy of half the size, or only one of them
/// with `stop_after_first`.
fn read_outlined(
    pixels: &[u8],
    size: [usize; 2],
    blobs: &[Blob],
    stop_after_first: bool,
    scans: &[Scan],
    barcodes: &mut Vec<Detection>,
) {
    let blurred = || {
        let (width, height, smaller) = super::halved_frame(pixels, size[0], size[1]);
        let quads = find(&smaller, width, height, BLURRED);
        let quads = quads.iter().filter_map(Blob::square);
        let quads = quads.map(|quad| quad.map(|point| point.map(|v| 2. * v)));
        quads.collect::<Vec<_>>()
    };
    let quads = blobs.iter().filter_map(Blob::square);
    let mut tries = OUTLINE_TRIES;
    for quad in quads.chain(std::iter::once_with(blurred).flatten()) {
        if !is_read(&quad, scans, barcodes) {
            barcodes.extend(decode_outlined(pixels, size, &quad, &mut tries));
            if tries == 0 || stop_after_first && !barcodes.is_empty() {
                break;
            }
        }
    }
}

/// The symbols of one format on a crop of the given `size`.
fn read_crop(images: &mut Thresholds<'_>, size: [usize; 2], format: u64) -> Vec<Detection> {
    let pixels = images.gray();
    crate::matrix_frontend::with_parallel(false, || {
        let scan = scan_reader_with(pixels, size, format, 1, COMPILED_MODE, images);
        #[cfg(not(feature = "low"))]
        let scan = {
            let mut scan = scan;
            let retries = matrix_retries(pixels, size, format, &mut scan, &[]);
            let more = retries.into_iter().flat_map(|retry| retry.barcodes);
            scan.barcodes.extend(more);
            scan
        };
        let mut reads = scan.barcodes;
        // An Aztec Rune has so few modules that print can look like one.
        reads.retain(|read| format != AZTEC || !is_rune(&read.text));
        reads
    })
}

fn is_rune(text: &str) -> bool {
    text.len() == 3 && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::scan_reader;
    use crate::formats::upscale_tests::QR;
    use barcode_multiformat::numeric::{f32_u8, f32_usize, usize_f32};

    const SIDE: usize = 160;

    /// Micro QR version M3-M "abc".
    const MICRO: [&str; 15] = [
        "111111101010101",
        "100000101011011",
        "101110100101001",
        "101110100101010",
        "101110101100110",
        "100000100100111",
        "111111101101001",
        "000000001000110",
        "100000111110001",
        "011111000001011",
        "100110111111001",
        "010100101111010",
        "110111011111100",
        "010111111010111",
        "111110110000001",
    ];

    /// The symbol `rows` with modules of `size` pixels, blurred by a Gaussian of `sigma`
    /// pixels and turned by half a radian around `centre`.
    fn photo(rows: &[&str], size: f32, sigma: f32, centre: [f32; 2]) -> Vec<u8> {
        let (sin, cos) = 0.5_f32.sin_cos();
        let columns = usize_f32(rows[0].len());
        let module = |x: f32, y: f32| {
            let [x, y] = [x - centre[0], y - centre[1]];
            let column = (x * cos + y * sin) / size + columns / 2.;
            let row = (y * cos - x * sin) / size + usize_f32(rows.len()) / 2.;
            (0. ..columns).contains(&column)
                && (0. ..usize_f32(rows.len())).contains(&row)
                && rows[f32_usize(row)].as_bytes()[f32_usize(column)] == b'1'
        };
        // Six equal shares of the Gaussian.
        let part = |i: usize| [-1.38, -0.67, -0.21, 0.21, 0.67, 1.38][i] * sigma + 0.5;
        (0..SIDE * SIDE)
            .map(|i| {
                let (x, y) = (usize_f32(i % SIDE), usize_f32(i / SIDE));
                let dark = (0..36).filter(|k| module(x + part(k % 6), y + part(k / 6)));
                f32_u8(220. - 170. * usize_f32(dark.count()) / 36.)
            })
            .collect()
    }

    #[test]
    fn a_symbol_too_small_for_its_finder_patterns_reads_once() {
        let pixels = photo(&QR, 1.25, 0.5, [70., 90.]);
        let direct = scan_reader(&pixels, SIDE, SIDE, QR_CODE, 1);
        assert!(direct.barcodes.is_empty());
        let scan = read(&pixels, [SIDE; 2], QR_CODE | AZTEC, false, &[direct]);
        assert_eq!(scan.barcodes.len(), 1);
        assert_eq!(scan.barcodes[0].text, "TAPIRSCAN");
        let place = |axis: usize| scan.barcodes[0].polygon.iter().map(|p| p[axis] / 4.).sum();
        let [x, y]: [f32; 2] = [place(0), place(1)];
        assert!((x - 70.).abs() < 2. && (y - 90.).abs() < 2., "{x} {y}");
        let again = read(&pixels, [SIDE; 2], QR_CODE | AZTEC, false, &[scan]);
        assert!(again.barcodes.is_empty());
        let others = read(&pixels, [SIDE; 2], !QR_CODE, false, &[]);
        assert!(others.barcodes.is_empty());
    }

    #[test]
    fn two_symbols_that_touch_read_both() {
        let pair: Vec<String> = QR.iter().map(|row| format!("{row}0{row}")).collect();
        let pair: Vec<&str> = pair.iter().map(String::as_str).collect();
        let pixels = photo(&pair, 1.8, 0.5, [80., 80.]);
        let scan = read(&pixels, [SIDE; 2], QR_CODE | AZTEC, false, &[]);
        assert_eq!(scan.barcodes.len(), 2);
        let [a, b] = [0, 1].map(|i| &scan.barcodes[i]);
        assert!(!centre_inside(&a.polygon, &b.polygon));
        assert_eq!([&a.text, &b.text], ["TAPIRSCAN"; 2]);
    }

    #[test]
    fn a_blurred_micro_qr_symbol_reads_without_its_finder() {
        let pixels = photo(&MICRO, 3., 1.8, [70., 90.]);
        let direct = scan_reader(&pixels, SIDE, SIDE, MICRO_QR_CODE, 1);
        assert!(direct.barcodes.is_empty());
        let scan = read(&pixels, [SIDE; 2], MICRO_QR_CODE, false, &[direct]);
        assert_eq!(scan.barcodes.len(), 1);
        assert_eq!(scan.barcodes[0].text, "abc");
        let again = read(&pixels, [SIDE; 2], MICRO_QR_CODE, false, &[scan]);
        assert!(again.barcodes.is_empty());
        assert!(
            read(&pixels, [SIDE; 2], QR_CODE, false, &[])
                .barcodes
                .is_empty()
        );
    }

    #[test]
    fn only_one_blurred_symbol_is_read_if_one_suffices() {
        let [mut pixels, other] =
            [[45., 45.], [115., 115.]].map(|centre| photo(&MICRO, 3., 1.8, centre));
        for (pixel, other) in pixels.iter_mut().zip(other) {
            *pixel = other.min(*pixel);
        }
        for (stop_after_first, count) in [(false, 2), (true, 1)] {
            let scan = read(&pixels, [SIDE; 2], MICRO_QR_CODE, stop_after_first, &[]);
            assert_eq!(scan.barcodes.len(), count);
        }
    }
}
