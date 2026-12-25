pub mod addon_profile;
pub mod australia_post;
pub mod aztec;
pub mod aztec_detect;
pub mod bar_patches;
pub mod binarization;
mod bit_reader;
pub(crate) mod blur;
pub mod blurred_matrix;
mod clusters;
pub mod code11;
pub mod component_geometry;
pub mod composite;
pub mod databar;
pub mod databar_gray;
pub mod databar_limited;
mod databar_tables;
pub mod datamatrix;
pub mod dm_detect;
pub mod dm_gray;
pub mod dotcode;
pub mod dotcode_detect;
pub mod encoding;
mod encoding_tables;
pub mod expanded;
pub mod fast_profile;
mod finder_budget;
pub mod formats;
pub mod four_state;
pub mod gray_ean;
pub mod gray_linear;
pub mod gs1;
pub mod han_xin;
pub mod han_xin_detect;
mod han_xin_tables;
mod industrial25;
pub mod intelligent_mail;
pub mod japan_post;
pub mod kix;
pub mod korea_post;
mod light;
pub mod linear;
mod linear_geometry;
mod linear_tables;
pub mod mailmark;
pub mod matrix_readers;
pub mod maxicode;
pub mod maxicode_detect;
mod maxicode_tables;
pub mod micro_pdf417_detect;
mod micro_pdf417_tables;
pub mod micro_qr;
mod module_fit;
#[doc(hidden)]
pub mod numeric;
pub mod outline;
mod paper;
mod patches;
pub mod pdf417;
mod pdf417_tables;
pub mod pdf_localize;
pub mod pharmacode;
pub mod postal;
mod postal_gray;
mod postal_strip;
mod postal_tables;
pub mod postnet;
pub mod qr;
pub mod qr_detect;
pub mod qr_enhance;
pub mod qr_frontend;
mod qr_tables;
pub mod reed_prime;
pub mod reed_solomon;
pub mod regions;
mod resample;
pub mod rm4scc;
pub mod rmqr;
mod rmqr_tables;
mod row_sweep;
pub mod sampling;
pub mod shear;
pub mod small_symbols;
pub mod stripes;
pub mod syntax;
mod telepen;
pub mod two_of_five;
use crate::Format;
use crate::multiformat::numeric::{f32_u8, usize_f32, usize_u32};
use crate::multiformat::syntax::Syntax;
use serde::Serialize;

/// The formats of this build: all, or EAN and UPC alone in the web package's `retail.wasm`. Masks
/// are cut to it where a scan picks its readers, so that the compiler leaves out the others.
pub const BUILT: u64 = if cfg!(tapirscan_retail) {
    formats::RETAIL_MASK
} else {
    u64::MAX
};
/// Whether the readers of the other formats are left out.
pub const RETAIL_ONLY: bool = BUILT & !formats::RETAIL_MASK == 0;

/// Largest accepted image side, in pixels.
pub const MAX_IMAGE_SIDE: usize = 65_535;
/// Largest accepted image area, in pixels: 256 megapixels.
pub const MAX_IMAGE_PIXELS: usize = 256 * 1024 * 1024;
/// Largest accepted pixel-buffer layout, in bytes: 1 GiB.
pub const MAX_IMAGE_BYTES: usize = 1024 * 1024 * 1024;

/// One symbol in a structured-append sequence; index is one-based. Assembly is
/// deliberately left to callers because distinct frames can contain repeats.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct StructuredAppend {
    pub index: usize,
    pub count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parity: Option<u8>,
}
#[derive(Clone)]
pub struct Detection {
    /// The outline combines decoded rows, rather than one continuous barcode profile.
    pub assembled_rows: bool,
    /// Decoded payload bytes before character-set interpretation, when available.
    pub bytes: Option<Vec<u8>>,
    pub structured_append: Option<StructuredAppend>,
    pub reader_initialization: bool,
    /// The GS1 linkage flag of a `DataBar` symbol: a 2D component belongs to it.
    pub linked: bool,
    pub codabar_start_stop: Option<&'static str>,
    pub format: Format,
    pub text: String,
    pub polygon: [[f32; 2]; 4],
    pub support: usize,
    pub error: f32,
    pub syntax: Syntax,
}
impl Detection {
    /// A symbol that states nothing beyond its `text`.
    pub fn new(
        format: Format,
        text: String,
        polygon: [[f32; 2]; 4],
        support: usize,
        error: f32,
    ) -> Self {
        Self {
            assembled_rows: false,
            bytes: None,
            structured_append: None,
            reader_initialization: false,
            linked: false,
            codabar_start_stop: None,
            format,
            text,
            polygon,
            support,
            error,
            syntax: Syntax::Plain,
        }
    }
    /// The symbol with the corners `polygon` whose bars hold the decoded `read`.
    pub fn from_linear(read: linear::Read, polygon: [[f32; 2]; 4], support: usize) -> Self {
        Self {
            reader_initialization: read.reader_initialization,
            linked: read.linked,
            codabar_start_stop: read.codabar_start_stop,
            syntax: read.syntax,
            ..Self::new(read.format, read.text, polygon, support, read.error)
        }
    }
    /// The symbol of `format` with the corners `polygon` that holds the decoded `read`.
    pub fn from_payload(
        format: Format,
        read: qr::Payload,
        polygon: [[f32; 2]; 4],
        support: usize,
    ) -> Self {
        Self {
            bytes: Some(read.bytes),
            structured_append: read.structured_append,
            reader_initialization: read.reader_initialization,
            syntax: read.syntax,
            ..Self::new(
                format,
                read.text,
                polygon,
                support,
                usize_f32(read.corrected),
            )
        }
    }
}
/// What a scan of a frame found.
#[derive(Default)]
pub struct Scan {
    pub barcodes: Vec<Detection>,
    pub regions: Vec<regions::Region>,
    pub unfinished: bool,
}
impl Scan {
    /// The distinct ones of `reads`, strongest first, and the regions that none of them covers.
    pub fn of(mut reads: Vec<Detection>, regions: regions::Regions, limited: bool) -> Self {
        linear_geometry::distinct(&mut reads);
        suppress_itf_fragments(&mut reads);
        let (regions, too_many) = regions.finish(&reads);
        Self {
            barcodes: reads,
            regions,
            unfinished: limited || too_many,
        }
    }
}
fn histogram(row: &[u8]) -> [usize; 256] {
    let mut hist = [0usize; 256];
    if row.len() >= 512 {
        // Independent counters avoid a serial load/store chain on broad flat
        // backgrounds. Eight 32-bit lanes fed from one 64-bit load are the
        // fastest form in WebAssembly; blocks keep every lane below 2^32.
        for block in row.chunks(1 << 30) {
            let mut lanes = [[0u32; 256]; 8];
            let (chunks, remainder) = block.as_chunks::<8>();
            for pixels in chunks {
                let word = u64::from_le_bytes(*pixels);
                for (lane, byte) in lanes.iter_mut().zip(word.to_le_bytes()) {
                    lane[usize::from(byte)] += 1;
                }
            }
            for (value, count) in hist.iter_mut().enumerate() {
                *count += lanes.iter().map(|lane| lane[value] as usize).sum::<usize>();
            }
            for &value in remainder {
                hist[usize::from(value)] += 1;
            }
        }
    } else {
        for &v in row {
            hist[usize::from(v)] += 1;
        }
    }
    hist
}

fn threshold(row: &[u8], mode: usize) -> Vec<bool> {
    let mut bits = Vec::with_capacity(row.len());
    threshold_into(row, mode, &mut bits);
    bits
}
fn threshold_into(row: &[u8], mode: usize, bits: &mut Vec<bool>) {
    bits.clear();
    bits.reserve(row.len());
    if mode == 0 {
        let hist = histogram(row);
        let cut = binarization::otsu_cut_or(&hist, row.len(), 128);
        // The cut is a histogram bin; comparing bytes lets the loop vectorize.
        let cut = u8::try_from(cut).expect("histogram has 256 bins");
        bits.extend(row.iter().map(|&v| v <= cut));
    } else {
        let radius = if mode == 1 { 24 } else { 64 };
        adaptive_threshold_into(row, radius, bits);
    }
}
fn adaptive_threshold_into(row: &[u8], radius: usize, bits: &mut Vec<bool>) {
    if row.is_empty() {
        return;
    }
    // A short row has no fixed-size interior. Use the expanding / shrinking
    // window recurrence instead; such rows are bounded by the radius.
    if row.len() <= radius * 2 + 1 {
        let mut sum: u32 = row.iter().take(radius + 1).map(|&v| u32::from(v)).sum();
        let mut count: u32 = row.iter().take(radius + 1).map(|_| 1).sum();
        for (i, &v) in row.iter().enumerate() {
            if i > radius {
                sum -= u32::from(row[i - radius - 1]);
                count -= 1;
            }
            if i > 0 && i + radius < row.len() {
                sum += u32::from(row[i + radius]);
                count += 1;
            }
            bits.push((u32::from(v) + 3) * count < sum);
        }
        return;
    }
    let mut sum: u32 = row[..=radius].iter().map(|&v| u32::from(v)).sum();
    let mut count = usize_u32(radius + 1);
    bits.push((u32::from(row[0]) + 3) * count < sum);
    for i in 1..=radius {
        sum += u32::from(row[i + radius]);
        count += 1;
        bits.push((u32::from(row[i]) + 3) * count < sum);
    }
    // The interior compares each pixel with its full window. Prefix sums make the
    // windows independent of each other, so the comparison loop vectorizes. They wrap
    // on very long rows, but each window's difference stays exact: it is below 2^32.
    let width = usize_u32(radius * 2 + 1);
    PREFIX.with_borrow_mut(|prefix| {
        prefix.clear();
        prefix.reserve(row.len() + 1);
        let mut total = 0u32;
        prefix.push(0);
        prefix.extend(row.iter().map(|&v| {
            total = total.wrapping_add(u32::from(v));
            total
        }));
        let interior = radius + 1..row.len() - radius;
        let upper = &prefix[interior.start + radius + 1..=interior.end + radius];
        let lower = &prefix[interior.start - radius..interior.end - radius];
        bits.extend(
            row[interior]
                .iter()
                .zip(upper.iter().zip(lower))
                .map(|(&v, (&hi, &lo))| (u32::from(v) + 3) * width < hi.wrapping_sub(lo)),
        );
        sum = prefix[row.len()].wrapping_sub(prefix[row.len() - 2 * radius - 1]);
    });
    count = width;
    for i in row.len() - radius..row.len() {
        sum -= u32::from(row[i - radius - 1]);
        count -= 1;
        bits.push((u32::from(row[i]) + 3) * count < sum);
    }
}
thread_local! {
    /// Prefix sums of the row being thresholded, reused across rows.
    static PREFIX: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
}
#[cfg(test)]
fn runs(bits: &[bool]) -> (Vec<f32>, Vec<usize>) {
    let mut widths = Vec::new();
    let mut offsets = Vec::new();
    runs_into(bits, &mut widths, &mut offsets);
    (widths, offsets)
}
fn runs_into(bits: &[bool], widths: &mut Vec<f32>, offsets: &mut Vec<usize>) {
    widths.clear();
    offsets.clear();
    transition_offsets_into(bits, offsets);
    widths.extend(offsets.windows(2).map(|pair| usize_f32(pair[1] - pair[0])));
}

// Reversing a binary row reverses its run lengths and reflects every boundary.
// Keep boundary arithmetic integer-exact before downstream floating sampling.
fn reverse_runs(widths: &mut [f32], offsets: &mut [usize], length: usize) {
    widths.reverse();
    offsets.reverse();
    for offset in offsets {
        *offset = length - *offset;
    }
}

fn run_offsets(bits: &[bool]) -> Vec<usize> {
    let mut offsets = Vec::new();
    run_offsets_into(bits, &mut offsets);
    offsets
}
fn run_offsets_into(bits: &[bool], offsets: &mut Vec<usize>) {
    transition_offsets_into(bits, offsets);
    if bits.is_empty() {
        offsets.push(0);
    }
}
#[cfg(test)]
thread_local! {
    /// Pixel reads of the bounded finder loops on this thread, for work-bound tests.
    static FINDER_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// Count finder pixel reads for the work-bound tests; a no-op outside tests.
#[inline]
pub(crate) fn count_finder_work(reads: usize) {
    #[cfg(test)]
    FINDER_WORK.with(|work| work.set(work.get() + reads));
    #[cfg(not(test))]
    let _ = reads;
}
/// Finder pixel reads counted on this thread since the previous call.
#[cfg(test)]
pub(crate) fn take_finder_work() -> usize {
    FINDER_WORK.with(std::cell::Cell::take)
}
/// The offsets where `bits` changes value, between a leading 0 and the length.
///
/// Rows are read 64 pixels at a time as one word, and only its changes are visited.
pub fn transition_offsets_into(bits: &[bool], offsets: &mut Vec<usize>) {
    offsets.clear();
    offsets.push(0);
    let (Some(&first), Some(&last)) = (bits.first(), bits.last()) else {
        return;
    };
    let (blocks, rest) = bits.as_chunks::<64>();
    // The rest is filled up with the last pixel, which adds no change.
    let mut end = [last; 64];
    end[..rest.len()].copy_from_slice(rest);
    let mut previous = u64::from(first);
    for (i, block) in blocks.iter().chain([&end]).enumerate() {
        let eights = block.as_chunks::<8>().0;
        let word = eights.iter().rev().fold(0, |word, eight| {
            // The product holds the lowest bits of the eight bytes in its top byte.
            let eight = u64::from_le_bytes(eight.map(u8::from));
            word << 8 | eight.wrapping_mul(0x0102_0408_1020_4080) >> 56
        });
        let mut changes = word ^ (word << 1 | previous);
        previous = word >> 63;
        if changes != 0 {
            offsets.extend((0..changes.count_ones()).map(|_| {
                let at = 64 * i + changes.trailing_zeros() as usize;
                changes &= changes - 1;
                at
            }));
        }
    }
    offsets.push(bits.len());
}
/// The widths in modules of the runs `r`, each at most `widest` and `units` in all. The runs
/// furthest from their rounded width make up for a sum that is up to two modules off.
pub(crate) fn module_widths<const N: usize>(r: &[f32], units: u8, widest: u8) -> Option<[u8; N]> {
    let r: &[f32; N] = r.first_chunk()?;
    let module = r.iter().sum::<f32>() / f32::from(units);
    if module < linear::MIN_MODULE {
        return None;
    }
    let exact = r.map(|run| run / module);
    let mut widths = exact.map(|width| f32_u8(width.round().clamp(1., f32::from(widest))));
    let mut sum: u8 = widths.iter().sum();
    if sum.abs_diff(units) > 2 {
        return None;
    }
    while sum != units {
        let add = sum < units;
        let off = |i: usize| {
            let wider = exact[i] - f32::from(widths[i]);
            if add { wider } else { -wider }
        };
        let i = (0..N)
            .filter(|&i| {
                if add {
                    widths[i] < widest
                } else {
                    widths[i] > 1
                }
            })
            .max_by(|&a, &b| off(a).total_cmp(&off(b)))?;
        if add {
            widths[i] += 1;
            sum += 1;
        } else {
            widths[i] -= 1;
            sum -= 1;
        }
    }
    Some(widths)
}
#[cfg(test)]
fn refined_runs(bits: &[bool], row: &[u8], reverse: bool) -> (Vec<f32>, Vec<usize>) {
    refine_run_offsets(run_offsets(bits), row, reverse)
}
#[inline]
fn refined_edge(i: usize, row: &[u8], reverse: bool) -> f32 {
    if i == 0 || i == row.len() {
        return usize_f32(i);
    }
    let pixel = |i: usize| f32::from(row[if reverse { row.len() - 1 - i } else { i }]);
    let mut low = 255f32;
    let mut high = 0f32;
    for j in i.saturating_sub(2)..(i + 2).min(row.len()) {
        low = low.min(pixel(j));
        high = high.max(pixel(j));
    }
    let a = pixel(i - 1);
    let b = pixel(i);
    let frac = if (b - a).abs() > 1. {
        ((f32::midpoint(low, high) - a) / (b - a)).clamp(0., 1.)
    } else {
        0.5
    };
    usize_f32(i) - 0.5 + frac
}
fn refine_run_offsets(offsets: Vec<usize>, row: &[u8], reverse: bool) -> (Vec<f32>, Vec<usize>) {
    let mut widths = Vec::with_capacity(offsets.len() - 1);
    refine_run_offsets_into(&offsets, row, reverse, &mut widths);
    (widths, offsets)
}
fn refine_run_offsets_into(offsets: &[usize], row: &[u8], reverse: bool, widths: &mut Vec<f32>) {
    widths.clear();
    widths.reserve(offsets.len().saturating_sub(1));
    let mut last_edge = 0.;
    for &i in offsets.iter().skip(1).take(offsets.len().saturating_sub(2)) {
        let edge = refined_edge(i, row, reverse);
        widths.push(edge - last_edge);
        last_edge = edge;
    }
    widths.push(usize_f32(row.len()) - last_edge);
}
/// Whose retry limits the detectors of a scan take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetectorMode {
    /// A scanner mode: 0 Low, 1 and above Medium.
    Scanner(usize),
    #[allow(dead_code, reason = "Low built alone does not use it.")]
    /// The scanner's crops of fair-border Data Matrix regions. A fair region comes from
    /// the dark-on-light thresholds (light-on-dark candidates record clean borders only),
    /// so its crop searches those with Medium's limits. For a Data Matrix-only mask.
    FairDataMatrixCrop,
    #[allow(dead_code, reason = "Low built alone does not use it.")]
    /// Medium's copy of a frame without a read, of its darkest pixels. The copy is small and
    /// mostly texture: it searches the dark-on-light thresholds, retries its eight
    /// best-ranked candidates with more grayscale attempts and reads no crops of its
    /// own, which cost as much as the rest of the copy and read little. For a Data
    /// Matrix-only mask.
    JoinedDataMatrixCopy,
    #[allow(dead_code, reason = "Low built alone does not use it.")]
    /// Medium's small copy of a frame without a read, searched for dark `MaxiCode` symbols with
    /// one threshold that follows the gray levels closely. For a `MaxiCode`-only mask.
    CloseMaxiCode,
}

impl DetectorMode {
    /// The scanner mode whose limits the readers without modes of their own take; the retries
    /// belong to Medium's.
    pub const fn scanner(self) -> usize {
        match self {
            Self::Scanner(mode) => mode,
            Self::FairDataMatrixCrop | Self::JoinedDataMatrixCopy | Self::CloseMaxiCode => 1,
        }
    }
}

/// [`scan_with_images`] with its own thresholds and `effort` as its mode.
#[cfg(test)]
fn scan(image: &[u8], width: usize, height: usize, mask: u64, effort: usize) -> Scan {
    let mut binary_images = binarization::Images::new(image, width, height);
    let mode = DetectorMode::Scanner(effort);
    let request = Request { mask, effort, mode };
    scan_with_images(image, width, height, request, &mut binary_images)
}

/// What [`scan_with_images`] looks for in a frame, and how hard.
#[derive(Clone, Copy)]
pub struct Request {
    pub mask: u64,
    pub effort: usize,
    pub mode: DetectorMode,
}

/// Scan a row-major grayscale image as `request` asks, with a threshold cache of the
/// same `image` that other readers of the frame share. Thresholds are
/// deterministic, so the scan equals one with a fresh cache.
pub fn scan_with_images(
    image: &[u8],
    width: usize,
    height: usize,
    request: Request,
    binary_images: &mut binarization::Images<'_>,
) -> Scan {
    if width == 0 || height == 0 || width.checked_mul(height).is_none_or(|n| n > image.len()) {
        return Scan::default();
    }
    let mask = request.mask & BUILT;
    let (mut reads, limited, mut regions) = if mask & !formats::LINEAR_MASK == 0 {
        Default::default()
    } else {
        let readers = matrix_readers::selected(mask);
        matrix_readers::read_all(&readers, request, false, binary_images)
    };
    // EAN and UPC are read in found boxes instead.
    if !RETAIL_ONLY && mask & formats::LINEAR_MASK != 0 {
        let size = [width, height];
        reads.splice(..0, row_sweep::read(image, size, mask, &mut regions));
    }
    Scan::of(reads, regions, limited)
}

#[cfg(test)]
mod image_safety_tests {
    use super::formats::{LINEAR_MASK, MATRIX_MASK, QR_CODE};
    use super::qr_frontend;

    #[test]
    fn all_readers_accept_small_and_random_valid_buffers() {
        let mut state = 0x9026_0913_u32;
        for case in 0..96 {
            let w = if case < 16 {
                case % 4 + 1
            } else {
                17 + case * 13 % 91
            };
            let h = if case < 16 {
                case / 4 + 1
            } else {
                13 + case * 17 % 97
            };
            let pixels: Vec<u8> = (0..w * h)
                .map(|i| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    match case % 4 {
                        0 => (state >> 24) as u8,
                        1 => {
                            if state & 4 == 0 {
                                0
                            } else {
                                255
                            }
                        }
                        2 if (i / w / 3 + i % w / 5) % 2 == 0 => 0,
                        _ => 255,
                    }
                })
                .collect();
            let others = (LINEAR_MASK | MATRIX_MASK) & !QR_CODE;
            for scan in [
                super::scan(&pixels, w, h, others, 1),
                qr_frontend::scan_with_effort(&pixels, w, h, 1),
            ] {
                let reads = scan.barcodes.iter().map(|read| read.polygon);
                let mut polygons = reads.chain(scan.regions.iter().map(|region| region.polygon));
                assert!(polygons.all(|polygon| polygon.iter().flatten().all(|p| p.is_finite())));
            }
        }
    }
}

#[cfg(test)]
mod threshold_tests {
    #[test]
    fn transition_offsets_match_a_pixel_by_pixel_scan() {
        let mut seed = 99_u32;
        // Lengths around the word size; densities from flat to a change at every pixel.
        for length in [0, 1, 2, 8, 9, 63, 64, 65, 127, 128, 129, 1025, 4100] {
            for density in [0, 1, 20, 300, 700, 1000, 1001] {
                let mut value = false;
                let bits: Vec<bool> = (0..length)
                    .map(|_| {
                        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        value ^= density > 1000 || (seed >> 16) % 1000 < density;
                        value
                    })
                    .collect();
                let mut expected = vec![0];
                expected.extend((1..length).filter(|&i| bits[i] != bits[i - 1]));
                if length > 0 {
                    expected.push(length);
                }
                let mut offsets = vec![7; 3];
                super::transition_offsets_into(&bits, &mut offsets);
                assert_eq!(offsets, expected, "length {length}, density {density}");
            }
        }
    }

    #[test]
    fn reflected_runs_match_reextracting_reversed_pixels() {
        let mut seed = 1487_u32;
        for length in [0, 1, 2, 9, 31, 128, 2049] {
            for kind in 0..4 {
                let mut bits: Vec<bool> = (0..length)
                    .map(|i| {
                        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        match kind {
                            0 => seed >> 31 != 0,
                            1 => i % 17 < 8,
                            2 => true,
                            _ => false,
                        }
                    })
                    .collect();
                let (mut widths, mut offsets) = super::runs(&bits);
                super::reverse_runs(&mut widths, &mut offsets, length);
                bits.reverse();
                assert_eq!((widths, offsets), super::runs(&bits));
            }
        }
    }
    use super::{runs, runs_into, threshold, threshold_into};

    #[test]
    fn reusable_threshold_and_run_buffers_match_allocating_wrappers() {
        let mut state = 0x0050_0511_u32;
        let mut bits_buffer = Vec::new();
        let mut widths_buffer = Vec::new();
        let mut offsets_buffer = Vec::new();
        for length in [0, 1, 2, 7, 24, 65, 257, 4097, 65, 2, 0, 257] {
            let row: Vec<u8> = (0..length)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    state.to_be_bytes()[0]
                })
                .collect();
            for mode in 0..3 {
                let expected = threshold(&row, mode);
                threshold_into(&row, mode, &mut bits_buffer);
                assert_eq!(bits_buffer, expected);
                let expected_runs = runs(&bits_buffer);
                runs_into(&bits_buffer, &mut widths_buffer, &mut offsets_buffer);
                assert_eq!(
                    (&widths_buffer, &offsets_buffer),
                    (&expected_runs.0, &expected_runs.1)
                );
            }
        }
    }

    fn reference(row: &[u8], radius: usize) -> Vec<bool> {
        row.iter()
            .enumerate()
            .map(|(i, &pixel)| {
                let window = &row[i.saturating_sub(radius)..(i + radius + 1).min(row.len())];
                let sum: u64 = window.iter().map(|&value| u64::from(value)).sum();
                (u64::from(pixel) + 3) * u64::try_from(window.len()).unwrap() < sum
            })
            .collect()
    }

    #[test]
    fn adaptive_windows_match_reference_at_edges_and_on_noisy_rows() {
        let mut state = 0x9026_0913_u32;
        for length in [0, 1, 2, 23, 24, 25, 48, 49, 63, 64, 65, 128, 129, 257, 4097] {
            let noise: Vec<u8> = (0..length)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    state.to_be_bytes()[0]
                })
                .collect();
            for row in [noise, vec![0; length], vec![127; length], vec![255; length]] {
                for (mode, radius) in [(1, 24), (2, 64)] {
                    assert_eq!(threshold(&row, mode), reference(&row, radius));
                }
            }
        }
    }

    #[test]
    fn adaptive_sum_does_not_overflow_on_long_bright_rows() {
        // A u32 prefix sum overflows at this length. Each local window
        // still sums to <= 32,895.
        let length = usize::try_from(u32::MAX / 255).unwrap() + 2;
        let row = vec![255; length];
        assert!(threshold(&row, 1).iter().all(|&black| !black));
    }
}

#[cfg(test)]
mod qr_speed_regressions {
    #[test]
    fn histogram_lanes_match_scalar_counts_across_admission_and_tail_boundaries() {
        let mut state = 0xa511_e9b3_u32;
        for size in [0, 1, 2047, 2048, 2049, 2050, 2051, 4095, 4096, 65_537] {
            let mut input = vec![0_u8; size];
            for pixel in &mut input {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *pixel = state.to_le_bytes()[3];
            }
            let mut reference = [0_usize; 256];
            for &pixel in &input {
                reference[usize::from(pixel)] += 1;
            }
            assert_eq!(super::histogram(&input), reference);
            input.fill(255);
            let mut constant = [0_usize; 256];
            constant[255] = size;
            assert_eq!(super::histogram(&input), constant);
        }
    }
    #[test]
    fn local_prefix_wrap_is_exact_on_a_wide_bright_image() {
        let width = 520_000;
        let height = 33;
        let image = vec![255_u8; width * height];
        // The full row prefix exceeds u32; every 33x33 local sum still fits.
        let threshold = super::qr_detect::binarize(&image, width, height);
        assert_eq!(threshold.len(), image.len());
        assert!(threshold.iter().all(|&bit| !bit));
    }
}

/// A strong full ITF read can explain a weak shorter fragment of the same bars.
/// Require both numeric-pair alignment and an almost-contained, parallel region.
fn suppress_itf_fragments(reads: &mut Vec<Detection>) {
    let mut keep = vec![true; reads.len()];
    for (i, short) in reads.iter().enumerate() {
        if short.format != Format::Itf {
            continue;
        }
        for long in reads.iter() {
            if long.format != Format::Itf
                || long.text.len() <= short.text.len()
                || long.support < short.support.saturating_mul(2)
                || !long
                    .text
                    .match_indices(&short.text)
                    .any(|(at, _)| at % 2 == 0)
            {
                continue;
            }
            let origin = long.polygon[0];
            let axis = [
                long.polygon[1][0] - origin[0],
                long.polygon[1][1] - origin[1],
            ];
            let side = [
                long.polygon[3][0] - origin[0],
                long.polygon[3][1] - origin[1],
            ];
            let determinant = axis[0] * side[1] - axis[1] * side[0];
            if determinant.abs() < 1. {
                continue;
            }
            let short_axis = [
                short.polygon[1][0] - short.polygon[0][0],
                short.polygon[1][1] - short.polygon[0][1],
            ];
            let lengths = axis[0].hypot(axis[1]) * short_axis[0].hypot(short_axis[1]);
            if (axis[0] * short_axis[0] + axis[1] * short_axis[1]).abs() < lengths * 0.98 {
                continue;
            }
            // Corner slack describes uncertain bounds of the same bars. It
            // must not absorb a separate symbol outside the actual long band.
            let center = short.polygon.iter().fold([0_f32; 2], |sum, point| {
                [sum[0] + point[0] * 0.25, sum[1] + point[1] * 0.25]
            });
            let x = center[0] - origin[0];
            let y = center[1] - origin[1];
            let center_u = (x * side[1] - y * side[0]) / determinant;
            let center_v = (axis[0] * y - axis[1] * x) / determinant;
            if !(0.0..=1.0).contains(&center_u) || !(0.0..=1.0).contains(&center_v) {
                continue;
            }
            let inside = short.polygon.iter().all(|p| {
                let x = p[0] - origin[0];
                let y = p[1] - origin[1];
                let u = (x * side[1] - y * side[0]) / determinant;
                let v = (axis[0] * y - axis[1] * x) / determinant;
                (-0.03..=1.03).contains(&u) && (-0.08..=1.08).contains(&v)
            });
            if inside {
                keep[i] = false;
                break;
            }
        }
    }
    let mut index = 0;
    reads.retain(|_| {
        let retained = keep[index];
        index += 1;
        retained
    });
}

#[cfg(test)]
mod itf_fragment_tests {
    use super::{Detection, suppress_itf_fragments};
    use crate::Format;

    #[test]
    fn a_nearby_thin_symbol_is_not_a_fragment_of_the_long_one() {
        let read = |text: &str, top, bottom, support| {
            let polygon = [[0., top], [100., top], [100., bottom], [0., bottom]];
            Detection::new(Format::Itf, text.into(), polygon, support, 0.)
        };
        let long = read("123456789012", 0., 120., 60);
        let mut adjacent = vec![long.clone(), read("345678", 122., 128., 3)];
        suppress_itf_fragments(&mut adjacent);
        assert_eq!(adjacent.len(), 2);
        let mut contained = vec![long, read("345678", 30., 60., 3)];
        suppress_itf_fragments(&mut contained);
        assert_eq!(contained.len(), 1);
        assert_eq!(contained[0].text, "123456789012");
    }
}
