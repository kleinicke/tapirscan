pub mod addon_profile;
pub mod australia_post;
pub mod aztec;
pub mod aztec_detect;
pub mod binarization;
mod bit_reader;
pub mod code11;
pub mod code128_gray;
pub mod comb;
pub mod component_geometry;
pub mod composite;
pub mod databar;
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
mod finder_budget;
pub mod formats;
pub mod four_state;
pub mod gray_sample;
pub mod gs1;
pub mod han_xin;
pub mod han_xin_detect;
mod han_xin_tables;
mod industrial25;
pub mod intelligent_mail;
pub mod japan_post;
pub mod kix;
pub mod korea_post;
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
#[doc(hidden)]
pub mod numeric;
pub mod pdf417;
mod pdf417_tables;
pub mod pdf_localize;
mod pharmacode;
pub mod postal;
mod postal_tables;
pub mod postnet;
pub mod qr;
pub mod qr_detect;
pub mod qr_enhance;
mod qr_tables;
pub mod reed_prime;
pub mod reed_solomon;
pub mod regions;
mod resample;
mod retail_gray;
pub mod retail_profile;
pub mod rm4scc;
pub mod rmqr;
mod rmqr_tables;
mod telepen;
pub mod two_of_five;
use serde::Serialize;

/// Largest accepted image side, in pixels.
pub const MAX_IMAGE_SIDE: usize = 65_535;
/// Largest accepted image area, in pixels: 256 megapixels.
pub const MAX_IMAGE_PIXELS: usize = 256 * 1024 * 1024;
/// Largest accepted pixel-buffer layout, in bytes: 1 GiB.
pub const MAX_IMAGE_BYTES: usize = 1024 * 1024 * 1024;
/// EAN/UPC, Code 128, Code 39 and ITF: the formats the nested-threshold row pass reads.
const NESTED_PASS_FORMATS: u64 = formats::COMMON_LINEAR_MASK;

// Threshold passes of one scanline, in order. Effort 0 takes only the global (Otsu)
// threshold; higher efforts add the adaptive threshold. There, axial lines with
// EAN-8, or UPC-E above effort 1, add three retail-only passes: retail profile runs,
// then the sharpened row under the global and the adaptive threshold. A nested
// threshold of the dark range follows last for the common linear formats.
/// Global (Otsu) threshold of the row.
const GLOBAL_PASS: usize = 0;
/// Retail profile runs; the first retail-only pass.
const RETAIL_PROFILE_PASS: usize = 2;
/// The sharpened row under the global, then the adaptive threshold.
const SHARPENED_PASS: usize = 3;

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
#[derive(Clone, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Row assembly, reader-initialization, GS1 and linkage flags are independent read properties."
)]
pub struct Detection {
    /// The outline combines decoded rows, rather than one continuous barcode profile.
    #[serde(skip)]
    pub assembled_rows: bool,
    /// Decoded payload bytes before character-set interpretation, when available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<Vec<u8>>,
    #[serde(rename = "structuredAppend", skip_serializing_if = "Option::is_none")]
    pub structured_append: Option<StructuredAppend>,
    #[serde(
        rename = "readerInitialization",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub reader_initialization: bool,
    /// The GS1 linkage flag of a `DataBar` symbol: a 2D component belongs to it.
    #[serde(skip)]
    pub linked: bool,
    #[serde(rename = "eanAddOn", skip_serializing_if = "Option::is_none")]
    pub addon: Option<String>,
    #[serde(rename = "codabarStartStop", skip_serializing_if = "Option::is_none")]
    pub codabar_start_stop: Option<&'static str>,
    pub format: String,
    pub text: String,
    pub polygon: [[f32; 2]; 4],
    pub support: usize,
    pub error: f32,
    pub gs1: bool,
}
#[derive(Serialize)]
pub struct Scan {
    pub barcodes: Vec<Detection>,
    pub regions: Vec<regions::Region>,
    pub unfinished: bool,
    pub lines: usize,
}
#[expect(
    clippy::struct_excessive_bools,
    reason = "Profile, decode, GS1, reader-initialization and linkage flags are independent read properties."
)]
struct Group {
    profile_only: bool,
    decoded: bool,
    addon: Option<String>,
    addon_support: usize,
    codabar_start_stop: Option<&'static str>,
    format: String,
    text: String,
    angle: f32,
    lo: f32,
    hi: f32,
    top: f32,
    bottom: f32,
    support: usize,
    error: f32,
    gs1: bool,
    reader_initialization: bool,
    linked: bool,
    last_line: usize,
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
fn nested_threshold_into(row: &[u8], upper: u8, bits: &mut Vec<bool>) {
    bits.clear();
    bits.reserve(row.len());
    {
        let mut hist = [0usize; 256];
        for &v in row {
            if v <= upper {
                hist[v as usize] += 1;
            }
        }
        let count: usize = hist.iter().sum();
        let cut = binarization::otsu_cut_or(&hist, count, 128);
        // The cut is a histogram bin; comparing bytes lets the loop vectorize.
        let cut = u8::try_from(cut).expect("histogram has 256 bins");
        bits.extend(row.iter().map(|&v| v <= cut));
    }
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
#[expect(
    clippy::cast_possible_truncation,
    reason = "Private callers select only radii 24 or 64; window counts fit u32."
)]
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
    let mut count = (radius + 1) as u32;
    bits.push((u32::from(row[0]) + 3) * count < sum);
    for i in 1..=radius {
        sum += u32::from(row[i + radius]);
        count += 1;
        bits.push((u32::from(row[i]) + 3) * count < sum);
    }
    // The interior compares each pixel with its full window. Prefix sums make the
    // windows independent of each other, so the comparison loop vectorizes. They wrap
    // on very long rows, but each window's difference stays exact: it is below 2^32.
    let width = (radius * 2 + 1) as u32;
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
#[expect(
    clippy::cast_precision_loss,
    reason = "Run widths intentionally retain the existing usize-to-f32 conversion semantics."
)]
fn runs_into(bits: &[bool], widths: &mut Vec<f32>, offsets: &mut Vec<usize>) {
    widths.clear();
    offsets.clear();
    transition_offsets_into(bits, offsets);
    for pair in offsets.windows(2) {
        widths.push((pair[1] - pair[0]) as f32);
    }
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
/// Rows are read eight pixels at a time. A word that holds a change writes all
/// eight positions without a branch per pixel and keeps the changed ones, so a
/// textured row costs no mispredicted branches.
pub fn transition_offsets_into(bits: &[bool], offsets: &mut Vec<usize>) {
    const BATCH: usize = 128;
    offsets.clear();
    offsets.push(0);
    let Some((&first, tail)) = bits.split_first() else {
        return;
    };
    let mut previous = u64::from(first);
    let mut i = 1;
    let mut batch = [0_usize; BATCH];
    let mut filled = 0;
    let (words, rest) = tail.as_chunks::<8>();
    for word in words {
        let word = u64::from_le_bytes(word.map(u8::from));
        let transitions = word ^ (word << 8 | previous);
        if transitions != 0 {
            if filled > BATCH - 8 {
                offsets.extend_from_slice(&batch[..filled]);
                filled = 0;
            }
            let slot = &mut batch[filled..filled + 8];
            let mut count = 0;
            for j in 0..8 {
                // `count` is at most `j`; the mask only removes the bounds check.
                slot[count & 7] = i + j;
                count += usize::from(transitions >> (8 * j) & 1 != 0);
            }
            filled += count;
        }
        previous = word >> 56;
        i += 8;
    }
    offsets.extend_from_slice(&batch[..filled]);
    let mut previous = previous != 0;
    for &bit in rest {
        if bit != previous {
            offsets.push(i);
        }
        previous = bit;
        i += 1;
    }
    offsets.push(bits.len());
}
#[cfg(test)]
fn refined_runs(bits: &[bool], row: &[u8], reverse: bool) -> (Vec<f32>, Vec<usize>) {
    refine_run_offsets(run_offsets(bits), row, reverse)
}
#[inline]
fn refined_edge(i: usize, row: &[u8], reverse: bool) -> f32 {
    if i == 0 || i == row.len() {
        return crate::numeric::usize_f32(i);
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
    crate::numeric::usize_f32(i) - 0.5 + frac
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
    widths.push(crate::numeric::usize_f32(row.len()) - last_edge);
}
fn direction_agrees(image: &[u8], width: usize, height: usize, group: &Group) -> bool {
    let cos_angle = group.angle.cos();
    let sin_angle = group.angle.sin();
    let mut xx = 0f64;
    let mut yy = 0f64;
    let mut xy = 0f64;
    for j in 0_u8..5 {
        for i in 0_u8..64 {
            let along = group.lo + (group.hi - group.lo) * (f32::from(i) + 0.5) / 64.;
            let cross = group.top + (group.bottom - group.top) * (f32::from(j) + 0.5) / 5.;
            let x = crate::numeric::f32_isize((along * cos_angle - cross * sin_angle).round());
            let y = crate::numeric::f32_isize((along * sin_angle + cross * cos_angle).round());
            if x < 1 || y < 1 || x >= (width).cast_signed() - 1 || y >= (height).cast_signed() - 1 {
                continue;
            }
            let at = (y).cast_unsigned() * width + (x).cast_unsigned();
            let dx = f64::from(image[at + 1]) - f64::from(image[at - 1]);
            let dy = f64::from(image[at + width]) - f64::from(image[at - width]);
            xx += dx * dx;
            yy += dy * dy;
            xy += dx * dy;
        }
    }
    let anisotropy = (xx - yy).hypot(2. * xy);
    if anisotropy < (xx + yy) * 0.35 || anisotropy < 100. {
        return true;
    }
    let agreement = ((xx - yy) * f64::from((2. * group.angle).cos())
        + 2. * xy * f64::from((2. * group.angle).sin()))
        / anisotropy;
    agreement >= 0.55
}
/// Whose retry limits the detectors of a scan take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetectorMode {
    /// A scanner mode: 0 Low, 1 Medium, 2 High, 3 and above Very High.
    Scanner(usize),
    /// The facade's crops of fair-border Data Matrix regions, in every scanner mode.
    /// A fair region comes from the dark-on-light thresholds (light-on-dark candidates
    /// record clean borders only), so its crop searches those with Medium's limits:
    /// High's 64 unranked candidates go to the crop's texture before the symbol's,
    /// Medium's four ranked ones reach it. For a Data Matrix-only mask.
    FairDataMatrixCrop,
    /// Medium's area-averaged copy of a frame without a read. The copy is small and
    /// mostly texture: it searches the dark-on-light thresholds, retries its eight
    /// best-ranked candidates with High's grayscale attempts and reads no crops of its
    /// own, which cost as much as the rest of the copy and read little. For a Data
    /// Matrix-only mask.
    AveragedDataMatrixCopy,
}

impl DetectorMode {
    /// The scanner mode whose limits the readers other than Data Matrix take; both Data
    /// Matrix retries belong to Medium's.
    #[must_use]
    pub const fn scanner(self) -> usize {
        match self {
            Self::Scanner(mode) => mode,
            Self::FairDataMatrixCrop | Self::AveragedDataMatrixCopy => 1,
        }
    }
}

/// Scan a row-major grayscale image for the formats selected by `mask`.
///
/// Effort 0 uses axial scanlines; 1 adds diagonal and adaptive-threshold retries,
/// and larger values add intermediate angles. `effort` also serves as the mode of
/// [`scan_for_mode`]. Invalid dimensions or a short image buffer return an empty
/// scan. Results include qualified unread regions.
#[must_use]
pub fn scan(image: &[u8], width: usize, height: usize, mask: u64, effort: usize) -> Scan {
    scan_observed(image, width, height, mask, effort, |_, _| {})
}

/// [`scan`] for a [`DetectorMode`], whose QR policy and retry limits for Data Matrix
/// differ although its `effort` does not.
#[must_use]
pub fn scan_for_mode(
    image: &[u8],
    width: usize,
    height: usize,
    mask: u64,
    effort: usize,
    mode: DetectorMode,
) -> Scan {
    scan_observed_for_mode(image, width, height, mask, effort, mode, |_, _| {})
}

/// Native diagnostic hook called after each enabled stage. The normal scanner
/// uses a no-op callback; no clocks or profiling allocations enter that path.
/// `limited` includes previously raised shared work-limit signals, not a timeout.
pub fn scan_observed(
    image: &[u8],
    width: usize,
    height: usize,
    mask: u64,
    effort: usize,
    observe: impl FnMut(&'static str, bool),
) -> Scan {
    let mode = DetectorMode::Scanner(effort);
    scan_observed_for_mode(image, width, height, mask, effort, mode, observe)
}

/// [`scan_observed`] for a scanner `mode`.
pub fn scan_observed_for_mode(
    image: &[u8],
    width: usize,
    height: usize,
    mask: u64,
    effort: usize,
    mode: DetectorMode,
    observe: impl FnMut(&'static str, bool),
) -> Scan {
    let mut binary_images = binarization::Images::new(image, width, height);
    let request = Request {
        mask,
        add_on: linear::AddOn::Ignore,
        effort,
        mode,
    };
    scan_with_images(image, width, height, request, &mut binary_images, observe)
}

/// What [`scan_with_images`] looks for in a frame, and how hard.
#[derive(Clone, Copy)]
pub struct Request {
    pub mask: u64,
    pub add_on: linear::AddOn,
    pub effort: usize,
    pub mode: DetectorMode,
}

/// [`scan_observed_for_mode`] with an EAN/UPC add-on policy and a threshold cache of
/// the same `image` that other readers of the frame share. Thresholds are
/// deterministic, so the scan equals one with a fresh cache.
#[expect(
    clippy::too_many_lines,
    reason = "The scanner orchestrator keeps reader order, deduplication and aggregate unfinished-work accounting in one transaction."
)]
pub fn scan_with_images(
    image: &[u8],
    width: usize,
    height: usize,
    request: Request,
    binary_images: &mut binarization::Images<'_>,
    mut observe: impl FnMut(&'static str, bool),
) -> Scan {
    let Request {
        mask,
        add_on,
        effort,
        mode,
    } = request;
    if width == 0 || height == 0 || width.checked_mul(height).is_none_or(|n| n > image.len()) {
        return Scan {
            barcodes: vec![],
            regions: vec![],
            unfinished: false,
            lines: 0,
        };
    }
    let mut regions = regions::Regions::default();
    let mut matrix_results = Vec::new();
    let mut matrix_unfinished = false;
    for reader in matrix_readers::ORDER
        .into_iter()
        .filter_map(|reader| reader.select(mask))
    {
        let (mut reads, limited) = matrix_readers::read(
            reader,
            image,
            [width, height],
            effort,
            mode,
            &mut regions,
            binary_images,
        );
        matrix_results.append(&mut reads);
        matrix_unfinished |= limited;
        observe(reader.name(), matrix_unfinished || regions.limited);
    }
    if mask & formats::ENGINE_LINEAR_MASK == 0 {
        linear_geometry::distinct(&mut matrix_results);
        let (regions, limited) = regions.finish(&matrix_results);
        return Scan {
            barcodes: matrix_results,
            regions,
            unfinished: matrix_unfinished || limited,
            lines: 0,
        };
    }
    // Exact constant-background exclusion: all pixels outside this rectangle
    // equal image[0]. Skip only lines whose rounded sample positions cannot
    // intersect it. No threshold, format, successful read or annotation gates it.
    let background = image[0];
    let mut active = [width, height, 0usize, 0usize];
    for (y, row) in image[..width * height].chunks_exact(width).enumerate() {
        if let Some(left) = row.iter().position(|&value| value != background) {
            let right = row
                .iter()
                .rposition(|&value| value != background)
                .unwrap_or(left);
            active[0] = active[0].min(left);
            active[1] = active[1].min(y);
            active[2] = active[2].max(right);
            active[3] = active[3].max(y);
        }
    }
    // Effort 1 without retail formats is the Code 128/ITF sweep of High and Very High: twice
    // as many lines on large frames keep short fields of label photos between two lines.
    let dense = effort == 1 && mask & formats::RETAIL_MASK == 0;
    let step = crate::numeric::usize_f32(
        (width.min(height) / if effort > 0 { 120 } else { 64 })
            .clamp(2, if dense { 8 } else { 16 }),
    );
    let angles: &[f32] = if effort > 1 {
        &[0., 90., 45., -45., 22.5, -22.5, 67.5, -67.5]
    } else if effort > 0 {
        &[0., 90., 45., -45.]
    } else {
        &[0., 90.]
    };
    let mut groups: Vec<Group> = Vec::new();
    let mut databar_stacked = databar::Stacked::default();
    let mut expanded_stacked = expanded::Stacked::default();
    let mut row = Vec::new();
    let mut bits = Vec::new();
    let mut previous_bits = Vec::new();
    let mut refined = Vec::new();
    let mut offsets = Vec::new();
    let mut integer_runs = Vec::new();
    let mut dummy_integer_offsets = Vec::new();
    let mut cached_row = Vec::new();
    let mut cached_reads: Vec<(usize, linear::Read, usize, usize)> = Vec::new();
    let mut line_id = 0;
    let mut along_points = Vec::new();
    for &deg in angles {
        cached_row.clear();
        cached_reads.clear();
        let angle = deg.to_radians();
        #[expect(
            clippy::float_cmp,
            reason = "Preset angles are exact constants; equality selects axial fast paths."
        )]
        let (cos_angle, sin_angle) = if deg == 0. {
            (1., 0.)
        } else if deg == 90. {
            (0., 1.)
        } else {
            (angle.cos(), angle.sin())
        };
        let corners = [
            [0., 0.],
            [crate::numeric::usize_f32(width) - 1., 0.],
            [
                crate::numeric::usize_f32(width) - 1.,
                crate::numeric::usize_f32(height) - 1.,
            ],
            [0., crate::numeric::usize_f32(height) - 1.],
        ];
        let mut amin = f32::INFINITY;
        let mut amax = f32::NEG_INFINITY;
        let mut bmin = f32::INFINITY;
        let mut bmax = f32::NEG_INFINITY;
        for [x, y] in corners {
            amin = amin.min(x * cos_angle + y * sin_angle);
            amax = amax.max(x * cos_angle + y * sin_angle);
            bmin = bmin.min(-x * sin_angle + y * cos_angle);
            bmax = bmax.max(-x * sin_angle + y * cos_angle);
        }
        // These products depend only on the angle and along-line index. Share
        // them across scanlines with the per-sample f32 operation order.
        along_points.clear();
        #[expect(
            clippy::float_cmp,
            reason = "Fixed preset axes have exact unit components."
        )]
        if cos_angle != 1. && sin_angle != 1. {
            along_points.extend(
                (0..=crate::numeric::f32_usize((amax - amin).ceil())).map(|i| {
                    let along = amin + crate::numeric::usize_f32(i);
                    [along * cos_angle, along * sin_angle]
                }),
            );
        }
        let (mut active_min, mut active_max) = (f32::INFINITY, f32::NEG_INFINITY);
        if active[0] < width {
            for x in [active[0], active[2]] {
                for y in [active[1], active[3]] {
                    let projected = -crate::numeric::usize_f32(x) * sin_angle
                        + crate::numeric::usize_f32(y) * cos_angle;
                    active_min = active_min.min(projected - 2.);
                    active_max = active_max.max(projected + 2.);
                }
            }
        }
        let mut b = bmin + (step * 0.5).min((bmax - bmin) * 0.5);
        while b <= bmax {
            if b < active_min || b > active_max {
                line_id += 1;
                b += step;
                continue;
            }
            row.clear();
            bits.clear();
            previous_bits.clear();
            refined.clear();
            offsets.clear();
            integer_runs.clear();
            dummy_integer_offsets.clear();
            let mut start = amin;
            #[expect(
                clippy::float_cmp,
                reason = "Preset angles are exact constants; equality selects axial fast paths."
            )]
            if deg == 0. {
                let y = crate::numeric::f32_usize(b.round());
                row.extend_from_slice(&image[y * width..(y + 1) * width]);
            } else if deg == 90. {
                let x = crate::numeric::f32_usize((-b).round());
                row.extend((0..height).map(|y| image[y * width + x]));
            } else {
                // Intersect this scanline with the image before sampling. A
                // one-pixel conservative margin plus the per-sample rounded
                // coordinate checks keep the sampled row grid unchanged.
                let mut lo = amin;
                let mut hi = amax;
                for (coefficient, offset, extent) in [
                    (cos_angle, -b * sin_angle, width),
                    (sin_angle, b * cos_angle, height),
                ] {
                    if coefficient.abs() > 1e-6 {
                        let a = (-0.5 - offset) / coefficient;
                        let z = (crate::numeric::usize_f32(extent) - 0.5 - offset) / coefficient;
                        lo = lo.max(a.min(z));
                        hi = hi.min(a.max(z));
                    }
                }
                let first =
                    ((crate::numeric::f32_isize((lo - amin).floor()) - 1).max(0)).cast_unsigned();
                let last =
                    ((crate::numeric::f32_isize((hi - amin).ceil()) + 1).max(0)).cast_unsigned();
                let offset_x = b * sin_angle;
                let offset_y = b * cos_angle;
                let point = |i: usize| {
                    let [along_x, along_y] = along_points[i];
                    [
                        crate::numeric::f32_isize((along_x - offset_x).round()),
                        crate::numeric::f32_isize((along_y + offset_y).round()),
                    ]
                };
                let valid = |i| {
                    let [x, y] = point(i);
                    x >= 0 && y >= 0 && x.cast_unsigned() < width && y.cast_unsigned() < height
                };
                let mut end = last.saturating_add(1).min(along_points.len());
                let mut first = first.min(end);
                while first < end && !valid(first) {
                    first += 1;
                }
                while first < end && !valid(end - 1) {
                    end -= 1;
                }
                if first < end {
                    start = amin + crate::numeric::usize_f32(first);
                    row.resize(end - first, background);
                    let mut inner_lo = lo;
                    let mut inner_hi = hi;
                    for (coefficient, offset, low, high) in [
                        (cos_angle, -offset_x, active[0], active[2]),
                        (sin_angle, offset_y, active[1], active[3]),
                    ] {
                        let a = (crate::numeric::usize_f32(low) - 0.5 - offset) / coefficient;
                        let z = (crate::numeric::usize_f32(high) + 0.5 - offset) / coefficient;
                        inner_lo = inner_lo.max(a.min(z));
                        inner_hi = inner_hi.min(a.max(z));
                    }
                    // Account conservatively for clipping arithmetic; pixels
                    // beyond the exact active rectangle all equal background.
                    let margin = 2. + 8. * f32::EPSILON * (amin.abs() + amax.abs());
                    let inner_first =
                        crate::numeric::f32_usize((inner_lo - amin - margin).floor().max(0.))
                            .max(first);
                    let inner_end =
                        crate::numeric::f32_usize((inner_hi - amin + margin).ceil().max(0.))
                            .saturating_add(1)
                            .min(end);
                    for i in inner_first..inner_end {
                        let [x, y] = point(i);
                        row[i - first] = image[y.cast_unsigned() * width + x.cast_unsigned()];
                    }
                }
            }
            line_id += 1;
            if row.len() >= 40 && row.iter().any(|&v| v != row[0]) {
                let reusable = mask & (linear::DATABAR | linear::DATABAR_EXPANDED) == 0;
                if !reusable || row != cached_row {
                    cached_reads.clear();
                    let mut sharpened_row = None;
                    let ordinary_passes = if effort == 0 {
                        1
                    } else if (mask & linear::EAN8 != 0 || (effort > 1 && mask & linear::UPCE != 0))
                        && (deg.abs() < 0.01 || (deg - 90.).abs() < 0.01)
                    {
                        5
                    } else {
                        2
                    };
                    let mut nested_upper = None;
                    let passes = if effort > 0 && mask & NESTED_PASS_FORMATS != 0 {
                        ordinary_passes + 1
                    } else {
                        ordinary_passes
                    };
                    for pass in 0..passes {
                        if pass == RETAIL_PROFILE_PASS
                            && ordinary_passes > 2
                            && mask & linear::EAN8 == 0
                        {
                            continue;
                        }
                        let nested = pass == ordinary_passes;
                        if nested {
                            let Some(upper) = nested_upper else {
                                continue;
                            };
                            nested_threshold_into(&row, upper, &mut bits);
                            run_offsets_into(&bits, &mut offsets);
                            refine_run_offsets_into(&offsets, &row, false, &mut refined);
                        } else if pass == RETAIL_PROFILE_PASS {
                            let (profile_bits, profile_r, profile_offsets) =
                                retail_profile::runs(&row);
                            bits = profile_bits;
                            refined = profile_r;
                            offsets = profile_offsets;
                        } else if pass >= SHARPENED_PASS {
                            let sharpened = sharpened_row
                                .get_or_insert_with(|| retail_profile::sharpen_row(&row));
                            threshold_into(sharpened, pass - SHARPENED_PASS, &mut bits);
                            run_offsets_into(&bits, &mut offsets);
                            refine_run_offsets_into(&offsets, sharpened, false, &mut refined);
                        } else {
                            threshold_into(&row, pass, &mut bits);
                            // Refinement is unnecessary when the exact existing
                            // duplicate-threshold check would discard this pass.
                            if bits == previous_bits {
                                continue;
                            }
                            run_offsets_into(&bits, &mut offsets);
                            refine_run_offsets_into(&offsets, &row, false, &mut refined);
                        }
                        if pass == GLOBAL_PASS && refined.len() < 16 {
                            let mut lower = 255;
                            let mut upper = 0;
                            for (&value, &black) in row.iter().zip(&bits) {
                                if black {
                                    lower = lower.min(value);
                                    upper = upper.max(value);
                                }
                            }
                            if upper.saturating_sub(lower) >= 6 {
                                nested_upper = Some(upper);
                            }
                        }
                        let mask = if nested {
                            mask & NESTED_PASS_FORMATS
                        } else if pass >= RETAIL_PROFILE_PASS {
                            let retail = linear::EAN8
                                | if effort > 1 && pass >= SHARPENED_PASS {
                                    linear::UPCE
                                } else {
                                    0
                                };
                            mask & retail
                        } else {
                            mask
                        };
                        if mask & linear::CODABAR != 0 {
                            runs_into(&bits, &mut integer_runs, &mut dummy_integer_offsets);
                        } else {
                            integer_runs.clear();
                        }
                        for reverse in [false, true] {
                            if reverse {
                                refined.reverse();
                                offsets.reverse();
                                for offset in &mut offsets {
                                    *offset = row.len() - *offset;
                                }
                                integer_runs.reverse();
                            }
                            let Some(&first_black) =
                                (if reverse { bits.last() } else { bits.first() })
                            else {
                                continue;
                            };
                            if mask & linear::DATABAR != 0 {
                                databar_stacked.observe(databar::ScanLine {
                                    runs: &refined,
                                    offsets: &offsets,
                                    first_black,
                                    reverse,
                                    length: row.len(),
                                    start,
                                    cross: b,
                                    angle,
                                    line: line_id,
                                    step,
                                });
                            }
                            if mask & linear::DATABAR_EXPANDED != 0 {
                                expanded_stacked.observe(databar::ScanLine {
                                    runs: &refined,
                                    offsets: &offsets,
                                    first_black,
                                    reverse,
                                    length: row.len(),
                                    start,
                                    cross: b,
                                    angle,
                                    line: line_id,
                                    step,
                                });
                            }
                            let forward = linear::pharmacode_direction(
                                f64::from(cos_angle),
                                f64::from(sin_angle),
                            );
                            let mut reads = linear::decode_candidates(
                                &refined,
                                first_black,
                                if forward == reverse {
                                    mask & !linear::PHARMACODE
                                } else {
                                    mask
                                },
                                add_on,
                                &mut regions.limited,
                            );
                            if mask & linear::CODABAR != 0 {
                                reads.extend(linear::decode_candidates(
                                    &integer_runs,
                                    first_black,
                                    linear::CODABAR,
                                    linear::AddOn::Ignore,
                                    &mut regions.limited,
                                ));
                            }
                            for mut read in reads {
                                if pass == RETAIL_PROFILE_PASS
                                    && !read.decoded
                                    && read.format == "EAN8"
                                    && let Some((text, error)) =
                                        retail_gray::decode(&row, &refined, read.start, reverse)
                                {
                                    read.text = text;
                                    read.decoded = true;
                                    read.error = error;
                                }
                                let (left, right) = if reverse {
                                    (
                                        row.len() - offsets[read.end],
                                        row.len() - offsets[read.start],
                                    )
                                } else {
                                    (offsets[read.start], offsets[read.end])
                                };
                                // Nested reads count as ordinary-pass reads.
                                cached_reads.push((
                                    if nested { GLOBAL_PASS } else { pass },
                                    read,
                                    left,
                                    right,
                                ));
                            }
                        }
                        std::mem::swap(&mut bits, &mut previous_bits);
                    }
                    if reusable {
                        cached_row.clone_from(&row);
                    }
                }
                for &(pass, ref read, left, right) in &cached_reads {
                    let lo = start + crate::numeric::usize_f32(left);
                    let hi = start + crate::numeric::usize_f32(right);
                    let length = hi - lo;
                    if let Some(g) = groups.iter_mut().find(|g| {
                        g.format == read.format
                            && g.decoded == read.decoded
                            && g.text == read.text
                            && g.reader_initialization == read.reader_initialization
                            && g.linked == read.linked
                            && (g.addon.is_none() || read.addon.is_none() || g.addon == read.addon)
                            && (g.angle - angle).abs() < 0.01
                            && (g.lo - lo).abs() < length * 0.25
                            && (g.hi - hi).abs() < length * 0.25
                            && b - g.bottom <= step * 3.
                    }) {
                        g.profile_only &= pass >= RETAIL_PROFILE_PASS;
                        // Rows of one symbol share its start/stop letters; the first read keeps them.
                        if g.last_line != line_id {
                            g.support += 1;
                            if read.addon.is_some() {
                                g.addon.clone_from(&read.addon);
                                g.addon_support += 1;
                            }
                            g.last_line = line_id;
                            g.bottom = b;
                            g.lo = g.lo.min(lo);
                            g.hi = g.hi.max(hi);
                            g.error = g.error.min(read.error);
                        }
                    } else {
                        groups.push(Group {
                            profile_only: pass >= RETAIL_PROFILE_PASS,
                            decoded: read.decoded,
                            addon_support: usize::from(read.addon.is_some()),
                            addon: read.addon.clone(),
                            codabar_start_stop: read.codabar_start_stop,
                            format: read.format.into(),
                            text: read.text.clone(),
                            angle,
                            lo,
                            hi,
                            top: b,
                            bottom: b,
                            support: 1,
                            error: read.error,
                            gs1: read.gs1,
                            reader_initialization: read.reader_initialization,
                            linked: read.linked,
                            last_line: line_id,
                        });
                    }
                }
            }
            b += step;
        }
    }
    let mut results: Vec<Detection> = Vec::new();
    groups.sort_by_key(|g| std::cmp::Reverse(g.support));
    for g in groups {
        if g.profile_only && g.error > 0.14 {
            continue;
        }
        if g.support < 2 && width.min(height) > 4 {
            continue;
        }
        // The unchecked opt-in bar codes and MSI Plessey, whose check digit is
        // optional, need a third agreeing line, as in the localized recovery.
        if g.support < 3 && (linear::is_unchecked_opt_in(&g.format) || g.format == "MSIPlessey") {
            continue;
        }
        if !g.decoded && (g.support < 3 || g.error > 0.08) {
            continue;
        }
        let addon_confirmed = g.addon_support >= if width.min(height) > 4 { 2 } else { 1 };
        if g.decoded
            && add_on == linear::AddOn::Require
            && matches!(g.format.as_str(), "EAN13" | "UPCA" | "EAN8" | "UPCE")
            && !addon_confirmed
        {
            continue;
        }
        // A scanline crossing bar ends can accidentally satisfy another
        // symbology's guards/checksum. Require agreement with the actual bar
        // gradient for every linear read, not just checkless ITF.
        if !direction_agrees(image, width, height, &g) {
            continue;
        }
        let cos_angle = g.angle.cos();
        let sin_angle = g.angle.sin();
        let top = g.top - step * 0.5;
        let bottom = g.bottom + step * 0.5;
        let polygon = [[g.lo, top], [g.hi, top], [g.hi, bottom], [g.lo, bottom]]
            .map(|[a, b]| [a * cos_angle - b * sin_angle, a * sin_angle + b * cos_angle]);
        let polygon = if g.format == "EAN8" {
            linear_geometry::refine_retail(image, width, height, polygon)
        } else {
            linear_geometry::refine(image, width, height, polygon)
        };
        if !g.decoded {
            regions.add(&g.format, polygon, 1. - g.error, g.support);
            continue;
        }
        let center = polygon
            .iter()
            .fold([0., 0.], |p, q| [p[0] + q[0] / 4., p[1] + q[1] / 4.]);
        let duplicate = results.iter().any(|r| {
            if r.format != g.format || r.text != g.text {
                return false;
            }
            let xs = r.polygon.map(|p| p[0]);
            let ys = r.polygon.map(|p| p[1]);
            center[0] >= xs.iter().copied().fold(f32::INFINITY, f32::min) - step
                && center[0] <= xs.iter().copied().fold(f32::NEG_INFINITY, f32::max) + step
                && center[1] >= ys.iter().copied().fold(f32::INFINITY, f32::min) - step
                && center[1] <= ys.iter().copied().fold(f32::NEG_INFINITY, f32::max) + step
        });
        if !duplicate {
            results.push(Detection {
                assembled_rows: false,
                bytes: None,
                structured_append: None,
                reader_initialization: g.reader_initialization,
                linked: g.linked,
                addon: if addon_confirmed { g.addon } else { None },
                codabar_start_stop: g.codabar_start_stop,
                format: g.format,
                text: g.text,
                polygon,
                support: g.support,
                error: g.error,
                gs1: g.gs1,
            });
        }
    }
    let (mut stacked, limited) = databar_stacked.finish(step);
    results.append(&mut stacked);
    matrix_unfinished |= limited;
    let (mut expanded, limited) = expanded_stacked.finish(step);
    results.append(&mut expanded);
    matrix_unfinished |= limited;
    results.append(&mut matrix_results);
    observe("Linear", matrix_unfinished || regions.limited);
    linear_geometry::distinct(&mut results);
    suppress_itf_fragments(&mut results);
    let (regions, limited) = regions.finish(&results);
    observe("Finalize", matrix_unfinished || limited);
    Scan {
        barcodes: results,
        regions,
        unfinished: matrix_unfinished || limited,
        lines: line_id,
    }
}

#[cfg(test)]
mod image_safety_tests {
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
            let scan = super::scan(
                &pixels,
                w,
                h,
                crate::formats::ENGINE_LINEAR_MASK | crate::formats::MATRIX_MASK,
                1,
            );
            assert!(
                scan.barcodes
                    .iter()
                    .all(|r| r.polygon.iter().flatten().all(|p| p.is_finite()))
            );
            assert!(
                scan.regions
                    .iter()
                    .all(|r| r.polygon.iter().flatten().all(|p| p.is_finite()))
            );
        }
    }
}

#[cfg(test)]
mod threshold_tests {
    #[test]
    fn transition_offsets_match_a_pixel_by_pixel_scan() {
        let mut seed = 99_u32;
        // Lengths around the word size and the batch size; densities from flat to
        // a change at every pixel.
        for length in [0, 1, 2, 8, 9, 10, 16, 17, 63, 127, 129, 1025, 1033, 4100] {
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
mod adaptive_split_tests {
    use super::{threshold, threshold_into};

    fn reference(row: &[u8], radius: usize) -> Vec<bool> {
        let mut sum: u32 = row.iter().take(radius + 1).map(|&v| u32::from(v)).sum();
        let mut count: u32 = row.iter().take(radius + 1).map(|_| 1).sum();
        row.iter()
            .enumerate()
            .map(|(i, &v)| {
                if i > radius {
                    sum -= u32::from(row[i - radius - 1]);
                    count -= 1;
                }
                if i > 0 && i + radius < row.len() {
                    sum += u32::from(row[i + radius]);
                    count += 1;
                }
                (u32::from(v) + 3) * count < sum
            })
            .collect()
    }

    #[test]
    fn split_adaptive_windows_match_reference_with_reused_shrinking_output() {
        let mut state = 0x0050_0515_u32;
        let mut output = Vec::new();
        for radius in [24_usize, 64] {
            for length in [
                0,
                1,
                radius,
                radius + 1,
                radius * 2,
                radius * 2 + 1,
                radius * 2 + 2,
                radius * 2 + 3,
                257,
                4097,
            ] {
                for kind in 0..3 {
                    let row: Vec<u8> = (0..length)
                        .map(|i| match kind {
                            0 => 0,
                            1 => 255,
                            _ => {
                                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                                state.to_be_bytes()[0].wrapping_add(i.to_le_bytes()[0])
                            }
                        })
                        .collect();
                    let expected = reference(&row, radius);
                    threshold_into(&row, radius / 40 + 1, &mut output);
                    assert_eq!(output, expected);
                    assert_eq!(threshold(&row, radius / 40 + 1), expected);
                }
            }
        }
    }
}

#[cfg(test)]
mod packed_run_tests {
    use super::{run_offsets_into, runs_into};

    #[expect(
        clippy::cast_precision_loss,
        reason = "Scalar reference intentionally mirrors production usize-to-f32 run-width conversion."
    )]
    fn reference(bits: &[bool]) -> (Vec<f32>, Vec<usize>) {
        let mut widths = Vec::new();
        let mut offsets = vec![0];
        if bits.is_empty() {
            return (widths, offsets);
        }
        let mut at = 0;
        for i in 1..bits.len() {
            if bits[i] != bits[at] {
                widths.push((i - at) as f32);
                offsets.push(i);
                at = i;
            }
        }
        widths.push((bits.len() - at) as f32);
        offsets.push(bits.len());
        (widths, offsets)
    }

    #[test]
    fn packed_transitions_match_scalar_reference_at_boundaries() {
        let mut state = 0x0050_0516_u32;
        for length in [
            0, 1, 2, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 257, 4097,
        ] {
            for kind in 0..4 {
                let bits: Vec<bool> = (0..length)
                    .map(|i| match kind {
                        0 => false,
                        1 => i % 2 == 0,
                        2 => i % 17 < 8,
                        _ => {
                            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                            state & 1 != 0
                        }
                    })
                    .collect();
                let expected = reference(&bits);
                let mut widths = Vec::new();
                let mut offsets = Vec::new();
                runs_into(&bits, &mut widths, &mut offsets);
                assert_eq!((widths, offsets.clone()), expected);
                run_offsets_into(&bits, &mut offsets);
                let expected_offsets = if bits.is_empty() {
                    vec![0, 0]
                } else {
                    expected.1.clone()
                };
                assert_eq!(offsets, expected_offsets);
            }
        }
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
        let threshold = crate::qr_detect::binarize(&image, width, height, true);
        assert_eq!(threshold.len(), image.len());
        assert!(threshold.iter().all(|&bit| !bit));
    }
}

/// A strong full ITF read can explain a weak shorter fragment of the same bars.
/// Require both numeric-pair alignment and an almost-contained, parallel region.
fn suppress_itf_fragments(reads: &mut Vec<Detection>) {
    let mut keep = vec![true; reads.len()];
    for (i, short) in reads.iter().enumerate() {
        if short.format != "ITF" {
            continue;
        }
        for long in reads.iter() {
            if long.format != "ITF"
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

    #[test]
    fn a_nearby_thin_symbol_is_not_a_fragment_of_the_long_one() {
        let read = |text: &str, top, bottom, support| Detection {
            assembled_rows: false,
            bytes: None,
            structured_append: None,
            reader_initialization: false,
            linked: false,
            addon: None,
            codabar_start_stop: None,
            format: "ITF".into(),
            text: text.into(),
            polygon: [[0., top], [100., top], [100., bottom], [0., bottom]],
            support,
            error: 0.,
            gs1: false,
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

/// Bounded access to the unchanged EAN8 blurred-intensity matcher.
/// # Panics
/// Internal run boundaries must remain consistent with their cumulative edges.
#[must_use]
pub fn recovery_gray(row: &[u8], limit: usize) -> (Vec<(String, f64, f64, f32)>, usize) {
    if !(64..=4096).contains(&row.len()) || limit == 0 {
        return (Vec::new(), 0);
    }
    let (bits, mut widths, _) = retail_profile::runs(row);
    if bits.is_empty() || !(45..=512).contains(&widths.len()) {
        return (Vec::new(), 0);
    }
    let mut edges = vec![0f64];
    for w in &widths {
        edges.push(edges.last().unwrap() + f64::from(*w));
    }
    let mut out = Vec::new();
    let mut calls = 0;
    let mut limited = false;
    for reverse in [false, true] {
        if reverse {
            widths.reverse();
        }
        let dark = if reverse {
            *bits.last().unwrap()
        } else {
            bits[0]
        };
        for mut read in linear::decode_candidates(
            &widths,
            dark,
            linear::EAN8,
            linear::AddOn::Ignore,
            &mut limited,
        ) {
            if !read.decoded {
                if calls >= limit {
                    break;
                }
                calls += 1;
                if let Some((text, error)) = retail_gray::decode(row, &widths, read.start, reverse)
                {
                    read.text = text;
                    read.error = error;
                    read.decoded = true;
                }
            }
            let (a, b) = if reverse {
                (widths.len() - read.end, widths.len() - read.start)
            } else {
                (read.start, read.end)
            };
            if read.decoded
                && read.error <= 0.14
                && read.text.len() == 8
                && a < b
                && b < edges.len()
                && out.len() < 64
            {
                out.push((read.text, edges[a] - 0.5, edges[b] - 0.5, read.error));
            }
        }
    }
    (out, calls)
}
