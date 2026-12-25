//! Format readers, in Medium around the retail scan.
//!
//! Pass order of [`Scanner::scan_formats_typed_with_addons`] (L, M: Low, Medium; High is
//! Medium plus altered copies, see `copies.rs`). Every recovery runs only on what the
//! earlier passes left unread. The `read` and `require` supplement policies run this order
//! exactly as `ignore` does; `supplements.rs` then reads the supplements beside the
//! EAN/UPC results.
//!
//! | Pass                                                         | L | M |
//! |--------------------------------------------------------------|---|---|
//! | Low fast path for linear selections, its only retail reader  | x |   |
//! | its strongest unread boxes, from their gray levels, until    |   |   |
//! | two in a row read nothing                                    | x |   |
//! | sheets of small symbols: the boxes of a finer vote           | x |   |
//! | **`scan_additional`**, the whole-image readers               |   |   |
//! | rows and columns of the frame, for the linear formats        | x |   |
//! | rows and columns: DataBar, Code 128/39 (large frames), ITF   |   | x |
//! | 2D reader groups; QR and MaxiCode apart from the other 2D    | x | x |
//! | postal rows going on beyond an end: straight copies (16)     | x | x |
//! | no postal code read: symbols fitted to gray levels           | x | x |
//! | still none: the same seen at an angle (4), in even light (1) | x | x |
//! | still none: inverted boxes around even light stripes (2)     | x | x |
//! | noisy frames without a 2D read: a half-size copy             |   | x |
//! | reduced copies above Full HD: QR (Medium two), MaxiCode      | x | x |
//! | enlarged QR thumbnails                                       | x | x |
//! | pending matrix regions: crop retries (up to 32)              |   | x |
//! | from gray levels: QR between finders and in its unread       |   |   |
//! | regions, then Micro QR beside a finder                       | x | x |
//! | blobs: small QR, rMQR, Aztec, Data Matrix and Han Xin from   |   |   |
//! | their outlines                                               | x | x |
//! | their enlarged crops: these but rMQR, Micro QR (both QR also |   |   |
//! | between finders), MaxiCode, `DotCode` and `MicroPDF417`      | x | x |
//! | larger Data Matrix from outlines on copies of 1/4 and below  | x | x |
//! | up to 2 near misses there: crops of the next larger copy     | x | x |
//! | QR foreground thresholds, then sharpened (mixed: small only) |   | x |
//! | **retail scan**: EAN-13/UPC-A in the rows of the boxes       |   | x |
//! | unread retail boxes, and EAN-8/UPC-E: fitted to gray levels  |   | x |
//! | `DataBar` on patches of bars, from their gray levels         | x | x |
//! | unread frames: darkest pixels of a small copy (Data Matrix)  |   | x |
//! | sheets (8 linear reads): voting boxes beyond the first 24    | x | x |
//! | **`recover_linear_regions`**, inside localized boxes         |   | x |
//! | sheets: unread and further boxes with Low's budget per box   |   | x |
//! | other linear formats in retail boxes                         |   | x |
//! | unread or label frames: stripe boxes (sparse search), and    |   |   |
//! | the boxes that the retail scan took for textures             |   | x |
//! | small reads: boxes of a finer vote; sheets (6 values): what  |   |   |
//! | is unread of the boxes of a vote near full size              |   | x |
//! | nothing at all read: best boxes of votes with faint edges    |   |   |
//! | (one of them in even light and, if large, reduced), on a     |   |   |
//! | finer raster and for low bars, more while they read          |   | x |
//! | still nothing: MaxiCode with a close threshold, small copy   |   | x |
//! | deduplication; texture and fragments dropped; ranking        | x | x |
use crate::Format;
use crate::multiformat::binarization::Images as Thresholds;
use crate::multiformat::formats::{
    AZTEC, CODE39, CODE128, DATA_BAR, DATA_BAR_EXPANDED, DATA_MATRIX, DATALOGIC25, EAN8, EAN13,
    GS1_COMPOSITE, IATA25, INDUSTRIAL25, ITF, LINEAR_MASK, MATRIX_MASK, MATRIX25, MAXI_CODE,
    MICRO_PDF417, MICRO_QR_CODE, MSI_PLESSEY, PDF417, QR_CODE, RETAIL_MASK, RMQR_CODE, UPCA, UPCE,
};
use crate::multiformat::numeric::{f32_u8, f32_usize, usize_f32, usize_f64};
use crate::multiformat::{
    BUILT, DetectorMode, Request, Scan, dm_detect, linear, pharmacode, qr_frontend, regions,
    scan_with_images,
};
use crate::scanner::geometry::{lerp, middle, overlap_quads};
use crate::scanner::pipeline::{Retail, Voted};
use crate::scanner::read::{FIRST_WEAK_SUPPORT, Read, Region};
use crate::scanner::signal_recovery::CropCopy;
use crate::scanner::{
    Effort, Gray, Proposal, Quad, ScanOptions, Scanner, fast_linear, linear_duplicates,
    matrix_frontend, pipeline, signal_recovery, texture,
};
use crate::types::{EanAddOnPolicy, EngineScan};
use serde_json::json;
use std::borrow::Cow;

/// Linear formats with a weak check or none beside those of [`Read::can_stop_early`], of which a
/// first-hit scan wants [`FIRST_WEAK_SUPPORT`] rows, too.
const MANY_ROWS: u64 = UPCE | MSI_PLESSEY | INDUSTRIAL25 | IATA25 | MATRIX25 | DATALOGIC25;
/// EAN-13 and UPC-A, the long retail formats.
pub(crate) const PRIMARY_RETAIL: u64 = EAN13 | UPCA;
/// EAN-8 and UPC-E, the short retail formats.
const SHORT_RETAIL: u64 = EAN8 | UPCE;
/// Every linear format other than EAN/UPC that is read in localized boxes.
pub(super) const BOXED_LINEAR: u64 = LINEAR_MASK & !RETAIL_MASK;

mod bar_patches;
mod composite;
mod linear_recovery;
mod small_symbols;
mod supplements;
pub(super) use linear_recovery::{read_open, read_small_symbols};

/// Frames whose long side exceeds twice the 768-pixel localization raster count
/// as large: small symbols there fall below the localizer's minimum group size.
const LARGE_FRAME_SIDE: usize = 1536;
/// Medium's first Data Matrix pass reads frames whose long side exceeds this on a
/// 2x2-averaged half-size copy: component labelling scales with the pixel count, while
/// symbols of such photos keep their modules at half size. QR codes stay at full size: the
/// copy loses those with modules under about three pixels.
const HALVED_MATRIX_SIDE: usize = 2 * LARGE_FRAME_SIDE;
/// Frames whose short side exceeds this are treated as possible label sheets,
/// which carry many short Code 128 fields.
const LABEL_SHEET_SHORT_SIDE: usize = 1536;
/// Frames whose long side exceeds Full HD read QR and `MaxiCode` on reduced copies.
const REDUCED_COPY_SIDE: usize = 1920;
/// Frames of at most 512 x 512 pixels count as small: there a fixed-cost QR
/// recovery stays cheap even when no QR is present.
const SMALL_FRAME_PIXELS: usize = 262_144;
/// The full-frame QR threshold recoveries are bounded to Full-HD-sized inputs.
const QR_RECOVERY_MAX_PIXELS: usize = 2_097_152;
/// Whether the frame's long side exceeds [`LARGE_FRAME_SIDE`].
fn is_large_frame(width: usize, height: usize) -> bool {
    width.max(height) > LARGE_FRAME_SIDE
}

/// Whether the frame's short side exceeds [`LABEL_SHEET_SHORT_SIDE`].
fn is_label_sheet_sized(width: usize, height: usize) -> bool {
    width.min(height) > LABEL_SHEET_SHORT_SIDE
}

/// Whether the frame's long side exceeds [`REDUCED_COPY_SIDE`].
fn exceeds_full_hd(width: usize, height: usize) -> bool {
    width.max(height) > REDUCED_COPY_SIDE
}

impl Scanner {
    /// Scan selected formats into the shared typed result and optional raw diagnostics.
    pub fn scan_formats_typed_with_addons(
        &mut self,
        image: Gray<'_>,
        options: ScanOptions,
        mask: u64,
        addons: EanAddOnPolicy,
    ) -> EngineScan {
        matrix_frontend::with_parallel(options.parallel, || {
            let paired = mask & BUILT & GS1_COMPOSITE != 0;
            if addons == EanAddOnPolicy::Ignore && !paired {
                return self.scan_formats_inner(image, options, mask);
            }
            // Supplements concern retail reads only: every format reads exactly as
            // without them, then the supplement stage attaches or requires them.
            // Composites read their linear part too and join the two halves first.
            let all = ScanOptions {
                stop_after_first: false,
                ..options
            };
            let mut scan = self.scan_formats_inner(image, all, composite::scan_mask(mask));
            if paired {
                composite::locate(image, options.effort, &mut scan);
                composite::pair(&mut scan, mask, options.include_regions);
            }
            supplements::apply(image, options, addons, &mut scan);
            scan
        })
    }

    fn scan_formats_inner(
        &mut self,
        image: Gray<'_>,
        options: ScanOptions,
        mask: u64,
    ) -> EngineScan {
        if options.effort.is_medium() {
            self.scan_medium(image, options, mask)
        } else {
            self.scan_low(image, options, mask)
        }
    }

    /// The fast path reads every selection with a linear format, the 2D readers the others.
    fn scan_low(&mut self, image: Gray<'_>, options: ScanOptions, mask: u64) -> EngineScan {
        if fast_linear::enabled(mask) {
            return fast_linear::scan(self, image, options, mask);
        }
        let start = crate::timer::Timer::start();
        let mut found = Found::default();
        found.add(scan_additional(image, options, mask), options);
        found.reads = distinct(found.reads);
        found.result(image, options, &start)
    }

    fn scan_medium(&mut self, image: Gray<'_>, options: ScanOptions, mask: u64) -> EngineScan {
        self.gray_misses.clear();
        let start = crate::timer::Timer::start();
        let mut found = if options.stop_after_first {
            self.first_passes(image, options, mask)
        } else {
            let scans = scan_additional(image, options, mask);
            self.scan_boxes(image, options, mask, None, scans)
        };
        // An EAN-13 that was not asked for is a read of the frame's symbol, too.
        if found.reads.is_empty() && !found.other_ean13 && !options.partly_read {
            found.reads = self.look_again(image, options, mask, &found.tried);
        }
        if !options.stop_after_first {
            self.look_at_sheet(image, mask, &mut found.reads);
        }
        found.reads = distinct(found.reads);
        found.result(image, options, &start)
    }

    /// The passes of a first-hit scan, up to the first one that reads something. The cheap ones
    /// come first and hand on what they found, so that a frame without a code costs little more
    /// than in a full scan.
    fn first_passes(&mut self, image: Gray<'_>, options: ScanOptions, mask: u64) -> Found {
        let readers = WholeImage::new(image, options, mask);
        let linear = mask & LINEAR_MASK;
        let retail = linear & RETAIL_MASK != 0;
        let mut found = Found {
            unfinished: linear != 0,
            ..Found::default()
        };
        let sweep = || {
            let swept = readers.first_scans(&readers.groups(LINEAR_MASK));
            let reads = swept.iter().flat_map(|scan| scan.barcodes.clone());
            let reads = strong(reads.map(Read::additional).collect(), linear, image);
            (swept, reads)
        };
        let mut swept = Vec::new();
        if !retail {
            (swept, found.reads) = sweep();
            if !found.reads.is_empty() {
                return found;
            }
        }
        let mut voted = None;
        if linear != 0 {
            // EAN-13 includes UPC-A, and without it its left half could pass for a UPC-E.
            let formats = linear | if retail { EAN13 } else { 0 };
            let (vote, reads) = self.fast_profiles.with_source_cache(image, |sampler| {
                let mut vote = Voted::new(image, retail, sampler);
                let reads = vote.read_rows(image, formats, sampler).0.clone();
                (vote, reads)
            });
            found.reads = strong(reads, linear, image);
            if !found.reads.is_empty() {
                return found;
            }
            voted = Some(vote);
        }
        let quick = readers.groups(QUICK_MATRIX);
        let mut scans = readers.first_scans(&quick);
        let unread = |scans: &[Scan]| !scans.iter().any(reads_matrix);
        if linear != 0 && unread(&scans) {
            if retail {
                (swept, found.reads) = sweep();
                if !found.reads.is_empty() {
                    return found;
                }
            }
            found = self.scan_boxes(image, options, linear, voted, swept);
            if !printed(found.reads.clone(), image).is_empty() {
                return found;
            }
        }
        if unread(&scans) {
            let slow = readers.groups(!(LINEAR_MASK | QUICK_MATRIX));
            scans.extend(readers.first_scans(&slow));
            if unread(&scans) {
                scans = readers.retries(&[quick, slow].concat(), scans);
            }
            unread_copies(image, mask, &mut scans);
        }
        found.add(scans, options);
        found
    }

    /// The linear formats of `mask` in the `voted` boxes, beside what the `scans` of the whole
    /// image read, which are part of the result.
    fn scan_boxes(
        &mut self,
        image: Gray<'_>,
        options: ScanOptions,
        mask: u64,
        voted: Option<Voted>,
        mut scans: Vec<Scan>,
    ) -> Found {
        let mut found = Found::default();
        let (retail, voted) = if mask & RETAIL_MASK == 0 {
            (None, voted)
        } else {
            let sampler = &mut self.fast_profiles;
            let retail = pipeline::scan(image, mask, voted, &scans, sampler);
            (Some(retail), None)
        };
        if let Some(Retail { boxes, reads, .. }) = &retail {
            let retail = reads.long.iter().chain(&reads.short).cloned();
            found.reads = retail.filter_map(|read| requested(read, mask)).collect();
            found.unread = unread_boxes(options, &boxes.proposals);
            found.other_ean13 = !reads.long.is_empty();
        }
        // `DataBar` reads of a dense sheet would hide the symbols beside them.
        let other = |read: &&Read| {
            read.can_stop_early() && read.format as u64 & (DATA_BAR | DATA_BAR_EXPANDED) == 0
        };
        let linear = retail.iter().flat_map(|retail| &retail.linear.0);
        let known = found.reads.iter().chain(linear.filter(other));
        let size = [image.width, image.height];
        let patches = bar_patches::read(image.data, size, mask, options.effort, known, &scans);
        scans.extend(patches);
        if !options.partly_read && found.reads.is_empty() {
            unread_copies(image, mask & DATA_MATRIX, &mut scans);
        }
        found.add(scans, options);
        if mask & LINEAR_MASK != 0 {
            self.recover_linear_regions(image, options, mask, retail.as_ref(), voted, &mut found);
            found.unfinished = true;
        }
        if !options.partly_read && found.reads.is_empty() {
            let mut scans = Vec::new();
            unread_copies(image, mask & MAXI_CODE, &mut scans);
            found.add(scans, options);
        }
        if let Some(Retail { boxes, reads, .. }) = retail {
            found.tried = reads.tried;
            found.boxes = Some(boxes.proposals);
        }
        found
    }
}

/// What the passes over a frame read and left unread.
#[derive(Default)]
struct Found {
    reads: Vec<Read>,
    unread: Vec<Region>,
    unfinished: bool,
    /// The boxes that the retail scan looked for symbols in, for the diagnostics.
    boxes: Option<Vec<Proposal>>,
    /// Those whose gray levels it read.
    tried: Vec<Quad>,
    /// Whether it read an EAN-13, asked for or not.
    other_ean13: bool,
}

impl Found {
    /// Add the reads of the 2D readers and the linear sweep, and their unread regions where
    /// requested.
    fn add(&mut self, scans: Vec<Scan>, options: ScanOptions) {
        for scan in scans {
            let reads = scan.barcodes.into_iter().map(Read::additional);
            self.reads.extend(reads);
            if options.include_regions {
                self.unread.extend(reported_regions(scan.regions));
            }
            self.unfinished |= scan.unfinished;
        }
    }

    fn result(
        self,
        image: Gray<'_>,
        options: ScanOptions,
        start: &crate::timer::Timer,
    ) -> EngineScan {
        ranked_result(
            image,
            linear_duplicates::merge_output(self.reads, image),
            self.unread,
            self.unfinished,
            self.boxes.as_deref(),
            options,
            start,
        )
    }
}

/// The 2D formats whose readers cost little on a frame without them.
const QUICK_MATRIX: u64 =
    QR_CODE | MICRO_QR_CODE | RMQR_CODE | DATA_MATRIX | AZTEC | PDF417 | MAXI_CODE;

/// Whether a scan read a symbol that is not linear.
fn reads_matrix(scan: &Scan) -> bool {
    let mut reads = scan.barcodes.iter();
    reads.any(|read| read.format as u64 & LINEAR_MASK == 0)
}

/// The `reads` of the formats in `mask` with enough rows to end a first-hit scan at once.
fn strong(reads: Vec<Read>, mask: u64, image: Gray<'_>) -> Vec<Read> {
    let reads = printed(reads, image);
    let ends = |read: &Read| {
        let is_weak = read.format as u64 & MANY_ROWS != 0;
        read.can_stop_early() || is_weak && read.support >= FIRST_WEAK_SUPPORT
    };
    let long = reads.iter().filter(|read| read.format == Format::Ean13);
    let long: Vec<_> = long.map(|read| read.polygon).collect();
    let part = |read: &Read| {
        let center = middle(&read.polygon);
        read.format as u64 & SHORT_RETAIL != 0 && long.iter().any(|q| contains_point(center, q))
    };
    let reads = reads.into_iter().filter(|read| ends(read) && !part(read));
    reads.filter_map(|read| requested(read, mask)).collect()
}

/// Those of the `reads` that pass the checks of the final result.
fn printed(reads: Vec<Read>, image: Gray<'_>) -> Vec<Read> {
    let mut reads = linear_duplicates::merge_output(reads, image);
    drop_unprinted(&mut reads, image);
    reads
}

/// The checked reads in the order of their support, the `unread` regions that none of them
/// lies on, and the raw diagnostics of the scan, which list the `boxes` that it looked for
/// linear symbols in.
pub(crate) fn ranked_result(
    image: Gray<'_>,
    mut reads: Vec<Read>,
    unread: Vec<Region>,
    unfinished: bool,
    boxes: Option<&[Proposal]>,
    options: ScanOptions,
    start: &crate::timer::Timer,
) -> EngineScan {
    drop_unprinted(&mut reads, image);
    rank_reads(&mut reads);
    let unread = retain_unresolved(unread, &reads);
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.;
    let mut diagnostics = options.retain_diagnostics.then(|| {
        json!({
            "schemaVersion": 2, "mode": options.effort.name(), "elapsedMs": elapsed_ms,
            "localizationLimited": false,
            "scan": {"barcodes": reads, "unfinished": unfinished},
        })
    });
    if let Some(raw) = diagnostics.as_mut().filter(|_| options.include_regions) {
        raw["scan"]["regions"] = unread.iter().map(Region::diagnostics).collect();
        if let Some(boxes) = boxes {
            let boxes = boxes.iter();
            let boxes = boxes.map(|b| json!({"polygon": b.polygon, "score": b.score, "text": ""}));
            raw["localization"] = json!({"proposals": boxes.collect::<Vec<_>>(), "omitted": null, "workLimited": false});
        }
    }
    let barcodes = reads.into_iter().map(Read::into_public);
    let undecoded = unread.into_iter().map(Region::into_public);
    EngineScan {
        barcodes: barcodes.collect(),
        undecoded: undecoded.collect(),
        diagnostics,
    }
}

/// Whether `short`, read along a line (within about 18 degrees) parallel to `long`'s reading axis (its first edge),
/// lies within `long`'s extent along that axis and within `across` of its length across
/// it. A read outline covers only the rows that decoded; a fragment from other rows of
/// the same bars can lie beside it.
fn along_same_bars(long: &Quad, short: &Quad, across_limit: f64) -> bool {
    let axis = [long[1][0] - long[0][0], long[1][1] - long[0][1]];
    let length = axis[0].hypot(axis[1]);
    let short_axis = [short[1][0] - short[0][0], short[1][1] - short[0][1]];
    let short_length = short_axis[0].hypot(short_axis[1]);
    if length < 1. || short_length < 1. {
        return false;
    }
    let unit = [axis[0] / length, axis[1] / length];
    if (unit[0] * short_axis[0] + unit[1] * short_axis[1]).abs() < 0.95 * short_length {
        return false;
    }
    let (origin, [x, y]) = (long[0], middle(long));
    let across = |p: [f64; 2]| ((p[0] - x) * unit[1] - (p[1] - y) * unit[0]).abs();
    short.iter().all(|p| {
        let along = (p[0] - origin[0]) * unit[0] + (p[1] - origin[1]) * unit[1];
        (-0.05 * length..=1.05 * length).contains(&along)
    }) && across(middle(short)) <= across_limit * length
}

fn pharmacode_bars(read: &Read) -> Vec<bool> {
    read.text.parse().map(pharmacode::bars).unwrap_or_default()
}

/// MSI Plessey, the 2 of 5 variants and Pharmacode have no per-character check: a
/// threshold pass that erases part of a symbol can leave a fragment that still reads
/// (an MSI prefix whose last digit passes the mod-10 check, Industrial, IATA, Matrix or
/// Datalogic 2 of 5 digits before an erased run that looks like its stop and quiet zone, any run of
/// Pharmacode bars). Drop such a read
/// when a longer read of the same symbol that contains it covers it.
fn drop_unchecked_fragments(reads: &mut Vec<Read>) {
    let contains = |long: &Read, short: &Read| match short.format {
        Format::MsiPlessey => {
            long.text.len() > short.text.len() && long.text.starts_with(&short.text)
        }
        Format::Industrial25 | Format::Iata25 | Format::Matrix25 | Format::Datalogic25 => {
            long.text.len() > short.text.len() && long.text.contains(&short.text)
        }
        Format::Pharmacode => {
            let (long, short) = (pharmacode_bars(long), pharmacode_bars(short));
            long.len() > short.len() && long.windows(short.len()).any(|w| w == short)
        }
        _ => false,
    };
    let fragments: Vec<bool> = reads
        .iter()
        .map(|read| {
            reads.iter().any(|other| {
                other.format == read.format
                    && contains(other, read)
                    && (overlap_quads(&read.polygon, &other.polygon).0 >= 0.65
                        || (read.format != Format::MsiPlessey
                            && along_same_bars(&other.polygon, &read.polygon, 0.5)))
            })
        })
        .collect();
    let mut fragment = fragments.into_iter();
    reads.retain(|_| !fragment.next().unwrap_or(false));
    // Reads of the same opt-in bar code from rows of the same bars that the outline
    // merge left apart (small symbols give it little evidence): keep the first,
    // best-ranked one.
    let mut kept: Vec<Read> = Vec::with_capacity(reads.len());
    for read in reads.drain(..) {
        let duplicate = linear::is_unchecked_opt_in(read.format)
            && kept.iter().any(|other| {
                other.format == read.format
                    && other.text == read.text
                    && (overlap_quads(&read.polygon, &other.polygon).0 >= 0.65
                        || along_same_bars(&other.polygon, &read.polygon, 1.)
                        || along_same_bars(&read.polygon, &other.polygon, 1.))
            });
        if !duplicate {
            kept.push(read);
        }
    }
    *reads = kept;
}

/// Whether a read is of a linear format; 2D reads do not stop linear recovery.
pub(super) fn is_linear_read(read: &Read) -> bool {
    read.format as u64 & LINEAR_MASK != 0
}

/// Drop linear reads of periodic or two-dimensional textures (see [`crate::texture`]). A
/// merged outline can cross the bars obliquely where none of the detections merged into it
/// does: a read is kept when one of them passes, and then reports that outline.
fn drop_texture_reads(reads: &mut Vec<Read>, image: Gray<'_>) {
    reads.retain_mut(|read| {
        // A small UPC-E or EAN-8 can be read into the tall bars of a postal symbol
        // (see [`crate::texture::uneven_bars`]).
        let modules = match read.format {
            Format::Upce => 51.,
            Format::Ean8 => 67.,
            _ => 0.,
        };
        let texture = |q: &Quad| {
            texture::texture_read(image, q)
                || (modules > 0. && texture::uneven_bars(image, q, modules))
        };
        if !is_linear_read(read) || !texture(&read.polygon) {
            return true;
        }
        let source = read.sources.iter().find(|q| !texture(q));
        source.copied().is_some_and(|q| {
            read.polygon = q;
            true
        })
    });
}

/// Whether the read `q` of so many `digits` is an MSI Plessey symbol that the border of the image
/// cuts. Outside is taken for light, so its part up to there ends like a whole one, and no check
/// tells. An image tight around a symbol ends about as close on its other side.
pub(crate) fn is_cut(format: Format, digits: usize, q: &Quad, image: Gray<'_>) -> bool {
    /// Modules of margin that a symbol needs, and those on the other side of a cut one. A cut
    /// seldom leaves more than a wide space and a part of the narrow bar behind it. These are three
    /// modules at any width of the wide elements, as `modules` counts them as two.
    const MARGIN: [f64; 2] = [3., 6.];
    if format != Format::MsiPlessey {
        return false;
    }
    let ends = [lerp(q[0], q[3], 0.5), lerp(q[1], q[2], 0.5)];
    let modules = usize_f64(12 * digits + 7);
    let outside = |end: usize, margin: f64| {
        let [x, y] = lerp(ends[end], ends[1 - end], -margin / modules);
        let inside = |place: f64, size: usize| (0. ..=usize_f64(size - 1)).contains(&place);
        !inside(x, image.width) || !inside(y, image.height)
    };
    (0..2).any(|end| outside(end, MARGIN[0]) && !outside(1 - end, MARGIN[1]))
}

/// Drop the reads that are not printed symbols of their own.
fn drop_unprinted(reads: &mut Vec<Read>, image: Gray<'_>) {
    drop_texture_reads(reads, image);
    drop_unchecked_fragments(reads);
    reads.retain(|read| {
        read.format != Format::Pharmacode
            || !texture::goes_on(image, &read.polygon, &pharmacode_bars(read))
    });
    reads.retain(|read| !is_cut(read.format, read.text.len(), &read.polygon, image));
}

fn distinct(mut reads: Vec<Read>) -> Vec<Read> {
    reads.sort_by_key(|read| std::cmp::Reverse(read.support));
    let mut result: Vec<Read> = Vec::new();
    for read in reads {
        if !result.iter().any(|other| {
            other.text == read.text
                && other.format == read.format
                && other.structured_append == read.structured_append
                && other.reader_initialization.unwrap_or(false)
                    == read.reader_initialization.unwrap_or(false)
                && overlap_quads(&other.polygon, &read.polygon).0 >= 0.65
        }) {
            result.push(read);
        }
    }
    result
}

fn rank_reads(reads: &mut [Read]) {
    reads.sort_by_key(|read| std::cmp::Reverse(read.support));
    for (i, read) in reads.iter_mut().enumerate() {
        read.rank = Some(i + 1);
    }
}

/// The regions apart from each other that no read covers.
fn retain_unresolved(mut unread: Vec<Region>, reads: &[Read]) -> Vec<Region> {
    unread.retain(|region| {
        !reads
            .iter()
            .any(|read| covers(&read.polygon, &region.polygon))
    });
    distinct_regions(unread)
}

/// Whether a read is that of a region: it covers most of it, or a good part around its middle,
/// as in a box that holds the margins too. The middle one of three stacked labels does not.
pub(crate) fn covers(read: &Quad, region: &Quad) -> bool {
    let share = overlap_quads(region, read).1;
    share >= 0.65
        || share >= 0.4
            && contains_point(middle(read), region)
            && contains_point(middle(region), read)
}

fn distinct_regions(mut regions: Vec<Region>) -> Vec<Region> {
    regions.sort_by_key(|region| std::cmp::Reverse(region.support));
    let mut result: Vec<Region> = Vec::new();
    for region in regions {
        if !result.iter().any(|other| {
            other.format == region.format
                && overlap_quads(&other.polygon, &region.polygon).0 >= 0.65
        }) {
            result.push(region);
        }
    }
    result
}

/// The boxes of the retail scan as regions to report, if they are asked for.
fn unread_boxes(options: ScanOptions, boxes: &[Proposal]) -> Vec<Region> {
    let boxes = boxes.iter().filter(|_| options.include_regions);
    boxes.map(|b| Region::unknown(b.polygon)).collect()
}

/// Scan a bilinearly enlarged copy for QR, with results in source coordinates.
fn upscaled_qr_retry(
    pixels: &[u8],
    [width, height]: [usize; 2],
    factor: usize,
    request: Request,
) -> Scan {
    let (out_width, out_height) = (width * factor, height * factor);
    let f = usize_f32(factor);
    let source = |out: usize, limit: usize| {
        let position = ((usize_f32(out) + 0.5) / f - 0.5).clamp(0., usize_f32(limit - 1));
        let low = f32_usize(position);
        let high = (low + 1).min(limit - 1);
        (low, high, position - usize_f32(low))
    };
    let columns: Vec<_> = (0..out_width).map(|x| source(x, width)).collect();
    let mut larger = vec![0_u8; out_width * out_height];
    for (y, row) in larger.chunks_exact_mut(out_width).enumerate() {
        let (y0, y1, wy) = source(y, height);
        for (pixel, &(x0, x1, wx)) in row.iter_mut().zip(&columns) {
            let at = |yy: usize, xx: usize| f32::from(pixels[yy * width + xx]);
            let top = at(y0, x0) * (1. - wx) + at(y0, x1) * wx;
            let bottom = at(y1, x0) * (1. - wx) + at(y1, x1) * wx;
            *pixel = f32_u8((top * (1. - wy) + bottom * wy).round());
        }
    }
    let mut scan = scan_reader(&larger, [out_width, out_height], request);
    // Candidates of a failed enlargement would suppress the later recoveries,
    // which run only on frames without a QR candidate.
    if scan.barcodes.is_empty() {
        scan.regions.clear();
    }
    for polygon in scan
        .barcodes
        .iter_mut()
        .map(|value| &mut value.polygon)
        .chain(scan.regions.iter_mut().map(|value| &mut value.polygon))
    {
        for point in polygon {
            point[0] /= f;
            point[1] /= f;
        }
    }
    scan.unfinished = true;
    scan
}

/// Scan a copy reduced to `target_long` on its long side that samples one source
/// pixel per bin. An area-averaged copy read as many large photos.
fn scaled_matrix_retry(
    pixels: &[u8],
    [width, height]: [usize; 2],
    target_long: usize,
    request: Request,
) -> Scan {
    // u64 keeps the products exact where usize is 32 bits (WASM).
    let scale = |value: usize, numerator: usize, denominator: usize| {
        usize::try_from(value as u64 * numerator as u64 / denominator as u64).unwrap_or(usize::MAX)
    };
    let long = width.max(height);
    let out_width = scale(width, target_long, long).max(3);
    let out_height = scale(height, target_long, long).max(3);
    let x_source: Vec<_> = (0..out_width)
        .map(|x| scale(2 * x + 1, width, 2 * out_width).min(width - 1))
        .collect();
    let mut smaller = vec![0; out_width * out_height];
    for y in 0..out_height {
        let source_y = scale(2 * y + 1, height, 2 * out_height).min(height - 1);
        let source = &pixels[source_y * width..(source_y + 1) * width];
        let target = &mut smaller[y * out_width..(y + 1) * out_width];
        for (pixel, &x) in target.iter_mut().zip(&x_source) {
            *pixel = source[x];
        }
    }
    scaled_scan(&smaller, [out_width, out_height], [width, height], request)
}

/// A half-size copy of `pixels`, each pixel the rounded mean of a 2x2 block; an odd
/// last row or column is dropped.
fn halved_frame(pixels: &[u8], width: usize, height: usize) -> (usize, usize, Vec<u8>) {
    halved_by(pixels, width, height, |block| {
        let sum: u16 = block.into_iter().map(u16::from).sum();
        // At most (4 * 255 + 2) / 4 = 255.
        u8::try_from((sum + 2) / 4).unwrap_or(u8::MAX)
    })
}

/// [`halved_frame`] with what `join` makes of the four pixels of a block.
fn halved_by(
    pixels: &[u8],
    width: usize,
    height: usize,
    join: impl Fn([u8; 4]) -> u8,
) -> (usize, usize, Vec<u8>) {
    let (out_width, out_height) = (width / 2, height / 2);
    let mut smaller = vec![0_u8; out_width * out_height];
    for (y, target) in smaller.chunks_exact_mut(out_width.max(1)).enumerate() {
        let top = &pixels[2 * y * width..][..2 * out_width];
        let bottom = &pixels[(2 * y + 1) * width..][..2 * out_width];
        let blocks = top.as_chunks::<2>().0.iter().zip(bottom.as_chunks::<2>().0);
        for (pixel, (a, b)) in target.iter_mut().zip(blocks) {
            *pixel = join([a[0], a[1], b[0], b[1]]);
        }
    }
    (out_width, out_height, smaller)
}

/// Whether the centre of `inner` lies inside the convex quadrilateral `outer`.
fn centre_inside(inner: &[[f32; 2]; 4], outer: &[[f32; 2]; 4]) -> bool {
    let [inner, outer] = [inner, outer].map(|q| q.map(|p| p.map(f64::from)));
    contains_point(middle(&inner), &outer)
}

/// Map the polygons of a scan of a `[out_width, out_height]` copy to `[width, height]`.
fn scale_polygons(
    scan: &mut Scan,
    [out_width, out_height]: [usize; 2],
    [width, height]: [usize; 2],
) {
    let scale_x = usize_f32(width) / usize_f32(out_width);
    let scale_y = usize_f32(height) / usize_f32(out_height);
    for polygon in scan
        .barcodes
        .iter_mut()
        .map(|value| &mut value.polygon)
        .chain(scan.regions.iter_mut().map(|value| &mut value.polygon))
    {
        for point in polygon {
            point[0] *= scale_x;
            point[1] *= scale_y;
        }
    }
}

/// Scan a reduced copy and map its polygons back to source coordinates.
fn scaled_scan(smaller: &[u8], out_size: [usize; 2], size: [usize; 2], request: Request) -> Scan {
    let mut scan = scan_reader(smaller, out_size, request);
    scale_polygons(&mut scan, out_size, size);
    scan.unfinished = true;
    scan
}

/// A copy of `pixels` whose long side is `target_long`, each pixel the rounded mean of
/// four by four samples spread over its area.
fn averaged_pixels(
    pixels: &[u8],
    [width, height]: [usize; 2],
    target_long: usize,
) -> ([usize; 2], Vec<u8>) {
    let out = [width, height].map(|side| (side * target_long / width.max(height)).max(3));
    let samples = |index: usize, out: usize, source: usize| -> [usize; 4] {
        let start = index * source / out;
        let span = (index + 1) * source / out - start;
        std::array::from_fn(|i| start + (2 * i + 1) * span / 8)
    };
    let columns: Vec<_> = (0..out[0]).map(|x| samples(x, out[0], width)).collect();
    let mut smaller = Vec::with_capacity(out[0] * out[1]);
    // The sums of the four rows sampled for a row of the copy.
    let mut sums = vec![0_u16; width];
    for y in 0..out[1] {
        let [a, b, c, d] = samples(y, out[1], height).map(|row| &pixels[row * width..][..width]);
        for ((((sum, a), b), c), d) in sums.iter_mut().zip(a).zip(b).zip(c).zip(d) {
            *sum = u16::from(*a) + u16::from(*b) + u16::from(*c) + u16::from(*d);
        }
        smaller.extend(columns.iter().map(|columns| {
            let sum: u16 = columns.iter().map(|&x| sums[x]).sum();
            // At most (16 * 255 + 8) / 16 = 255.
            u8::try_from((sum + 8) / 16).unwrap_or(u8::MAX)
        }));
    }
    (out, smaller)
}

pub(crate) fn contains_point(point: [f64; 2], quad: &Quad) -> bool {
    if !point.iter().all(|v| v.is_finite()) || !quad.iter().flatten().all(|v| v.is_finite()) {
        return false;
    }
    let (mut positive, mut negative, mut area) = (false, false, 0.0_f64);
    for i in 0..4 {
        let (a, b) = (quad[i], quad[(i + 1) % 4]);
        let cross = (b[0] - a[0]) * (point[1] - a[1]) - (b[1] - a[1]) * (point[0] - a[0]);
        positive |= cross > 1e-6;
        negative |= cross < -1e-6;
        area += a[0] * b[1] - b[0] * a[1];
    }
    area.abs() > 1e-6 && !(positive && negative)
}

/// Whether one of `coverage` contains all of `polygon`.
pub(crate) fn covered(polygon: &Quad, coverage: &[Quad]) -> bool {
    coverage
        .iter()
        .any(|quad| polygon.iter().all(|point| contains_point(*point, quad)))
}

/// Broad selections also retain the existing full-image readers, including their
/// complementary linear detections. Pure `Common1D` never pays for this pass. `reads` are
/// those of the localized boxes.
pub(crate) fn fast_additional(
    image: Gray<'_>,
    options: ScanOptions,
    mask: u64,
    reads: &[Read],
) -> (Vec<Read>, Vec<Region>) {
    let mut scans = scan_additional(image, options, mask);
    if !(options.stop_after_first && scans.iter().any(|scan| !scan.barcodes.is_empty())) {
        let size = [image.width, image.height];
        let effort = options.effort;
        scans.extend(bar_patches::read(
            image.data, size, mask, effort, reads, &scans,
        ));
    }
    let mut reads = Vec::new();
    let mut unread = Vec::new();
    for scan in scans {
        reads.extend(scan.barcodes.into_iter().map(Read::additional));
        if options.include_regions {
            unread.extend(reported_regions(scan.regions));
        }
    }
    (distinct(reads), unread)
}

/// The readers that scan the image apart from each other, each with its formats and effort:
/// those of the `swept` linear formats first and QR Code, usually the heaviest, last, as
/// [`matrix_frontend::concurrent`] wants it.
fn reader_groups(swept: u64, matrix: u64, effort: Effort) -> Vec<(u64, usize)> {
    // QR Code and MaxiCode beside other 2D formats have groups of their own, so they get the
    // reader and recoveries of a single-format selection.
    let together = if matrix.is_power_of_two() {
        matrix
    } else {
        matrix & !(QR_CODE | MAXI_CODE)
    };
    let apart = matrix & !together;
    let groups = [together, apart & MAXI_CODE, apart & QR_CODE].map(|formats| {
        let only_qr = formats & !(QR_CODE | MICRO_QR_CODE) == 0;
        (formats, usize::from(effort.is_medium() || !only_qr))
    });
    let groups = [(swept, 0)].into_iter().chain(groups);
    groups.filter(|&(formats, _)| formats != 0).collect()
}

/// Scan a half-size copy of the frame. A located but unread region may hold a symbol too fine
/// for the copy: the frame is then read again at full size, by `full`, keeping the copy's
/// other reads. With `any_read`, a verified read of the copy is enough.
fn halved_scan(
    pixels: &[u8],
    [width, height]: [usize; 2],
    request: Request,
    any_read: bool,
    full: impl FnOnce() -> Scan,
) -> Scan {
    let (half_width, half_height, smaller) = halved_frame(pixels, width, height);
    let half = [half_width, half_height];
    let mut scan = scan_reader(&smaller, half, request);
    scale_polygons(&mut scan, half, half.map(|side| 2 * side));
    let unread = scan.regions.iter().any(|region| {
        let mut reads = scan.barcodes.iter();
        !reads.any(|read| centre_inside(&region.polygon, &read.polygon))
    });
    if !unread || (any_read && reads_matrix(&scan)) {
        return scan;
    }
    let mut full = full();
    for read in scan.barcodes {
        if !full.barcodes.iter().any(|other| {
            centre_inside(&read.polygon, &other.polygon)
                || centre_inside(&other.polygon, &read.polygon)
        }) {
            full.barcodes.push(read);
        }
    }
    full
}

/// The readers that scan the whole image, and what they share.
struct WholeImage<'a> {
    image: Gray<'a>,
    options: ScanOptions,
    /// The selected formats, and the linear ones of them that the image is swept for.
    mask: u64,
    swept: u64,
    /// The 2D reader groups threshold the same pixels. Groups that run one after another
    /// pass the threshold cache on; a group that finds it taken (on another thread)
    /// starts its own. Thresholds are deterministic, so every group reads the same.
    thresholds: std::sync::Mutex<Option<Thresholds<'a>>>,
}

impl<'a> WholeImage<'a> {
    fn new(image: Gray<'a>, options: ScanOptions, mask: u64) -> Self {
        // Low sweeps the image for every linear format that is not read in its boxes alone.
        // Medium reads them in localized boxes. It sweeps every image for `DataBar`, whose
        // stacked rows no box shows, large frames for Code 128 and Code 39, as the many small
        // fields of label photos vanish on the 768-pixel localization raster, and with no retail
        // format selected every frame for ITF and Code 128.
        let swept = mask
            & if options.effort.is_medium() {
                let large = is_large_frame(image.width, image.height);
                let retail = mask & RETAIL_MASK != 0;
                DATA_BAR
                    | DATA_BAR_EXPANDED
                    | (if large { CODE128 | CODE39 } else { 0 })
                    | (if retail { 0 } else { CODE128 | ITF })
            } else {
                LINEAR_MASK & !PRIMARY_RETAIL
            };
        let thresholds = Thresholds::new(image.data, image.width, image.height);
        Self {
            image,
            options,
            mask,
            swept,
            thresholds: std::sync::Mutex::new(Some(thresholds)),
        }
    }

    /// The [`reader_groups`] for the `formats` among the selected ones. A first-hit scan stops
    /// after a 2D read: QR Code, the most common, comes first and the linear formats last.
    fn groups(&self, formats: u64) -> Vec<(u64, usize)> {
        let matrix = self.mask & BUILT & !LINEAR_MASK;
        let [swept, matrix] = [self.swept, matrix].map(|selected| selected & formats);
        let mut groups = reader_groups(swept, matrix, self.options.effort);
        if self.options.stop_after_first {
            groups.sort_by_key(|group| (group.0 & LINEAR_MASK != 0, group.0 != QR_CODE));
        }
        groups
    }

    /// The first scan of each group, in a first-hit scan up to the first with a 2D read.
    fn first_scans(&self, groups: &[(u64, usize)]) -> Vec<Scan> {
        if !self.options.stop_after_first {
            return matrix_frontend::concurrent(groups, &|group, level| self.scan(group, level));
        }
        let scan = |group, level| matrix_frontend::stopping_on_read(|| self.scan(group, level));
        matrix_frontend::concurrent_until(groups, &scan, reads_matrix)
    }

    fn scan(&self, selected: u64, level: usize) -> Scan {
        let Gray {
            data,
            width,
            height,
            ..
        } = self.image;
        let request = self.options.effort.request(selected, level);
        if selected & LINEAR_MASK != 0 {
            return scan_reader(data, [width, height], request);
        }
        let full = || {
            let shared = self.thresholds.lock().ok();
            let shared = shared.and_then(|mut shared| shared.take());
            let mut images = shared.unwrap_or_else(|| Thresholds::new(data, width, height));
            let scan = scan_reader_with(data, [width, height], request, &mut images);
            if let Ok(mut shared) = self.thresholds.lock() {
                *shared = Some(images);
            }
            scan
        };
        if selected == DATA_MATRIX
            && self.options.effort.is_medium()
            && width.max(height) > HALVED_MATRIX_SIDE
            && width.min(height) >= 6
        {
            let any_read = self.options.stop_after_first;
            return halved_scan(data, [width, height], request, any_read, full);
        }
        full()
    }

    /// What the `first_scans` of the `groups` left unread again: with them, the scans of altered
    /// copies and of places in the image.
    fn retries(&self, groups: &[(u64, usize)], first_scans: Vec<Scan>) -> Vec<Scan> {
        let matrix = self.mask & BUILT & !LINEAR_MASK;
        if matrix == 0 {
            return first_scans;
        }
        let (image, effort) = (self.image, self.options.effort);
        let (pixels, size) = (image.data, [image.width, image.height]);
        let mut scans = Vec::new();
        // Noise splits the large modules of a symbol, and halving the frame averages it out.
        let unread = !first_scans.iter().any(reads_matrix);
        if effort.is_medium() && unread && noisy(image) {
            let (w, h, copy) = halved_frame(pixels, size[0], size[1]);
            let matrix_groups = groups.iter().filter(|group| group.0 & LINEAR_MASK == 0);
            scans.extend(matrix_groups.map(|&(selected, level)| {
                let request = effort.request(selected, level);
                let mut scan = scaled_scan(&copy, [w, h], [2 * w, 2 * h], request);
                scan.regions.clear();
                scan
            }));
        }
        for (&(selected, level), mut scan) in groups.iter().zip(first_scans) {
            let request = effort.request(selected, level);
            let mut retries = reduced_copies(pixels, size, effort, matrix, request, &scan);
            // Tiny frames (thumbnails, cropped symbols) whose modules span about two
            // pixels read better enlarged. Camera frames, 640x480 and up, never take
            // this pass: there it would add a whole scan to every frame without QR.
            if selected == QR_CODE && scan.barcodes.is_empty() && size[0].max(size[1]) <= 300 {
                retries.push(upscaled_qr_retry(pixels, size, 3, request));
            }
            if effort.is_medium() && selected & LINEAR_MASK == 0 {
                let crops = matrix_retries(pixels, size, selected, &mut scan, &retries);
                retries.extend(crops);
            }
            scans.push(scan);
            scans.extend(retries);
        }
        scans.push(small_symbols::read(image, matrix, self.options, &scans));
        // Foreground thresholds for unresolved QR frames.
        if effort.is_medium()
            && qr_foreground_wanted(self.mask, matrix, size[0] * size[1], &scans)
            && pixels.iter().any(|&value| value != 0 && value != 255)
        {
            let foreground = qr_frontend::scan_foreground(pixels, size[0], size[1]);
            scans.push(foreground);
        }
        scans
    }
}

/// Whether most pixels of a grid differ from the mean of their neighbours in the row, as they do
/// in a noisy picture. Black and white ones, where a camera clips its noise, do not count.
fn noisy(image: Gray<'_>) -> bool {
    const PLACES: usize = 64;
    let (width, height) = (image.width, image.height);
    if width.min(height) < 4 * PLACES {
        return false;
    }
    let place = |i: usize, side: usize| (2 * i + 1) * side / (2 * PLACES);
    let (mut all, mut rough) = (0, 0);
    for y in 0..PLACES {
        let row = &image.data[place(y, height) * width..][..width];
        for x in (0..PLACES).map(|x| place(x, width)) {
            let [left, level, right] = [row[x - 1], row[x], row[x + 1]].map(i32::from);
            if (8..248).contains(&level) {
                all += 1;
                rough += usize::from((left + right - 2 * level).abs() >= 4);
            }
        }
    }
    4 * all >= PLACES * PLACES && 4 * rough >= 3 * all
}

/// The scans of the whole image, up to the first with a 2D read in a first-hit scan.
fn scan_additional(image: Gray<'_>, options: ScanOptions, mask: u64) -> Vec<Scan> {
    let readers = WholeImage::new(image, options, mask);
    let groups = readers.groups(!0);
    if groups.is_empty() {
        return Vec::new();
    }
    let scans = readers.first_scans(&groups);
    if options.stop_after_first && scans.iter().any(reads_matrix) {
        // A decoded matrix symbol needs no linear texture or fragment checks.
        return scans;
    }
    readers.retries(&groups, scans)
}

/// The unread regions of a scan as results list them. A Data Matrix candidate with only a
/// fair border is retried on its crop but not listed: it is often texture.
fn reported_regions(regions: Vec<regions::Region>) -> impl Iterator<Item = Region> {
    regions
        .into_iter()
        .filter(|region| !fair_data_matrix(region))
        .map(|region| Region {
            format: Some(region.format),
            polygon: region.polygon.map(|point| point.map(f64::from)),
            support: region.support as u64,
            localization_score: Some(f64::from(region.localization_score)),
        })
}

/// Longest side of the copy that [`unread_copies`] searches.
const UNREAD_COPY_SIDE: usize = 1024;

/// Look again at a small copy of a frame of which the `scans` read nothing, for those of the
/// formats in `mask` that read there: `MaxiCode` with a threshold for blurred and shaded symbols,
/// and Data Matrix symbols of dots or of modules tens of pixels wide, beyond what its localizer
/// expects. The darkest pixels of the copy join the dots.
fn unread_copies(image: Gray<'_>, mask: u64, scans: &mut Vec<Scan>) {
    let is_unread = scans.iter().all(|scan| scan.barcodes.is_empty());
    if mask & BUILT & (MAXI_CODE | DATA_MATRIX) == 0 || !is_unread {
        return;
    }
    let mut size = [image.width, image.height];
    let mut copy = Cow::Borrowed(image.data);
    let mut scale = 1;
    while size[0].max(size[1]) > UNREAD_COPY_SIDE && size[0].min(size[1]) > 1 {
        let (width, height, half) = halved_frame(&copy, size[0], size[1]);
        (size, copy, scale) = ([width, height], half.into(), 2 * scale);
    }
    let mut read = |pixels: &[u8], size: [usize; 2], scale: usize, mask, mode| {
        let request = Request {
            mask,
            effort: 2,
            mode,
        };
        let mut scan = scan_reader(pixels, size, request);
        scale_polygons(&mut scan, size, size.map(|side| side * scale));
        // Unread places are listed as the scans of the whole frame show them.
        scan.regions.clear();
        let is_read = !scan.barcodes.is_empty();
        scans.push(scan);
        is_read
    };
    if mask & MAXI_CODE != 0 && read(&copy, size, scale, MAXI_CODE, DetectorMode::CloseMaxiCode) {
        return;
    }
    // A smaller frame shows its dots and modules to the localizer.
    if mask & DATA_MATRIX != 0
        && size[0].max(size[1]) > UNREAD_COPY_SIDE / 2
        && size[0].min(size[1]) > 1
    {
        let darkest = |block: [u8; 4]| block.into_iter().fold(u8::MAX, u8::min);
        let (width, height, joined) = halved_by(&copy, size[0], size[1], darkest);
        read(
            &joined,
            [width, height],
            2 * scale,
            DATA_MATRIX,
            DetectorMode::JoinedDataMatrixCopy,
        );
    }
}

/// Whether the foreground-threshold QR pass runs. Extra foreground thresholds reach
/// unresolved QR frames without a surviving region; discovery is bounded to
/// Full-HD-sized inputs. QR-only selections always take this fixed-cost pass, mixed
/// selections only on small frames without a QR region, so Medium stays fast on camera
/// frames without QR. Reads of other formats do not stop it.
fn qr_foreground_wanted(mask: u64, matrix: u64, pixel_count: usize, scans: &[Scan]) -> bool {
    let selected = mask & !SHORT_RETAIL == QR_CODE
        || (matrix & QR_CODE != 0 && pixel_count <= SMALL_FRAME_PIXELS);
    selected
        && pixel_count <= QR_RECOVERY_MAX_PIXELS
        && !scans.iter().any(has_qr_read)
        && !scans.iter().any(has_qr_region)
}

/// Whether a scan read a QR symbol.
fn has_qr_read(scan: &Scan) -> bool {
    scan.barcodes
        .iter()
        .any(|read| read.format == Format::QrCode)
}

/// Whether a scan left a QR candidate region.
fn has_qr_region(scan: &Scan) -> bool {
    scan.regions
        .iter()
        .any(|region| region.format == Format::QrCode)
}

/// Scans of reduced copies of a frame above Full HD in which `scan`, the first pass of
/// `request`, read nothing: one of QR in Low, and up to two of QR or `MaxiCode` in Medium.
/// Groups of several formats keep their first pass. `matrix` are all selected 2D formats.
fn reduced_copies(
    pixels: &[u8],
    size: [usize; 2],
    effort: Effort,
    matrix: u64,
    request: Request,
    scan: &Scan,
) -> Vec<Scan> {
    let mut retries = Vec::new();
    if !scan.barcodes.is_empty() || !exceeds_full_hd(size[0], size[1]) {
        return retries;
    }
    let mask = request.mask;
    // In a mixed 2D selection, MaxiCode and the finer QR scale run only where an earlier scan
    // left a candidate, so that other selections do not pay for them on every large image.
    let mut candidate = matrix == mask || !scan.regions.is_empty();
    let sides: &[usize] = match mask {
        QR_CODE if !effort.is_medium() => &[960],
        // A second, finer scale when the coarse one reads nothing; shadowed large photos
        // often decode at one but not the other.
        QR_CODE => &[960, 1280],
        MAXI_CODE if effort.is_medium() && candidate => &[1600, 1200],
        _ => &[],
    };
    for (i, &long_side) in sides.iter().enumerate() {
        if i > 0 && !candidate {
            break;
        }
        let retry = scaled_matrix_retry(pixels, size, long_side, request);
        let decoded = !retry.barcodes.is_empty();
        candidate |= !retry.regions.is_empty();
        retries.push(retry);
        if decoded {
            break;
        }
    }
    retries
}

#[cfg(test)]
mod strong_tests {
    use super::*;

    #[test]
    fn a_first_hit_has_many_rows_and_is_no_part_of_an_ean13() {
        let pixels = vec![255; 400 * 100];
        let read = |format, text: &str, support, [left, right]: [f64; 2]| {
            let outline = [[left, 20.], [right, 20.], [right, 80.], [left, 80.]];
            Read::new(format, text.into(), outline, support)
        };
        let count =
            |reads: &[Read], mask| strong(reads.to_vec(), mask, Gray::new(&pixels, 400, 100)).len();
        for (rows, found) in [(5, 0), (6, 1)] {
            let msi = read(Format::MsiPlessey, "1234", rows, [100., 300.]);
            assert_eq!(count(&[msi], MSI_PLESSEY), found);
        }
        let short = read(Format::Upce, "01234565", 20, [110., 200.]);
        let long = read(Format::Ean13, "4003994155486", 20, [100., 300.]);
        assert_eq!(count(std::slice::from_ref(&short), UPCE), 1);
        assert_eq!(count(&[short, long], UPCE), 0);
    }
}

#[cfg(test)]
mod containment_tests {
    use super::contains_point;

    #[test]
    fn quads_contain_their_border_but_not_other_points() {
        let quad = [[0., 0.], [10., 0.], [10., 10.], [0., 10.]];
        assert!(contains_point([0., 5.], &quad));
        assert!(!contains_point([11., 5.], &quad));
        assert!(!contains_point([0., 0.], &[[0., 0.]; 4]));
        assert!(!contains_point([f64::NAN, 0.], &quad));
    }
}

#[cfg(test)]
mod fragment_tests {
    use super::drop_unchecked_fragments;
    use crate::Format;
    use crate::scanner::Quad;
    use crate::scanner::read::Read;

    fn read(format: Format, text: &str, polygon: Quad) -> Read {
        Read::new(format, text.into(), polygon, 3)
    }

    #[test]
    fn a_fragment_beside_the_full_outline_of_the_same_bars_is_dropped() {
        // The full read covers rows 100-160; the fragment decoded on rows 180-190.
        let full = read(
            Format::Industrial25,
            "286503",
            [[0., 100.], [300., 100.], [300., 160.], [0., 160.]],
        );
        let fragment = read(
            Format::Industrial25,
            "286",
            [[20., 180.], [170., 180.], [170., 190.], [20., 190.]],
        );
        let mut reads = vec![full.clone(), fragment.clone()];
        drop_unchecked_fragments(&mut reads);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "286503");
        // A second read of the same symbol from other rows is dropped too.
        let mut beside = full.clone();
        beside.polygon = [[5., 175.], [305., 175.], [305., 215.], [5., 215.]];
        let mut reads = vec![full.clone(), beside];
        drop_unchecked_fragments(&mut reads);
        assert_eq!(reads.len(), 1);
        // A symbol farther away than half the length, or crossing the axis, stays.
        for polygon in [
            [[20., 320.], [170., 320.], [170., 330.], [20., 330.]],
            [[100., 0.], [100., 150.], [110., 150.], [110., 0.]],
        ] {
            let mut separate = fragment.clone();
            separate.polygon = polygon;
            let mut reads = vec![full.clone(), separate];
            drop_unchecked_fragments(&mut reads);
            assert_eq!(reads.len(), 2);
        }
    }
}

#[cfg(test)]
mod result_tests;

#[cfg(test)]
mod shared_threshold_tests;

#[cfg(test)]
mod texture_tests;

/// A read if its format is in `mask`; an EAN-13 number that is one of UPC-A becomes that
/// where UPC-A is selected.
pub(crate) fn requested(mut read: Read, mask: u64) -> Option<Read> {
    if read.format == Format::Ean13 && mask & UPCA != 0 && read.text.starts_with('0') {
        read.text.remove(0);
        read.format = Format::Upca;
    }
    (mask & read.format as u64 != 0).then_some(read)
}

#[cfg(test)]
mod requested_tests {
    use super::{EAN8, EAN13, Read, UPCA, requested};
    use crate::Format;

    #[test]
    fn upca_numbers_are_ean13_unless_upca_is_selected() {
        let name = |format, text: &str, mask| {
            let read = Read::new(format, text.into(), [[0.; 2]; 4], 3);
            requested(read, mask).map(|read| (read.format, read.text))
        };
        let is = |format, text: &str| Some((format, text.to_string()));
        let (upca, ean13) = ("0036000291452", "4006381333931");
        assert_eq!(
            name(Format::Ean13, upca, EAN13 | UPCA),
            is(Format::Upca, &upca[1..])
        );
        assert_eq!(name(Format::Ean13, upca, EAN13), is(Format::Ean13, upca));
        assert_eq!(
            name(Format::Ean13, ean13, EAN13 | UPCA),
            is(Format::Ean13, ean13)
        );
        assert_eq!(name(Format::Ean13, ean13, UPCA), None);
        assert_eq!(
            name(Format::Ean8, "96385074", EAN8),
            is(Format::Ean8, "96385074")
        );
        assert_eq!(name(Format::Ean8, "96385074", EAN13), None);
    }
}

/// The formats whose regions get a crop retry.
const RETRIED: u64 =
    QR_CODE | MICRO_QR_CODE | RMQR_CODE | MICRO_PDF417 | DATA_MATRIX | AZTEC | MAXI_CODE;

/// Localization score of a QR region whose timing patterns read without error.
const LOCATED_QR_SCORE: f32 = 1.;

/// Unresolved matrix regions retried per frame. The crop pixel budget bounds the work; a
/// sheet of small symbols leaves many small regions within it, often before any of its
/// symbols is read.
const REGION_RETRIES: usize = 32;
/// Copies of a Data Matrix region's crop. The plain crop is left out: on photos it reads
/// only what other passes read too.
const DATA_MATRIX_COPIES: &[CropCopy] = &[CropCopy::Sharpened, CropCopy::Doubled];
/// Pixels that the crop retries of one frame's pending matrix regions share.
const CROP_PIXELS: usize = 65_536;
/// Pixels of the one crop per frame outside that allowance: a QR region whose timing
/// patterns read without error, larger than what is left of [`CROP_PIXELS`].
const LOCATED_CROP_PIXELS: usize = 131_072;
/// Whether `region` is a Data Matrix candidate whose border is only fair, not clean.
fn fair_data_matrix(region: &regions::Region) -> bool {
    region.format == Format::DataMatrix && region.localization_score < dm_detect::CLEAN_REGION_SCORE
}

/// Localized crop retries of pending matrix regions under one pixel allowance for the
/// whole matrix group, independent of how many formats are enabled. Initial readers
/// have already tried every format; finder hints prioritize bounded recovery without
/// discarding pending regions. A region that an `earlier` retry of the frame (a scaled
/// copy) has read is not retried.
fn matrix_retries(
    pixels: &[u8],
    [width, height]: [usize; 2],
    mask: u64,
    scan: &mut Scan,
    earlier: &[Scan],
) -> Vec<Scan> {
    let retry_crop = |region: &_, reader: &_, window| {
        signal_recovery::region_retries(pixels, width, window, region, reader)
    };
    matrix_crops(pixels, [width, height], mask, scan, earlier, retry_crop)
}

/// [`matrix_retries`] with the crop retry of a region (`retry_crop`: the region, how to
/// read it and its crop window) passed in.
fn matrix_crops(
    pixels: &[u8],
    [width, height]: [usize; 2],
    mask: u64,
    scan: &mut Scan,
    earlier: &[Scan],
    mut retry_crop: impl FnMut(&regions::Region, &signal_recovery::CropReader, [usize; 4]) -> Vec<Scan>,
) -> Vec<Scan> {
    let mut crop_budget = CROP_PIXELS;
    let mut reduced = 1;
    let mut located_crop = LOCATED_CROP_PIXELS;
    // Texture with a fair border fails every copy, each a whole scan.
    let mut fair_crops = 1;
    let mut retries: Vec<Scan> = Vec::new();
    // Pending recovery remains unfinished even when its shared allowance or
    // crop size cap prevents a retry, including candidates beyond those retried.
    scan.unfinished |= scan.regions.iter().any(|region| {
        mask & RETRIED & region.format as u64 != 0
            && !fair_data_matrix(region)
            && !scan.barcodes.iter().any(|read| {
                read.format == region.format
                    && signal_recovery::covered(region.polygon, read.polygon)
            })
    });
    // Fair Data Matrix borders, often texture, queue after the other regions, best first.
    let regions = &scan.regions;
    let mut fair: Vec<_> = regions.iter().filter(|r| fair_data_matrix(r)).collect();
    fair.sort_by(|a, b| b.localization_score.total_cmp(&a.localization_score));
    let order = regions
        .iter()
        .filter(|region| !fair_data_matrix(region))
        .chain(fair);
    for region in order.take(REGION_RETRIES) {
        let hinted = region.format as u64;
        if mask & RETRIED & hinted == 0 {
            continue;
        }
        // Only complete containment can skip a localized retry. Small decoded
        // matrix polygons cannot suppress a larger unresolved candidate.
        if scan
            .barcodes
            .iter()
            .chain(earlier.iter().chain(&retries).flat_map(|s| &s.barcodes))
            .any(|r| {
                r.format == region.format && signal_recovery::covered(region.polygon, r.polygon)
            })
        {
            continue;
        }
        let is_fair = fair_data_matrix(region);
        if is_fair && fair_crops == 0 {
            continue;
        }
        let reader = signal_recovery::CropReader {
            mask: hinted,
            mode: if is_fair {
                DetectorMode::FairDataMatrixCrop
            } else {
                Effort::Medium.detector()
            },
            copies: if is_fair {
                &[CropCopy::Sharpened]
            } else if hinted == DATA_MATRIX {
                DATA_MATRIX_COPIES
            } else {
                CropCopy::ALL
            },
        };
        // A QR region whose timing patterns read without error is a located symbol whose
        // data did not decode. One that no crop allowance holds is retried once per frame
        // on a reduced copy; the first one too large for what the shared allowance has left
        // takes its own larger crop, so it does not use up what the other regions share.
        let located = hinted == QR_CODE && region.localization_score >= LOCATED_QR_SCORE;
        let crop = signal_recovery::crop_bounds(&region.polygon, width, height);
        if located && let Some(window @ [x0, y0, x1, y1]) = crop {
            let area = (x1 - x0) * (y1 - y0);
            if area > LOCATED_CROP_PIXELS {
                if reduced > 0 {
                    reduced -= 1;
                    retries.push(signal_recovery::reduced_retry(
                        pixels, width, window, hinted,
                    ));
                }
                continue;
            }
            if area > crop_budget && area <= located_crop {
                located_crop = 0;
                let window = signal_recovery::crop_window(region, [width, height], area);
                if let Some(window) = window {
                    retries.extend(retry_crop(region, &reader, window));
                }
                continue;
            }
        }
        let window = signal_recovery::crop_window(region, [width, height], crop_budget);
        if let Some(window @ [x0, y0, x1, y1]) = window {
            crop_budget -= (x1 - x0) * (y1 - y0);
            // A fair region takes the frame's slot only when its crop runs.
            fair_crops -= usize::from(is_fair);
            retries.extend(retry_crop(region, &reader, window));
        }
    }
    retries
}

#[cfg(test)]
mod matrix_budget_tests {
    use super::{CropCopy, DATA_MATRIX, DetectorMode, Effort, QR_CODE, matrix_retries};
    use crate::Format;
    use crate::multiformat::numeric::usize_f32;
    use crate::multiformat::{Detection, Scan, regions};
    use crate::scanner::signal_recovery;
    #[test]
    fn no_pending_candidates_do_not_invent_work() {
        let mut scan = Scan::default();
        assert!(
            matrix_retries(&[255; 64], [8, 8], QR_CODE | DATA_MATRIX, &mut scan, &[]).is_empty()
        );
        assert!(!scan.unfinished);
    }

    #[test]
    fn micro_qr_and_maxicode_regions_are_cropped() {
        let pending = |format| Scan {
            regions: vec![regions::Region {
                format,
                polygon: [[50., 50.], [90., 50.], [90., 90.], [50., 90.]],
                localization_score: 1.,
                support: 1,
            }],
            ..Scan::default()
        };
        let pixels = vec![255; 200 * 200];
        // Three crop methods, none of which reads the blank crop.
        for format in [
            Format::MicroQrCode,
            Format::MicroPdf417,
            Format::RmQrCode,
            Format::MaxiCode,
        ] {
            let mut scan = pending(format);
            let crops = matrix_retries(&pixels, [200, 200], format as u64, &mut scan, &[]);
            assert_eq!(crops.len(), 3);
            assert!(scan.unfinished);
        }
    }

    /// Reads of the crop retries of a frame with `rows` drawn at 4 pixels per module from
    /// (100, 100), listed as a `format` region after a blank fair Data Matrix region whose
    /// crop alone (side * 1.4 + 16 pixels square) takes all but 5,000 pixels of the shared
    /// allowance.
    fn fair_region_first(rows: &[&str], format: Format, score: f32, mask: u64) -> Vec<String> {
        let (width, height) = (1200, 600);
        let mut pixels = vec![235; width * height];
        for (row, bits) in rows.iter().enumerate() {
            for (column, bit) in bits.bytes().enumerate() {
                if bit == b'1' {
                    for y in 0..4 {
                        let start = (100 + row * 4 + y) * width + 100 + column * 4;
                        pixels[start..start + 4].fill(20);
                    }
                }
            }
        }
        let region = |format, polygon, localization_score| regions::Region {
            format,
            polygon,
            localization_score,
            support: 1,
        };
        let budget = usize_f32(super::CROP_PIXELS);
        let side = ((budget - 5000.).sqrt() - 17.) / 1.4;
        let fair = [
            [600., 100.],
            [600. + side, 100.],
            [600. + side, 100. + side],
            [600., 100. + side],
        ];
        let end = usize_f32(100 + 4 * rows.len());
        let symbol = [[100., 100.], [end, 100.], [end, end], [100., end]];
        let mut scan = Scan {
            regions: vec![
                region(Format::DataMatrix, fair, 0.9),
                region(format, symbol, score),
            ],
            ..Scan::default()
        };
        matrix_retries(&pixels, [width, height], mask, &mut scan, &[])
            .into_iter()
            .flat_map(|retry| retry.barcodes)
            .map(|read| read.text)
            .collect()
    }

    #[test]
    fn fair_data_matrix_regions_queue_after_clean_ones() {
        // "TAPIRSCAN-DM-42".
        let rows = [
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
        let reads = fair_region_first(&rows, Format::DataMatrix, 1., DATA_MATRIX);
        assert!(reads.iter().any(|text| text == "TAPIRSCAN-DM-42"));
    }

    #[test]
    fn fair_data_matrix_regions_queue_after_other_formats() {
        // Version 1-M "TAPIRSCAN", as an unlocated QR region (score below a located one).
        let rows = [
            "111111101101001111111",
            "100000101100001000001",
            "101110100011001011101",
            "101110101110101011101",
            "101110100001001011101",
            "100000100111101000001",
            "111111101010101111111",
            "000000001111100000000",
            "101101110111101001011",
            "000001001001111100011",
            "011110110111000001001",
            "100011010001001011111",
            "001100100010100100000",
            "000000001101001010111",
            "111111101111100101101",
            "100000101010000110100",
            "101110100010111000111",
            "101110101101001101010",
            "101110101000101100000",
            "100000100110010100100",
            "111111101000010011010",
        ];
        let reads = fair_region_first(&rows, Format::QrCode, 0.5, DATA_MATRIX | QR_CODE);
        assert!(reads.iter().any(|text| text == "TAPIRSCAN"));
    }

    const FAIR_COPIES: &[CropCopy] = &[CropCopy::Sharpened];

    /// The crops `matrix_crops` plans for `regions` (read: `covering`) in a `width` x 300
    /// frame: each region's first corner, copies and detector mode.
    fn planned(
        regions: Vec<regions::Region>,
        covering: Option<[[f32; 2]; 4]>,
        width: usize,
    ) -> Vec<([f32; 2], &'static [CropCopy], DetectorMode)> {
        let mut scan = Scan {
            barcodes: covering
                .map(|polygon| {
                    Detection::new(Format::DataMatrix, "covering".into(), polygon, 1, 0.)
                })
                .into_iter()
                .collect(),
            regions,
            ..Scan::default()
        };
        let mut crops = Vec::new();
        let pixels = vec![255; width * 300];
        let record = |region: &regions::Region, reader: &signal_recovery::CropReader, _| {
            crops.push((region.polygon[0], reader.copies, reader.mode));
            Vec::new()
        };
        super::matrix_crops(&pixels, [width, 300], DATA_MATRIX, &mut scan, &[], record);
        crops
    }

    /// A Data Matrix region with corner (`x`, 10), side `side` and `score`.
    fn square(x: f32, side: f32, score: f32) -> regions::Region {
        regions::Region {
            format: Format::DataMatrix,
            polygon: [
                [x, 10.],
                [x + side, 10.],
                [x + side, 10. + side],
                [x, 10. + side],
            ],
            localization_score: score,
            support: 1,
        }
    }

    #[test]
    fn only_one_fair_data_matrix_region_is_cropped() {
        // A clean region, a fair one that a read covers and a fair one that none does.
        let regions = vec![
            square(10., 20., 1.),
            square(60., 20., 0.9),
            square(110., 20., 0.89),
        ];
        let covering = [[55., 5.], [85., 5.], [85., 35.], [55., 35.]];
        let crops = planned(regions, Some(covering), 160);
        assert_eq!(
            crops,
            [
                (
                    [10., 10.],
                    super::DATA_MATRIX_COPIES,
                    Effort::Medium.detector()
                ),
                ([110., 10.], FAIR_COPIES, DetectorMode::FairDataMatrixCrop)
            ]
        );
    }

    #[test]
    fn fair_data_matrix_regions_are_retried_but_not_listed() {
        // Clean and fair Data Matrix regions, and a QR region with as low a score.
        let mut qr = square(110., 20., 0.5);
        qr.format = Format::QrCode;
        let regions = vec![square(10., 20., 1.), square(60., 20., 0.9), qr];
        let listed: Vec<_> = super::reported_regions(regions)
            .map(|region| (region.format, region.polygon[0][0]))
            .collect();
        assert_eq!(
            listed,
            [
                (Some(Format::DataMatrix), 10.),
                (Some(Format::QrCode), 110.)
            ]
        );
        // A fair candidate alone leaves no listed recovery pending.
        let mut scan = Scan {
            regions: vec![square(10., 20., 0.9)],
            ..Scan::default()
        };
        let pixels = vec![255; 160 * 300];
        super::matrix_crops(
            &pixels,
            [160, 300],
            DATA_MATRIX,
            &mut scan,
            &[],
            |_, _, _| Vec::new(),
        );
        assert!(!scan.unfinished);
    }

    #[test]
    fn a_fair_region_whose_crop_does_not_fit_leaves_the_slot_to_the_next() {
        // The better fair region needs a 258 x 258 crop, more than the allowance; the
        // next one gets the frame's fair crop.
        let large = square(10., 200., 0.91);
        let crops = planned(vec![large, square(300., 20., 0.9)], None, 400);
        assert_eq!(
            crops,
            [([300., 10.], FAIR_COPIES, DetectorMode::FairDataMatrixCrop)]
        );
    }

    #[test]
    fn the_best_fair_region_is_cropped_first() {
        let crops = planned(
            vec![square(10., 20., 0.89), square(60., 20., 0.91)],
            None,
            160,
        );
        assert_eq!(
            crops,
            [([60., 10.], FAIR_COPIES, DetectorMode::FairDataMatrixCrop)]
        );
    }

    #[test]
    fn a_located_qr_region_gets_a_larger_crop() {
        // A 240-pixel square region needs a 352 x 352 crop (123,904 pixels).
        let pending = |score: f32| Scan {
            regions: vec![regions::Region {
                format: Format::QrCode,
                polygon: [[400., 400.], [640., 400.], [640., 640.], [400., 640.]],
                localization_score: score,
                support: 4,
            }],
            ..Scan::default()
        };
        let pixels = vec![200; 1000 * 1000];
        let retries =
            |score| matrix_retries(&pixels, [1000, 1000], QR_CODE, &mut pending(score), &[]);
        // Three crop methods, none of which reads the flat crop.
        assert_eq!(retries(1.).len(), 3);
        assert!(retries(0.95).is_empty());
    }

    #[test]
    fn only_the_first_located_qr_region_gets_the_larger_crop() {
        let region = |[x, y]: [f32; 2], side: f32| regions::Region {
            format: Format::QrCode,
            polygon: [[x, y], [x + side, y], [x + side, y + side], [x, y + side]],
            localization_score: 1.,
            support: 4,
        };
        let mut scan = Scan {
            regions: vec![
                region([100., 100.], 240.),
                region([500., 500.], 240.),
                region([100., 800.], 40.),
            ],
            ..Scan::default()
        };
        let pixels = vec![200; 1000 * 1000];
        let retries = matrix_retries(&pixels, [1000, 1000], QR_CODE, &mut scan, &[]);
        // The first large region takes the larger crop; the second fits neither that
        // (spent) nor the shared allowance, which the small region still gets whole.
        // Three crop methods each.
        assert_eq!(retries.len(), 6);
    }

    #[test]
    fn a_located_qr_region_too_large_for_a_crop_is_retried_reduced_once() {
        // Version 1-M "TAPIRSCAN" with 28-pixel modules: 588 pixels wide at (300, 300),
        // so its crop (about 840 pixels square) exceeds every crop allowance.
        const ROWS: [&str; 21] = [
            "111111101101001111111",
            "100000101100001000001",
            "101110100011001011101",
            "101110101110101011101",
            "101110100001001011101",
            "100000100111101000001",
            "111111101010101111111",
            "000000001111100000000",
            "101101110111101001011",
            "000001001001111100011",
            "011110110111000001001",
            "100011010001001011111",
            "001100100010100100000",
            "000000001101001010111",
            "111111101111100101101",
            "100000101010000110100",
            "101110100010111000111",
            "101110101101001101010",
            "101110101000101100000",
            "100000100110010100100",
            "111111101000010011010",
        ];
        let (width, height, scale) = (1400, 1300, 28);
        let mut pixels = vec![220; width * height];
        for (y, row) in ROWS.iter().enumerate() {
            for (x, bit) in row.bytes().enumerate() {
                if bit == b'1' {
                    for dy in 0..scale {
                        let start = (300 + y * scale + dy) * width + 300 + x * scale;
                        pixels[start..start + scale].fill(30);
                    }
                }
            }
        }
        let outline = [[300., 300.], [888., 300.], [888., 888.], [300., 888.]];
        let flat = [[950., 50.], [1350., 50.], [1350., 1250.], [950., 1250.]];
        // The detector's region lies inside the read's outline.
        let region = [[304., 304.], [884., 304.], [884., 884.], [304., 884.]];
        let pending = |score: f32| Scan {
            regions: [region, flat]
                .map(|polygon| regions::Region {
                    format: Format::QrCode,
                    polygon,
                    localization_score: score,
                    support: 4,
                })
                .to_vec(),
            ..Scan::default()
        };
        let retries = matrix_retries(&pixels, [width, height], QR_CODE, &mut pending(1.), &[]);
        // One reduced retry per frame: the flat region beside the code gets none.
        assert_eq!(retries.len(), 1);
        let read = &retries[0].barcodes[0];
        assert_eq!(read.text, "TAPIRSCAN");
        for (corner, expected) in read.polygon.iter().zip(outline) {
            assert!(
                (corner[0] - expected[0]).abs() <= 6. && (corner[1] - expected[1]).abs() <= 6.,
                "{corner:?} vs {expected:?}"
            );
        }
        // Read by an earlier retry, the code is not retried again; the flat region now is.
        let again = matrix_retries(
            &pixels,
            [width, height],
            QR_CODE,
            &mut pending(1.),
            &retries,
        );
        assert_eq!(again.len(), 1);
        assert!(again[0].barcodes.is_empty());
        assert!(
            matrix_retries(&pixels, [width, height], QR_CODE, &mut pending(0.95), &[]).is_empty()
        );
    }
}

#[cfg(test)]
mod pending_recovery_tests {
    use super::QR_CODE;
    use crate::Format;
    use crate::multiformat::{Scan, regions};
    #[test]
    fn oversized_pending_qr_remains_unfinished_without_a_retry() {
        let pending = |score: f32| Scan {
            regions: vec![regions::Region {
                format: Format::QrCode,
                polygon: [[0., 0.], [999., 0.], [999., 999.], [0., 999.]],
                localization_score: score,
                support: 1,
            }],
            ..Scan::default()
        };
        let pixels = vec![255; 1_000_000];
        let mut scan = pending(0.95);
        assert!(super::matrix_retries(&pixels, [1000, 1000], QR_CODE, &mut scan, &[]).is_empty());
        assert!(scan.unfinished);
        assert_eq!(scan.regions.len(), 1);
        // A located one gets only its reduced retry, which reads nothing here.
        let mut scan = pending(1.);
        let retries = super::matrix_retries(&pixels, [1000, 1000], QR_CODE, &mut scan, &[]);
        assert_eq!(retries.len(), 1);
        assert!(retries.iter().all(|retry| retry.barcodes.is_empty()));
        assert!(scan.unfinished);
    }
}

/// Scan `pixels` with the readers that `request` selects.
pub(crate) fn scan_reader(pixels: &[u8], size: [usize; 2], request: Request) -> Scan {
    let mut binary_images = Thresholds::new(pixels, size[0], size[1]);
    scan_reader_with(pixels, size, request, &mut binary_images)
}

/// [`scan_reader`] with a threshold cache of the same `pixels` that the frame's other
/// reader groups share.
fn scan_reader_with(
    pixels: &[u8],
    size: [usize; 2],
    request: Request,
    binary_images: &mut Thresholds<'_>,
) -> Scan {
    let ([width, height], mask) = (size, request.mask & BUILT);
    if mask & AZTEC != 0 && mask & !MATRIX_MASK == 0 {
        matrix_frontend::scan(pixels, size, request, binary_images)
    } else if mask == QR_CODE {
        qr_frontend::scan_with_images(request.effort, binary_images)
    } else {
        scan_with_images(pixels, width, height, request, binary_images)
    }
}

#[cfg(test)]
mod upscale_tests {
    use crate::multiformat::numeric::usize_f32;
    use crate::scanner::Effort;

    /// Version 1-M "TAPIRSCAN".
    pub(super) const QR: [&str; 21] = [
        "111111101101001111111",
        "100000101100001000001",
        "101110100011001011101",
        "101110101110101011101",
        "101110100001001011101",
        "100000100111101000001",
        "111111101010101111111",
        "000000001111100000000",
        "101101110111101001011",
        "000001001001111100011",
        "011110110111000001001",
        "100011010001001011111",
        "001100100010100100000",
        "000000001101001010111",
        "111111101111100101101",
        "100000101010000110100",
        "101110100010111000111",
        "101110101101001101010",
        "101110101000101100000",
        "100000100110010100100",
        "111111101000010011010",
    ];

    #[test]
    fn tiny_qr_reads_enlarged_with_source_coordinates() {
        // Two pixels per module.
        let (n, scale, margin) = (21, 2, 4);
        let side = (n + 2 * margin) * scale;
        let pixels: Vec<u8> = (0..side * side)
            .map(|i| {
                let (x, y) = (i % side / scale, i / side / scale);
                let dark = (margin..n + margin).contains(&x)
                    && (margin..n + margin).contains(&y)
                    && QR[y - margin].as_bytes()[x - margin] == b'1';
                if dark { 30 } else { 225 }
            })
            .collect();
        let scan = super::upscaled_qr_retry(
            &pixels,
            [side; 2],
            3,
            Effort::Low.request(super::QR_CODE, 0),
        );
        let read = scan.barcodes.first().expect("enlarged copy reads");
        assert_eq!(read.text, "TAPIRSCAN");
        let low = usize_f32(margin * scale) - 1.;
        let high = usize_f32((n + margin) * scale) + 1.;
        for point in read.polygon {
            assert!(point.iter().all(|v| (low..=high).contains(v)), "{point:?}");
        }
    }
}

#[cfg(test)]
mod finer_localization_tests {
    use crate::multiformat::formats;
    use crate::scanner::{ScanOptions, Scanner};
    /// Code 39 `-02532876`.
    const CODE39: &str = "1001011011010100101011011010100110110101011001010110110100110101011011001010101011001010110110100101101010100101101101011001101010100101101101";

    /// The texts of `format` in a frame of `width` by `height` pixels with symbols of the
    /// modules `bits`, two pixels wide and averaged over `blur` pixels, in `rows` rows at
    /// `places`.
    fn texts(
        (format, bits, blur): (u64, &str, usize),
        [width, height]: [usize; 2],
        rows: usize,
        places: &[[usize; 2]],
    ) -> Vec<String> {
        let mut data = vec![255; width * height];
        for &[left, top] in places {
            for y in top..top + rows {
                for x in 0..2 * bits.len() + blur {
                    let bar = |from: &usize| bits.as_bytes().get(from / 2) == Some(&b'1');
                    let dark = (0..blur)
                        .filter_map(|d| x.checked_sub(d))
                        .filter(bar)
                        .count();
                    data[y * width + left + x] -= u8::try_from(255 * dark / blur).unwrap();
                }
            }
        }
        let image = crate::multiformat::sampling::Gray {
            data: &data,
            width,
            height,
        };
        let scan = Scanner::default().scan_formats_typed_with_addons(
            image,
            ScanOptions::default(),
            format,
            super::EanAddOnPolicy::Ignore,
        );
        scan.barcodes.into_iter().map(|b| b.text).collect()
    }

    /// On the 768-pixel localization raster the symbol is below the minimum stripe-group
    /// size, but segment voting boxes it.
    #[test]
    fn a_small_linear_symbol_in_a_large_frame_reads() {
        let code39 = (super::CODE39, CODE39, 1);
        let found = texts(code39, [3200, 2400], 30, &[[1066, 800]]);
        assert_eq!(found, ["-02532876"]);
    }

    /// Symbols this low have boxes only on the finer raster of a frame left unread.
    #[test]
    fn all_symbols_of_a_sheet_that_the_first_boxes_miss_read() {
        let places = [
            [300, 300],
            [1000, 300],
            [300, 700],
            [1000, 700],
            [640, 1100],
        ];
        let code39 = (super::CODE39, CODE39, 1);
        let found = texts(code39, [1920, 1440], 14, &places);
        assert_eq!(found, ["-02532876"; 5]);
    }

    /// The first boxes hold only some of the low EAN-8 symbols beside each other, a finer one
    /// all of them.
    #[test]
    fn a_row_of_labels_beside_a_small_read_one_reads() {
        let bits = "1010001011010111101111010110111010101001110111001010001001011100101";
        let places = [1000, 1148, 1296, 1444].map(|left| [left, 900]);
        let found = texts((formats::EAN8, bits, 1), [2400, 1800], 20, &places);
        assert_eq!(found, ["96385074"; 4]);
    }

    /// Only the gray levels of the finer boxes show the narrow bars.
    #[test]
    fn a_small_blurred_msi_symbol_in_a_large_frame_reads() {
        let bits = "1101001101001101001001001001001001101001001101001101101001001001001001101101001101101101001001101001001001101101001101101101001";
        let msi = (formats::MSI_PLESSEY, bits, 5);
        let found = texts(msi, [1920, 1440], 18, &[[640, 1100]]);
        assert_eq!(found, ["5025837237"]);
    }
}

#[cfg(test)]
mod halved_frame_tests {
    use super::halved_frame;

    #[test]
    fn averages_blocks_and_drops_odd_edges() {
        // 5 x 3: the last column and row fall outside the 2 x 1 halved copy.
        let pixels = [
            0, 255, 10, 20, 99, //
            255, 0, 30, 41, 99, //
            99, 99, 99, 99, 99,
        ];
        assert_eq!(halved_frame(&pixels, 5, 3), (2, 1, vec![128, 25]));
    }
}

#[cfg(test)]
mod noisy_frame_tests {
    use super::*;
    use crate::multiformat::qr_detect::policy_tests::draw_tapirscan;

    const SIZE: [usize; 2] = [900, 700];

    /// Add noise of up to `most` levels either way.
    fn noise(pixels: &mut [u8], most: u32) {
        let mut state = 1_u32;
        for pixel in pixels {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let level = u32::from(*pixel) + (state >> 16) % (2 * most + 1);
            *pixel = u8::try_from(level.saturating_sub(most).min(255)).unwrap();
        }
    }

    fn is_noisy(pixels: &[u8]) -> bool {
        noisy(Gray::new(pixels, SIZE[0], SIZE[1]))
    }

    #[test]
    fn noise_is_told_from_edges_and_clipped_paper() {
        let mut stripes: Vec<u8> = (0..SIZE[0] * SIZE[1])
            .map(|i| [60, 200][i % SIZE[0] / 20 % 2])
            .collect();
        assert!(!is_noisy(&stripes));
        noise(&mut stripes, 1);
        assert!(!is_noisy(&stripes));
        noise(&mut stripes, 12);
        assert!(is_noisy(&stripes));
        let mut paper = vec![255; SIZE[0] * SIZE[1]];
        noise(&mut paper, 4);
        assert!(!is_noisy(&paper));
        // Too small to halve.
        assert!(!noisy(Gray::new(&stripes, 255, 255)));
    }

    #[test]
    fn a_large_symbol_reads_through_noise() {
        let mut pixels = vec![160; SIZE[0] * SIZE[1]];
        draw_tapirscan(&mut pixels, SIZE[0], [100, 20], 22, [90, 160]);
        noise(&mut pixels, 40);
        let scan = Scanner::default().scan_formats_typed_with_addons(
            Gray::new(&pixels, SIZE[0], SIZE[1]),
            ScanOptions::default(),
            QR_CODE,
            crate::EanAddOnPolicy::Ignore,
        );
        let [read] = &scan.barcodes[..] else {
            panic!("{} reads", scan.barcodes.len());
        };
        assert_eq!(read.text, "TAPIRSCAN");
        // The symbol starts after a margin of four modules.
        let corners = [[188., 108.], [650., 108.], [650., 570.], [188., 570.]];
        for (corner, want) in read.polygon.iter().zip(corners) {
            let off = (corner[0] - want[0]).hypot(corner[1] - want[1]);
            assert!(off < 11., "{corner:?} vs {want:?}");
        }
    }
}

#[cfg(test)]
mod unread_copy_tests {
    use crate::multiformat::dm_gray::tests::ROWS;
    use crate::multiformat::formats::DATA_MATRIX;
    use crate::multiformat::numeric::{f32_usize, usize_f64};
    use crate::multiformat::sampling::pictures::{blurred, drawn};
    use crate::scanner::{Gray, ScanOptions, Scanner};
    use crate::types::EanAddOnPolicy;

    #[test]
    #[cfg_attr(not(feature = "mode-medium"), ignore = "scans in Medium, the default")]
    fn a_data_matrix_of_small_dots_in_a_large_frame_reads() {
        const SIDE: usize = 1400;
        // Dots of 8 pixels every 16 pixels, from 572 to 828.
        let gray = drawn([SIDE; 2], |x, y| {
            let [x, y] = [x, y].map(|at| (at - 572.) / 16.);
            let is_dot = (x.fract() - 0.5).hypot(y.fract() - 0.5) < 0.25;
            let symbol = 0. ..16.;
            let is_dark = is_dot
                && symbol.contains(&x)
                && symbol.contains(&y)
                && ROWS[f32_usize(y)].as_bytes()[f32_usize(x)] == b'1';
            if is_dark { 40. } else { 215. }
        });
        let gray = blurred(gray, SIDE, 5);
        let scan = Scanner::default().scan_formats_typed_with_addons(
            Gray::new(&gray, SIDE, SIDE),
            ScanOptions::default(),
            DATA_MATRIX,
            EanAddOnPolicy::Ignore,
        );
        let [read] = &scan.barcodes[..] else {
            panic!("{} reads", scan.barcodes.len());
        };
        assert_eq!(read.text, "TAPIRSCAN-DM-42");
        for corner in read.polygon.iter().flatten() {
            let near = |at: usize| (corner - usize_f64(at)).abs() < 16.;
            assert!(near(572) || near(828), "{corner}");
        }
    }
}

#[cfg(test)]
mod averaged_pixels_tests {
    use super::averaged_pixels;

    #[test]
    fn a_pixel_is_the_mean_of_four_by_four_samples_of_its_area() {
        let (width, height) = (61, 34);
        let pixels: Vec<u8> = (0..width * height)
            .map(|i| u8::try_from(i * i % 251).unwrap())
            .collect();
        for long in [3, 13, 20, 61, 80] {
            let ([w, h], copy) = averaged_pixels(&pixels, [width, height], long);
            assert_eq!([w, h], [long, (34 * long / 61).max(3)]);
            let places = |at: usize, out: usize, side: usize| {
                let [from, to] = [at, at + 1].map(|at| at * side / out);
                [1, 3, 5, 7].map(|eighth| from + eighth * (to - from) / 8)
            };
            for (i, &pixel) in copy.iter().enumerate() {
                let [xs, ys] = [places(i % w, w, width), places(i / w, h, height)];
                let samples = ys
                    .iter()
                    .flat_map(|y| xs.map(|x| u32::from(pixels[y * width + x])));
                assert_eq!(u32::from(pixel), (samples.sum::<u32>() + 8) / 16);
            }
        }
        let white = averaged_pixels(&[255; 400], [20, 20], 7).1;
        assert_eq!(white, [255; 49]);
    }
}
