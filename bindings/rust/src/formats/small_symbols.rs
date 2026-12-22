//! Small 2D symbols that the readers cannot locate, read on enlarged upright crops.
#[cfg(not(feature = "low"))]
use super::matrix_retries;
use super::{LOW, centre_inside, scan_reader};
use barcode_multiformat::formats::{AZTEC, DATA_MATRIX, MAXI_CODE, MICRO_QR_CODE, QR_CODE};
use barcode_multiformat::{Detection, Scan};

/// The formats read here, in the order they are tried.
const FORMATS: [u64; 5] = [QR_CODE, DATA_MATRIX, AZTEC, MICRO_QR_CODE, MAXI_CODE];
/// Crops that may fail in a row: most textured blobs of ordinary photos are print.
const PATIENCE: usize = if LOW { 1 } else { 2 };
/// The same on a sheet of equal symbols.
const SHEET_PATIENCE: usize = if LOW { 3 } else { 6 };

/// Reads the textured blobs of the image that no read of `scans` covers in the `selected`
/// formats, or only one of them with `stop_after_first`.
pub(super) fn read(
    pixels: &[u8],
    [width, height]: [usize; 2],
    selected: u64,
    stop_after_first: bool,
    scans: &[Scan],
) -> Scan {
    let mut barcodes: Vec<Detection> = Vec::new();
    let mut formats: Vec<u64> = FORMATS
        .into_iter()
        .filter(|format| selected & format != 0)
        .collect();
    let blobs = if formats.is_empty() {
        Vec::new()
    } else {
        barcode_multiformat::small_symbols::find(pixels, width, height)
    };
    let mut failures = 0;
    for blob in blobs {
        let patience = if blob.on_sheet {
            SHEET_PATIENCE
        } else {
            PATIENCE
        };
        let mut reads = scans
            .iter()
            .flat_map(|scan| &scan.barcodes)
            .chain(&barcodes);
        if failures >= patience
            || reads.any(|read| {
                centre_inside(&blob.quad, &read.polygon) || centre_inside(&read.polygon, &blob.quad)
            })
        {
            continue;
        }
        let Some(crop) = blob.crop(pixels, width, height) else {
            continue;
        };
        failures += 1;
        for index in 0..formats.len() {
            let mut reads = read_crop(&crop.pixels, [crop.width, crop.height], formats[index]);
            if reads.is_empty() {
                continue;
            }
            for read in &mut reads {
                read.polygon = read.polygon.map(|point| crop.to_image(point));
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
    Scan {
        barcodes,
        regions: Vec::new(),
        unfinished: false,
        lines: 0,
    }
}

/// The symbols of one format on a crop.
fn read_crop(pixels: &[u8], [width, height]: [usize; 2], format: u64) -> Vec<Detection> {
    crate::matrix_frontend::with_parallel(false, || {
        let scan = scan_reader(pixels, width, height, format, 1);
        #[cfg(not(feature = "low"))]
        let scan = {
            let mut scan = scan;
            let retries = matrix_retries(pixels, [width, height], format, &mut scan, &[]);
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
    use crate::formats::upscale_tests::QR;
    use barcode_multiformat::numeric::{f32_u8, f32_usize, usize_f32};

    const SIDE: usize = 160;

    /// The symbol at 1.2 pixels per module, turned by half a radian around `centre`.
    fn photo(centre: [f32; 2]) -> Vec<u8> {
        let (sin, cos) = 0.5_f32.sin_cos();
        let module = |x: f32, y: f32| {
            let [x, y] = [x - centre[0], y - centre[1]];
            let [column, row] =
                [x * cos + y * sin, y * cos - x * sin].map(|v| v / 1.2 + usize_f32(QR.len()) / 2.);
            let inside = |v: f32| (0. ..usize_f32(QR.len())).contains(&v);
            inside(column)
                && inside(row)
                && QR[f32_usize(row)].as_bytes()[f32_usize(column)] == b'1'
        };
        let part = |i: usize| (usize_f32(i) + 0.5) / 6.;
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
        let pixels = photo([70., 90.]);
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
}
