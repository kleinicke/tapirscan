//! 2D symbols that the readers cannot locate: QR and Micro QR read from finder patterns seen
//! in the gray levels alone, small symbols from their outlines or on enlarged upright crops,
//! and larger Data Matrix symbols from their outlines on reduced copies.
use super::{Thresholds, centre_inside, matrix_retries, scan_reader_with};
use crate::Format;
use crate::multiformat::blurred_matrix::Reader;
use crate::multiformat::formats::{
    AZTEC, DATA_MATRIX, DOT_CODE, HAN_XIN, MAXI_CODE, MICRO_PDF417, MICRO_QR_CODE, QR_CODE,
    RMQR_CODE,
};
use crate::multiformat::qr_detect::{FinderTriple, decode_gray, finder_triples, gray_finders};
use crate::multiformat::regions::{Region, area};
use crate::multiformat::small_symbols::find;
use crate::multiformat::{Detection, Scan};
use crate::scanner::{Gray, ScanOptions, matrix_frontend};

/// The formats read on crops, in the order they are tried. rMQR reads from outlines alone.
const CROPPED: [u64; 8] = [
    QR_CODE,
    DATA_MATRIX,
    AZTEC,
    MICRO_QR_CODE,
    MAXI_CODE,
    HAN_XIN,
    DOT_CODE,
    MICRO_PDF417,
];
/// How many times longer than wide an rMQR Code is at least: 27 x 13 modules seen at an angle.
const SHORTEST_RMQR: f32 = 1.4;
/// Crops that may fail in a row in Low and in Medium: most textured blobs of ordinary photos
/// are print.
const PATIENCE: [usize; 2] = [1, 2];
/// The same on a sheet of equal symbols.
const SHEET_PATIENCE: [usize; 2] = [3, 6];
/// How many times more blobs may fail in a row to read from their outlines.
const OUTLINE_PATIENCE: usize = 2;
/// Outlines on a reduced copy that may fail in a row to read.
const COPY_PATIENCE: usize = 3;
/// Most outlines on reduced copies that look like a symbol, do not decode and are read again on
/// a crop.
const NEAR_MISSES: usize = 2;
/// Least short side of a reduced copy in pixels.
const SMALLEST_COPY: usize = 32;
/// Finder patterns found by their gray levels, or groups of three for QR, that may fail in a
/// row to read in Low and in Medium: on test photos the symbol's own are nearly always the
/// clearest.
const FINDER_PATIENCE: [usize; 2] = [6, 8];
/// Groups of three of about the same size and turn that may fail to read: on a sheet the
/// finder patterns of neighbours lie alike all over.
const ALIKE: usize = 2;
/// Most regions of unread QR Codes that are read from their gray levels.
const REGIONS: usize = 8;

/// Width, height and pixels of a reduced image.
type Reduced = (usize, usize, Vec<u8>);

/// Reads the textured blobs of the image that no read of `scans` covers in the `selected`
/// formats, or only one of them if `options` ask for no more.
pub(super) fn read(image: Gray<'_>, selected: u64, options: ScanOptions, scans: &[Scan]) -> Scan {
    let level = usize::from(options.effort.is_medium());
    let stop_after_first = options.stop_after_first;
    let mut formats: Vec<u64> = CROPPED
        .into_iter()
        .filter(|format| selected & format != 0)
        .collect();
    let blobs = if formats.is_empty() && selected & RMQR_CODE == 0 {
        Vec::new()
    } else {
        find(image.data, image.width, image.height)
    };
    let copies = if selected & (QR_CODE | MICRO_QR_CODE | DATA_MATRIX) == 0 {
        Vec::new()
    } else {
        reduced(image)
    };
    let mut barcodes = Vec::new();
    if selected & (QR_CODE | MICRO_QR_CODE) != 0 {
        barcodes = read_finders(image, &copies, selected, options, scans);
        if stop_after_first && !barcodes.is_empty() {
            return found(barcodes);
        }
    }
    // Failures in a row and the reader of the outlines, apart for slender blobs: most of them are
    // lines of print, which would use up the patience for the symbols beside them.
    let mut tries = [false, true].map(|_| (0, Reader::default()));
    for blob in blobs {
        let patience = if blob.on_sheet {
            SHEET_PATIENCE[level]
        } else {
            PATIENCE[level]
        };
        let (failures, outlined) = &mut tries[usize::from(blob.is_slender())];
        let fitting = if blob.is_slender() {
            selected & RMQR_CODE
        } else if blob.length() < SHORTEST_RMQR {
            selected & !RMQR_CODE
        } else {
            selected
        };
        // Of the less textured blobs only the outlines of these symbols are clear enough.
        let clear = if blob.textured {
            fitting
        } else if blob.is_dense() {
            fitting & (DATA_MATRIX | HAN_XIN | RMQR_CODE)
        } else {
            0
        };
        if *failures >= OUTLINE_PATIENCE * patience
            || clear == 0
            || is_read(&blob.quad, scans, &barcodes)
        {
            continue;
        }
        if let Some(read) = outlined.read(image, &blob, clear) {
            let is_alone = area(&read.polygon).abs() > 0.5 * area(&blob.quad).abs();
            barcodes.push(read);
            *failures = 0;
            if stop_after_first {
                break;
            }
            // The blob may hold two symbols that touch.
            if is_alone || !blob.textured {
                continue;
            }
        } else {
            *failures += 1;
            if *failures > patience || blob.upright || !blob.textured {
                continue;
            }
        }
        if fitting & !RMQR_CODE == 0 {
            continue;
        }
        let Some(crop) = blob.crop(image.data, image.width, image.height) else {
            continue;
        };
        let mut images = Thresholds::new(&crop.pixels, crop.width, crop.height);
        for index in 0..formats.len() {
            if fitting & formats[index] == 0 {
                continue;
            }
            let size = [crop.width, crop.height];
            let mut reads = read_crop(&mut images, size, formats[index], options);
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
            *failures = 0;
            break;
        }
        if stop_after_first && !barcodes.is_empty() {
            break;
        }
    }
    if selected & DATA_MATRIX != 0 && (barcodes.is_empty() || !stop_after_first) {
        read_larger(&copies, stop_after_first, scans, &mut barcodes);
    }
    found(barcodes)
}

/// Reads the `selected` ones of QR and Micro QR from the finder patterns that the gray levels
/// of the image and of its reduced `copies` show and that no read of `scans` covers, or only
/// one symbol if `options` ask for no more.
fn read_finders(
    image: Gray<'_>,
    copies: &[Reduced],
    selected: u64,
    options: ScanOptions,
    scans: &[Scan],
) -> Vec<Detection> {
    let patience = FINDER_PATIENCE[usize::from(options.effort.is_medium())];
    let halved = copies
        .iter()
        .map(|(width, height, copy)| Gray::new(copy, *width, *height));
    let images: Vec<_> = std::iter::once(image).chain(halved).collect();
    let mut finders = gray_finders(&images);
    finders.retain(|finder| !is_read(&[finder.center(); 4], scans, &[]));
    let mut barcodes = Vec::new();
    let mut reader = Reader::default();
    if selected & QR_CODE != 0 {
        let mut failures = 0;
        let mut failed: Vec<FinderTriple> = Vec::new();
        for triple in finder_triples(&finders) {
            let read = |&center: &[f32; 2]| is_read(&[center; 4], &[], &barcodes);
            let alike = |other: &&FinderTriple| triple.is_like(other);
            if triple.centers.iter().any(read) || failed.iter().filter(alike).count() == ALIKE {
                continue;
            }
            if let Some(read) = reader.read_between(image, &triple) {
                barcodes.push(read);
                if options.stop_after_first {
                    return barcodes;
                }
                failures = 0;
            } else {
                failures += 1;
                if failures == patience {
                    break;
                }
                failed.push(triple);
            }
        }
        let regions = scans.iter().flat_map(|scan| &scan.regions);
        let unread = regions.filter(|region| {
            region.format == Format::QrCode && !is_read(&region.polygon, scans, &barcodes)
        });
        let unread: Vec<_> = unread.take(REGIONS).collect();
        for region in unread {
            if is_read(&region.polygon, &[], &barcodes) {
                continue;
            }
            barcodes.extend(reader.read_within(image, &region.polygon));
            if options.stop_after_first && !barcodes.is_empty() {
                return barcodes;
            }
        }
    }
    if selected & MICRO_QR_CODE != 0 {
        let mut failures = 0;
        for finder in finders {
            if is_read(&[finder.center(); 4], &[], &barcodes) {
                continue;
            }
            if let Some(read) = decode_gray(image, &finder) {
                barcodes.push(read);
                if options.stop_after_first {
                    return barcodes;
                }
                failures = 0;
            } else {
                failures += 1;
                if failures == patience {
                    break;
                }
            }
        }
    }
    barcodes
}

/// Copies of the image, each of half the size of the one before.
fn reduced(image: Gray<'_>) -> Vec<Reduced> {
    let first = super::halved_frame(image.data, image.width, image.height);
    let copies = std::iter::successors(Some(first), |(width, height, copy)| {
        let more = *width.min(height) >= SMALLEST_COPY / 2;
        more.then(|| super::halved_frame(copy, *width, *height))
    });
    copies.collect()
}

/// Reads the Data Matrix symbols that are too large for an outline on the image, or whose
/// borders are cut there, on its `copies` of a quarter of its size and below, or only one of
/// them with `stop_after_first`. Outlines that look like a symbol but do not decode show where
/// the next larger copy has one: there its crop is read.
fn read_larger(
    copies: &[Reduced],
    stop_after_first: bool,
    scans: &[Scan],
    barcodes: &mut Vec<Detection>,
) {
    let mut outlined = Reader::default();
    let mut near_misses = Vec::new();
    let mut scale = 4.;
    for (index, (width, height, pixels)) in copies.iter().enumerate().skip(1) {
        if *width.min(height) < SMALLEST_COPY {
            break;
        }
        let mut failures = 0;
        for blob in find(pixels, *width, *height) {
            let quad = blob.quad.map(|point| point.map(|v| scale * v));
            if !blob.is_dense() || is_read(&quad, scans, barcodes) {
                continue;
            }
            if let Some(mut read) =
                outlined.read(Gray::new(pixels, *width, *height), &blob, DATA_MATRIX)
            {
                read.polygon = read.polygon.map(|point| point.map(|v| scale * v));
                barcodes.push(read);
                if stop_after_first {
                    return;
                }
                failures = 0;
            } else {
                let mut noted = near_misses.iter();
                if outlined.near_miss
                    && near_misses.len() < NEAR_MISSES
                    && !noted.any(|(_, _, noted)| centre_inside(&quad, noted))
                {
                    near_misses.push((&copies[index - 1], 0.5 * scale, quad));
                }
                failures += 1;
                if failures == COPY_PATIENCE {
                    break;
                }
            }
        }
        scale *= 2.;
    }
    for ((width, height, pixels), scale, quad) in near_misses {
        if is_read(&quad, &[], barcodes) {
            continue;
        }
        let polygon = quad.map(|point| point.map(|v| v / scale));
        let mut located = Scan {
            regions: vec![Region {
                format: Format::DataMatrix,
                polygon,
                localization_score: 1.,
                support: 1,
            }],
            ..Scan::default()
        };
        let size = [*width, *height];
        let retries = matrix_retries(pixels, size, DATA_MATRIX, &mut located, &[]);
        for mut read in retries.into_iter().flat_map(|retry| retry.barcodes) {
            read.polygon = read.polygon.map(|point| point.map(|v| scale * v));
            if !is_read(&read.polygon, scans, barcodes) {
                barcodes.push(read);
                if stop_after_first {
                    return;
                }
            }
        }
    }
}

fn found(barcodes: Vec<Detection>) -> Scan {
    Scan {
        barcodes,
        ..Scan::default()
    }
}

/// Whether a read covers the place `quad`.
fn is_read(quad: &[[f32; 2]; 4], scans: &[Scan], barcodes: &[Detection]) -> bool {
    let mut reads = scans.iter().flat_map(|scan| &scan.barcodes).chain(barcodes);
    reads.any(|read| centre_inside(quad, &read.polygon) || centre_inside(&read.polygon, quad))
}

/// The symbols of one format on a crop of the given `size`. The finder patterns of a small QR
/// or Micro QR Code show in the gray levels of the enlarged crop, if not in those of the image.
fn read_crop(
    images: &mut Thresholds<'_>,
    size: [usize; 2],
    format: u64,
    options: ScanOptions,
) -> Vec<Detection> {
    let (pixels, effort) = (images.gray(), options.effort);
    matrix_frontend::with_parallel(false, || {
        let mut scan = scan_reader_with(pixels, size, effort.request(format, 1), images);
        if effort.is_medium() {
            let retries = matrix_retries(pixels, size, format, &mut scan, &[]);
            let more = retries.into_iter().flat_map(|retry| retry.barcodes);
            scan.barcodes.extend(more);
        }
        let mut reads = scan.barcodes;
        if reads.is_empty() && format & (QR_CODE | MICRO_QR_CODE) != 0 {
            let image = Gray::new(pixels, size[0], size[1]);
            reads = read_finders(image, &reduced(image), format, options, &[]);
        }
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
    use crate::multiformat::numeric::{f32_u8, f32_usize, usize_f32};
    use crate::scanner::Effort;
    use crate::scanner::formats::scan_reader;
    use crate::scanner::formats::upscale_tests::QR;

    const SIDE: usize = 160;
    const ALL: ScanOptions = options(false);

    const fn options(stop_after_first: bool) -> ScanOptions {
        ScanOptions {
            effort: Effort::Medium,
            stop_after_first,
            include_regions: false,
            retain_diagnostics: false,
            parallel: false,
            partly_read: false,
        }
    }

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

    /// "TAPIRSCAN-DM-42".
    const MATRIX: [&str; 16] = [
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

    /// The symbol `rows` with modules of `size` pixels, blurred by a Gaussian of `sigma`
    /// pixels and turned by half a radian around `centre`.
    fn photo(rows: &[&str], size: f32, sigma: f32, centre: [f32; 2]) -> Vec<u8> {
        turned(rows, size, sigma, centre, (0.5, SIDE))
    }

    fn square(pixels: &[u8]) -> Gray<'_> {
        Gray::new(pixels, SIDE, SIDE)
    }

    /// The same turned by `angle` radians on a square image of this `width`.
    fn turned(
        rows: &[&str],
        size: f32,
        sigma: f32,
        centre: [f32; 2],
        (angle, width): (f32, usize),
    ) -> Vec<u8> {
        let (sin, cos) = angle.sin_cos();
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
        (0..width * width)
            .map(|i| {
                let (x, y) = (usize_f32(i % width), usize_f32(i / width));
                let dark = (0..36).filter(|k| module(x + part(k % 6), y + part(k / 6)));
                f32_u8(220. - 170. * usize_f32(dark.count()) / 36.)
            })
            .collect()
    }

    #[test]
    fn a_symbol_too_small_for_its_finder_patterns_reads_once() {
        let pixels = photo(&QR, 1.25, 0.5, [70., 90.]);
        let direct = scan_reader(&pixels, [SIDE; 2], Effort::Medium.request(QR_CODE, 1));
        assert!(direct.barcodes.is_empty());
        let scan = read(square(&pixels), QR_CODE | AZTEC, ALL, &[direct]);
        assert_eq!(scan.barcodes.len(), 1);
        assert_eq!(scan.barcodes[0].text, "TAPIRSCAN");
        let place = |axis: usize| scan.barcodes[0].polygon.iter().map(|p| p[axis] / 4.).sum();
        let [x, y]: [f32; 2] = [place(0), place(1)];
        assert!((x - 70.).abs() < 2. && (y - 90.).abs() < 2., "{x} {y}");
        let again = read(square(&pixels), QR_CODE | AZTEC, ALL, &[scan]);
        assert!(again.barcodes.is_empty());
        let others = read(square(&pixels), !QR_CODE, ALL, &[]);
        assert!(others.barcodes.is_empty());
    }

    #[test]
    fn a_blurred_code_too_large_for_an_outline_reads_between_its_finders() {
        let pixels = photo(&QR, 4.5, 2.9, [80., 80.]);
        let direct = scan_reader(&pixels, [SIDE; 2], Effort::Medium.request(QR_CODE, 1));
        assert!(direct.barcodes.is_empty());
        let scan = read(square(&pixels), QR_CODE | MICRO_QR_CODE, ALL, &[]);
        let texts: Vec<&str> = scan.barcodes.iter().map(|read| &read.text[..]).collect();
        assert_eq!(texts, ["TAPIRSCAN"]);
        let again = read(square(&pixels), QR_CODE | MICRO_QR_CODE, ALL, &[scan]);
        assert!(again.barcodes.is_empty());
        let others = read(square(&pixels), !QR_CODE, ALL, &[]);
        assert!(others.barcodes.is_empty());
    }

    #[test]
    fn every_blurred_code_of_a_sheet_reads() {
        const SHEET: usize = 320;
        let gap = "0".repeat(4);
        let four = |row: &&str| [*row; 4].join(&gap);
        let mut rows: Vec<String> = QR.iter().map(four).collect();
        rows.extend(std::iter::repeat_n("0".repeat(rows[0].len()), gap.len()));
        let mut sheet: Vec<&str> = rows
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .repeat(4);
        sheet.truncate(rows[0].len());
        let pixels = turned(&sheet, 3., 2., [160.; 2], (0., SHEET));
        for effort in [Effort::Low, Effort::Medium] {
            let options = ScanOptions { effort, ..ALL };
            let scan = read(Gray::new(&pixels, SHEET, SHEET), QR_CODE, options, &[]);
            assert_eq!(scan.barcodes.len(), 16);
            assert!(scan.barcodes.iter().all(|read| read.text == "TAPIRSCAN"));
        }
    }

    #[test]
    fn finder_patterns_seen_only_on_the_crop_place_a_symbol() {
        let pixels = turned(&QR, 1.1, 0.7, [70., 90.], (0.1, SIDE));
        let image = square(&pixels);
        assert!(read_finders(image, &reduced(image), QR_CODE, ALL, &[]).is_empty());
        let scan = read(image, QR_CODE, ALL, &[]);
        assert_eq!(scan.barcodes.len(), 1);
        assert_eq!(scan.barcodes[0].text, "TAPIRSCAN");
        let place = |axis: usize| scan.barcodes[0].polygon.iter().map(|p| p[axis] / 4.).sum();
        let [x, y]: [f32; 2] = [place(0), place(1)];
        assert!((x - 70.).abs() < 1. && (y - 90.).abs() < 1., "{x} {y}");
    }

    #[test]
    fn two_symbols_that_touch_read_both() {
        let pair: Vec<String> = QR.iter().map(|row| format!("{row}0{row}")).collect();
        let pair: Vec<&str> = pair.iter().map(String::as_str).collect();
        let pixels = photo(&pair, 1.8, 0.5, [80., 80.]);
        let scan = read(square(&pixels), QR_CODE | AZTEC, ALL, &[]);
        assert_eq!(scan.barcodes.len(), 2);
        let [a, b] = [0, 1].map(|i| &scan.barcodes[i]);
        assert!(!centre_inside(&a.polygon, &b.polygon));
        assert_eq!([&a.text, &b.text], ["TAPIRSCAN"; 2]);
    }

    #[test]
    fn a_blurred_micro_qr_symbol_reads_without_its_finder() {
        let pixels = photo(&MICRO, 3., 1.8, [70., 90.]);
        let direct = scan_reader(&pixels, [SIDE; 2], Effort::Medium.request(MICRO_QR_CODE, 1));
        assert!(direct.barcodes.is_empty());
        let scan = read(square(&pixels), MICRO_QR_CODE, ALL, &[direct]);
        assert_eq!(scan.barcodes.len(), 1);
        assert_eq!(scan.barcodes[0].text, "abc");
        let again = read(square(&pixels), MICRO_QR_CODE, ALL, &[scan]);
        assert!(again.barcodes.is_empty());
        assert!(read(square(&pixels), QR_CODE, ALL, &[]).barcodes.is_empty());
    }

    #[test]
    fn only_one_blurred_symbol_is_read_if_one_suffices() {
        let [mut pixels, other] =
            [[45., 45.], [115., 115.]].map(|centre| photo(&MICRO, 3., 1.8, centre));
        for (pixel, other) in pixels.iter_mut().zip(other) {
            *pixel = other.min(*pixel);
        }
        for (stop_after_first, count) in [(false, 2), (true, 1)] {
            let scan = read(
                square(&pixels),
                MICRO_QR_CODE,
                options(stop_after_first),
                &[],
            );
            assert_eq!(scan.barcodes.len(), count);
        }
    }

    #[test]
    fn lines_of_print_leave_the_patience_to_the_symbols() {
        const SHEET: usize = 200;
        let mut pixels = turned(&MATRIX, 1.5, 0.7, [100., 170.], (0.5, SHEET));
        // Lines five times longer than wide.
        let line: Vec<String> = MATRIX[2..14].iter().map(|row| row.repeat(4)).collect();
        let line: Vec<&str> = line.iter().map(String::as_str).collect();
        for at in 0..6 {
            let y = 14. + 23. * usize_f32(at);
            let print = turned(&line, 1.3, 0.5, [100., y], (0., SHEET));
            for (pixel, other) in pixels.iter_mut().zip(print) {
                *pixel = other.min(*pixel);
            }
        }
        for formats in [DATA_MATRIX, DATA_MATRIX | RMQR_CODE] {
            for effort in [Effort::Low, Effort::Medium] {
                let options = ScanOptions { effort, ..ALL };
                let scan = read(Gray::new(&pixels, SHEET, SHEET), formats, options, &[]);
                let texts: Vec<&str> = scan.barcodes.iter().map(|read| &read.text[..]).collect();
                assert_eq!(texts, ["TAPIRSCAN-DM-42"], "{formats:b} {effort:?}");
            }
        }
    }

    #[test]
    fn a_near_miss_on_a_reduced_copy_reads_from_a_crop_of_the_larger_one() {
        // The smaller copy shows the borders around other rows of data.
        let mut mixed = MATRIX;
        mixed[1..15].rotate_left(6);
        let half = |rows: &[&str]| (SIDE, SIDE, photo(rows, 3.2, 0.8, [80., 78.]));
        let small = turned(&mixed, 1.6, 0.5, [40., 39.], (0.5, SIDE / 2));
        let small = (SIDE / 2, SIDE / 2, small);
        let read = |copies: &[Reduced], scans: &[Scan]| {
            let mut barcodes = Vec::new();
            read_larger(copies, false, scans, &mut barcodes);
            barcodes
        };
        let copies = [half(&MATRIX), small.clone()];
        let reads = read(&copies, &[]);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "TAPIRSCAN-DM-42");
        let place = |axis: usize| reads[0].polygon.iter().map(|p| p[axis] / 8.).sum::<f32>();
        let [x, y] = [place(0), place(1)];
        assert!((x - 80.).abs() < 1. && (y - 78.).abs() < 1., "{x} {y}");
        assert!(read(&copies, &[found(reads)]).is_empty());
        assert!(read(&[half(&mixed), small], &[]).is_empty());
    }

    #[test]
    fn symbols_cut_by_a_line_read_on_a_reduced_copy() {
        // Two of them side by side, each with a light line across it.
        let mut photo = photo(&MATRIX, 5., 0.8, [80., 78.]);
        for (i, pixel) in photo.iter_mut().enumerate() {
            let (x, y) = (i % SIDE, i / SIDE);
            if (330..344).contains(&(3 * x + y)) {
                *pixel = 220;
            }
        }
        let pair: Vec<u8> = photo.chunks(SIDE).flat_map(|row| row.repeat(2)).collect();
        let image = Gray::new(&pair, 2 * SIDE, SIDE);
        let direct = scan_reader(
            &pair,
            [2 * SIDE, SIDE],
            Effort::Medium.request(DATA_MATRIX, 1),
        );
        assert!(direct.barcodes.is_empty());
        for (stop_after_first, count) in [(true, 1), (false, 2)] {
            let scan = read(image, DATA_MATRIX, options(stop_after_first), &[]);
            assert_eq!(scan.barcodes.len(), count);
            for read in &scan.barcodes {
                assert_eq!(read.text, "TAPIRSCAN-DM-42");
                let place = |axis: usize| read.polygon.iter().map(|p| p[axis] / 4.).sum::<f32>();
                let [x, y] = [place(0) % usize_f32(SIDE), place(1)];
                assert!((x - 80.).abs() < 2. && (y - 78.).abs() < 2., "{x} {y}");
            }
            let again = read(image, DATA_MATRIX, ALL, &[scan]);
            assert_eq!(again.barcodes.len(), 2 - count);
        }
        let others = read(image, !DATA_MATRIX, ALL, &[]);
        assert!(others.barcodes.is_empty());
    }
}
