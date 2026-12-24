//! Ordered, bounded recovery of linear symbols inside localized source regions.
use super::{
    BOXED_LINEAR, PRIMARY_RETAIL, SHORT_RETAIL, first_result, is_label_sheet_sized, is_large_frame,
    is_linear_read, requested,
};
use crate::Format;
use crate::multiformat::formats::{
    CODABAR, CODE11, CODE39, CODE93, CODE128, DATA_BAR, DATA_BAR_EXPANDED, DATALOGIC25, EAN8,
    IATA25, INDUSTRIAL25, ITF, LINEAR_MASK, MATRIX25, MSI_PLESSEY, PHARMACODE, RETAIL_MASK,
    TELEPEN_NUMERIC, UPCE,
};
use crate::multiformat::numeric::{f64_f32, usize_f64};
use crate::multiformat::{fast_profile, stripes};
use crate::scanner::geometry::overlap_quads;
use crate::scanner::read::{Read, Region};
use crate::scanner::{
    Gray, Proposal, Quad, SHEET_READS, ScanOptions, Scanner, even_light, fast_linear,
    linear_duplicates, pipeline, segment_voting, signal_recovery, texture,
};

/// EAN-13/UPC-A reads that mark a large frame as a batch frame (shelf, carton).
const RETAIL_BATCH_READS: usize = 8;

/// Most half-scale proposals decoded per frame, strongest first.
const HALF_SCALE_PROPOSALS: usize = 32;

/// The strongest stripe proposals from one half-scale raster that no full-frame proposal
/// (`known`) covers.
fn half_scale_proposals(
    localizer: &mut stripes::Detector,
    image: Gray<'_>,
    known: &[Proposal],
) -> Vec<Proposal> {
    let side = usize_f64(image.width.max(image.height));
    let candidates = localizer.detect_at(image, side * 0.5);
    let mut found: Vec<Proposal> = Vec::new();
    for proposal in candidates {
        // Only a proposal of similar extent was already tried: a large
        // full-frame region does not cover the small symbols inside it.
        let new = !known.iter().chain(found.iter()).any(|old| {
            let (a, b) = overlap_quads(&old.polygon, &proposal.polygon);
            a.min(b) > 0.5
        });
        if new {
            found.push(proposal);
        }
    }
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    found.truncate(HALF_SCALE_PROPOSALS);
    found
}

/// Boxes that, with half of [`crate::SHEET_READS`] read from them, also mark a sheet: rotated
/// symbols spend the shared recovery budgets before eight of them are read.
const SHEET_BOXES: usize = 16;

/// Whether a first-hit scan already has a read that survives the final checks.
fn stops_here(image: Gray<'_>, reads: &[Read], found: &[Read], options: ScanOptions) -> bool {
    if !options.stop_after_first || !reads.iter().chain(found).any(Read::can_stop_early) {
        return false;
    }
    let all: Vec<_> = reads.iter().chain(found).cloned().collect();
    let start = crate::timer::Timer::start();
    first_result(image, &all, &[], None, options, &start).is_some()
}

/// Outlines that do not overlap an earlier one of them: the physical symbols of reads,
/// where several boxes of one symbol can each read it.
fn separate_outlines<'a>(outlines: impl IntoIterator<Item = &'a Quad>) -> usize {
    let mut kept: Vec<&Quad> = Vec::new();
    for outline in outlines {
        if !kept
            .iter()
            .any(|polygon| overlap_quads(polygon, outline).0 > 0.)
        {
            kept.push(outline);
        }
    }
    kept.len()
}

/// Add those of `extra` that overlap no read before them.
fn push_apart(reads: &mut Vec<Read>, extra: Vec<Read>) {
    for read in extra {
        if apart(reads, &read.polygon) {
            reads.push(read);
        }
    }
}

/// Whether no read overlaps the outline `polygon`.
fn apart(reads: &[Read], polygon: &Quad) -> bool {
    !reads
        .iter()
        .any(|read| overlap_quads(&read.polygon, polygon).0 > 0.)
}

/// The fraction of quadrilateral `quad`'s area inside a `width` x `height` image.
fn inside_fraction(quad: &Quad, width: usize, height: usize) -> f64 {
    let (right, bottom) = (usize_f64(width), usize_f64(height));
    let frame = [[0., 0.], [right, 0.], [right, bottom], [0., bottom]];
    overlap_quads(quad, &frame).1
}

/// Fewest digits of ITF read in the boxes of a finer vote, and in those of a sheet's.
const FINE_ITF_DIGITS: usize = 8;
const SHEET_ITF_DIGITS: usize = 6;
/// Largest residual of MSI fitted to the gray levels of such a box.
const FINE_MSI_RESIDUAL: f64 = 0.04;

/// Linear formats for which one localized pass can end a first-hit scan.
const FIRST_PASS_LINEAR: u64 = PRIMARY_RETAIL
    | EAN8
    | CODE128
    | CODE93
    | CODE39
    | ITF
    | CODABAR
    | DATA_BAR
    | DATA_BAR_EXPANDED;

/// Read the linear formats of `mask` in `boxes` of a second vote, then from the gray levels of
/// those still unread and not often `missed` the formats other than EAN/UPC. Such boxes include
/// unread 2D rows, in which MSI and short ITF, with a weak or no check digit, can read: MSI needs
/// a close fit and ITF `itf_digits`.
fn read_boxes(
    image: Gray<'_>,
    boxes: &[Proposal],
    mask: u64,
    itf_digits: usize,
    known: &[Read],
    missed: &mut Vec<Quad>,
    sampler: &mut fast_profile::Sampler,
) -> Vec<Read> {
    let (mut reads, _) = fast_linear::recover_proposals(image, boxes, mask, sampler);
    let gray = fast_linear::gray_symbologies(mask);
    if !gray.is_empty() {
        let rest = boxes.iter().filter(|p| apart(&reads, &p.polygon));
        let known: Vec<_> = known.iter().chain(&reads).cloned().collect();
        let found = fast_linear::recover_gray_linear(image, rest, &gray, &known, missed, sampler);
        reads.extend(found.into_iter().filter(|read| {
            read.format != Format::MsiPlessey
                || read.error.is_some_and(|error| error <= FINE_MSI_RESIDUAL)
        }));
    }
    reads.retain(|read| read.format != Format::Itf || read.text.len() >= itf_digits);
    reads
}

/// The linear reads of one box of a frame without reads, by the gray levels of a retail symbol
/// if `retail`.
fn read_box(
    image: Gray<'_>,
    best: Proposal,
    retail: bool,
    mask: u64,
    missed: &mut Vec<Quad>,
    sampler: &mut fast_profile::Sampler,
) -> Vec<Read> {
    if retail && mask & RETAIL_MASK != 0 {
        let gray = fast_linear::read_gray_retail(image, best.polygon, mask, sampler).into_iter();
        let found: Vec<_> = gray.filter_map(|read| requested(read, mask)).collect();
        if !found.is_empty() {
            return found;
        }
    }
    read_boxes(image, &[best], mask, FINE_ITF_DIGITS, &[], missed, sampler)
}

/// Most pixels of a box and its surroundings that get even light.
const MOST_EVENED: usize = 1 << 19;

/// The [`read_box`] of the part of the image around the box, with even light. That also
/// brings out what covers a code, and only the check digit or the fixed shapes of the
/// characters tell the numbers made up there: ITF and Codabar have neither.
fn read_evened(
    image: Gray<'_>,
    mut best: Proposal,
    mask: u64,
    sampler: &mut fast_profile::Sampler,
) -> Vec<Read> {
    let quad = best.polygon.map(|corner| corner.map(f64_f32));
    let Some(part) = signal_recovery::crop_bounds(&quad, image.width, image.height) else {
        return Vec::new();
    };
    let [left, top, right, bottom] = part;
    if (right - left) * (bottom - top) > MOST_EVENED {
        return Vec::new();
    }
    let origin = [left, top].map(usize_f64);
    let levels = even_light::evened(image, part);
    let even = Gray::new(&levels, right - left, bottom - top);
    best.polygon = best.polygon.map(|[x, y]| [x - origin[0], y - origin[1]]);
    let mut reads = read_box(
        even,
        best,
        true,
        mask & !(ITF | CODABAR),
        &mut Vec::new(),
        sampler,
    );
    for read in &mut reads {
        for corner in read.sources.iter_mut().chain([&mut read.polygon]).flatten() {
            *corner = [corner[0] + origin[0], corner[1] + origin[1]];
        }
    }
    reads
}

/// The number of different values among `reads`.
fn values(reads: &[Read]) -> usize {
    let mut values: Vec<_> = reads.iter().map(|r| (r.format as u64, &r.text)).collect();
    values.sort_unstable();
    values.dedup();
    values.len()
}

/// Formats whose reads are often those of a part of a longer symbol, however long they are.
const WEAK: u64 = SHORT_RETAIL
    | MSI_PLESSEY
    | PHARMACODE
    | INDUSTRIAL25
    | IATA25
    | MATRIX25
    | DATALOGIC25
    | TELEPEN_NUMERIC
    | CODE11;

/// Whether a part of a longer symbol often reads as such a short or weakly checked value.
fn is_weak(read: &Read) -> bool {
    match read.format {
        Format::Itf => read.text.len() < FINE_ITF_DIGITS,
        Format::Codabar | Format::Code39 => read.text.len() < 5,
        format => format as u64 & WEAK != 0,
    }
}

impl Scanner {
    /// The last pass over a sheet, with many different `reads`: add those in the boxes of a
    /// finer vote. A weak read does not hide what lies on the same bars.
    pub(super) fn look_at_sheet(&mut self, image: Gray<'_>, mask: u64, reads: &mut Vec<Read>) {
        let mask = mask & BOXED_LINEAR;
        if mask == 0 {
            return;
        }
        let mut known: Vec<_> = reads.iter().filter(|r| !is_weak(r)).cloned().collect();
        let outlines: Vec<_> = known.iter().map(|read| read.polygon).collect();
        let boxes = segment_voting::sheet_boxes(image, values(reads), &outlines);
        if boxes.is_empty() {
            return;
        }
        let mut profiles = std::mem::take(&mut self.fast_profiles);
        let found = profiles.with_source_cache(image, |sampler| {
            read_boxes(
                image,
                &boxes,
                mask,
                SHEET_ITF_DIGITS,
                &known,
                &mut self.gray_misses,
                sampler,
            )
        });
        self.fast_profiles = profiles;
        let firm = known.len();
        push_apart(&mut known, found);
        reads.extend(known.drain(firm..));
    }

    /// The last pass over a frame in which nothing at all was read: the best box of a vote that
    /// counts faint edges as well, then the best ones of a vote on a finer raster, which a
    /// sheet of small symbols needs, or in a small frame of one for low symbols. Each goes on
    /// while its boxes read. The first box without a read is also read with even light. The gray
    /// levels of the boxes `tried` read no retail symbol before.
    pub(super) fn look_again(
        &mut self,
        image: Gray<'_>,
        options: ScanOptions,
        mask: u64,
        tried: &[Quad],
    ) -> Vec<Read> {
        use crate::scanner::segment_voting::{closer_boxes, faint_boxes, low_boxes};
        type Vote = fn(Gray<'_>) -> Vec<Proposal>;
        // The votes with the misses that end them and their formats: low boxes are often parts
        // of a longer symbol, which can look like UPC-E.
        const VOTES: [(Vote, usize, u64); 3] = [
            (faint_boxes, 1, !0),
            (closer_boxes, 3, !0),
            (low_boxes, 2, !UPCE),
        ];
        let mask = mask & (RETAIL_MASK | BOXED_LINEAR);
        if mask == 0 {
            return Vec::new();
        }
        let printed = |p: &Proposal| !texture::texture_proposal(image, &p.polygon);
        let mut profiles = std::mem::take(&mut self.fast_profiles);
        let reads = profiles.with_source_cache(image, |sampler| {
            let mut reads = Vec::new();
            let mut uneven = true;
            for (vote, patience, formats) in VOTES {
                let mask = mask & formats;
                let mut misses = 0;
                for best in vote(image).into_iter().filter(printed) {
                    if !apart(&reads, &best.polygon) {
                        continue;
                    }
                    let known = tried
                        .iter()
                        .any(|old| pipeline::same_box(old, &best.polygon));
                    let mut found =
                        read_box(image, best, !known, mask, &mut self.gray_misses, sampler);
                    if found.is_empty() && std::mem::take(&mut uneven) {
                        found = read_evened(image, best, mask, sampler);
                    }
                    misses = if found.is_empty() { misses + 1 } else { 0 };
                    push_apart(&mut reads, found);
                    if misses == patience || options.stop_after_first && !reads.is_empty() {
                        break;
                    }
                }
                if !reads.is_empty() {
                    break;
                }
            }
            reads
        });
        self.fast_profiles = profiles;
        reads
    }

    /// The matrix readers take most of the time of a mixed selection. Before them, a
    /// first-hit scan decodes the voted boxes for these linear formats.
    pub(super) fn first_linear(
        &mut self,
        image: Gray<'_>,
        options: ScanOptions,
        mask: u64,
    ) -> Option<crate::types::EngineScan> {
        if !options.stop_after_first || mask & FIRST_PASS_LINEAR == 0 || mask & !LINEAR_MASK == 0 {
            return None;
        }
        let start = crate::timer::Timer::start();
        let mut profiles = std::mem::take(&mut self.fast_profiles);
        let mask = mask & FIRST_PASS_LINEAR;
        let found = profiles.with_source_cache(image, |sampler| {
            let voted = segment_voting::localize(image, options.effort, sampler);
            fast_linear::recover_proposals(image, &voted.proposals, mask, sampler)
        });
        self.fast_profiles = profiles;
        let (reads, mut regions) = found;
        if !options.include_regions {
            regions.clear();
        }
        first_result(image, &reads, &regions, None, options, &start)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "Keep ordered bounded source recovery passes together."
    )]
    pub(super) fn recover_linear_regions(
        &mut self,
        image: Gray<'_>,
        options: ScanOptions,
        mask: u64,
        retail: Option<&pipeline::Retail>,
        reads: &mut Vec<Read>,
        unread: &mut Vec<Region>,
    ) {
        let mut profiles = std::mem::take(&mut self.fast_profiles);
        profiles.with_source_cache(image, |sampler| {
            // The boxes and their reads from the retail scan, or from this pass's own segment
            // voting, whose boxes follow rotated and warped bars. Every non-retail linear format
            // reuses the localized boxes; Low does the same in its fast path. DataBar and
            // DataBar Expanded gained most (Low reads them best).
            let oriented_mask = mask & BOXED_LINEAR;
            let voted;
            let (boxes, (mut found, mut pending)) = if let Some(retail) = retail {
                (&retail.boxes, retail.linear.clone())
            } else {
                voted = segment_voting::localize(image, options.effort, sampler);
                let boxes = &voted.proposals;
                let linear = fast_linear::recover_proposals(image, boxes, oriented_mask, sampler);
                (&voted, linear)
            };
            let proposals = &boxes.proposals;
            if stops_here(image, reads, &found, options) {
                reads.append(&mut found);
                if options.include_regions {
                    unread.extend(pending);
                }
                return;
            }
            // A sheet of symbols read through many of its first boxes: decode the further
            // segment-voting boxes that no read covers. Boxes of one symbol can each read
            // it, so only reads apart from each other count.
            let symbols = separate_outlines(found.iter().map(|read| &read.polygon));
            let sheet_like = symbols >= SHEET_READS
                || (symbols >= SHEET_READS / 2 && proposals.len() >= SHEET_BOXES);
            if oriented_mask != 0 && sheet_like {
                // The first boxes share the recovery budgets, which a sheet uses up:
                // its unread first boxes and further boxes get Low's per box.
                let sheet: Vec<_> = proposals
                    .iter()
                    .chain(&boxes.more)
                    .copied()
                    .filter(|p| apart(reads, &p.polygon) && apart(&found, &p.polygon))
                    .collect();
                if !sheet.is_empty() {
                    let (extra, _) =
                        fast_linear::recover_sheet(image, &sheet, oriented_mask, sampler);
                    found.extend(extra);
                }
            }
            // Segment voting (and the retail boxes, on its 768-pixel raster) can miss thin
            // and partial symbols, such as rows of small labels on a large sheet. Frames
            // without a linear read fall back to the sparse search's stripe boxes and those
            // that the retail scan took for textures, which don't count as unread codes; reads
            // of 2D formats do not stop it. Large label sheets carry many short Code 128
            // fields: one read there also takes the stripe boxes, with retail selected only on
            // frames above twice that raster.
            let linear_read = reads.iter().chain(found.iter()).any(is_linear_read);
            let large = is_large_frame(image.width, image.height);
            let label_sheet = is_label_sheet_sized(image.width, image.height)
                && reads
                    .iter()
                    .chain(found.iter())
                    .any(|read| read.format == Format::Code128);
            if oriented_mask != 0 && (!linear_read || (label_sheet && (retail.is_none() || large)))
            {
                let stripes = self.localizer.detect_sparse(image);
                if !stripes.is_empty() {
                    let (extra, regions) =
                        fast_linear::recover_proposals(image, &stripes, oriented_mask, sampler);
                    found.extend(extra);
                    pending.extend(regions);
                }
                if let Some(pipeline::Retail { textures, .. }) = retail {
                    let (extra, _) =
                        fast_linear::recover_proposals(image, textures, oriented_mask, sampler);
                    found.extend(extra);
                }
                if stops_here(image, reads, &found, options) {
                    reads.append(&mut found);
                    if options.include_regions {
                        unread.extend(pending);
                    }
                    return;
                }
            }
            reads.extend(found);
            // Batch frames (shelves, cartons) of many EAN-13 or UPC-A symbols lose the
            // smaller ones on the 768-pixel raster: once a large frame read eight, the
            // boxes of one half-scale raster are decoded too.
            if mask & PRIMARY_RETAIL != 0
                && large
                && reads
                    .iter()
                    .filter(|read| matches!(read.format, Format::Ean13 | Format::Upca))
                    .count()
                    >= RETAIL_BATCH_READS
            {
                let boxes = half_scale_proposals(&mut self.localizer, image, proposals);
                let (extra, _) =
                    fast_linear::recover_proposals(image, &boxes, mask & RETAIL_MASK, sampler);
                push_apart(reads, extra);
            }
            // Bars blurred together, or about one pixel wide, leave no edges to
            // threshold: read them from the gray levels of the boxes still unread. The
            // long stripes of a textured ground (wood, corrugated board) form boxes
            // reaching far beyond the image, which are left out.
            let gray = fast_linear::gray_symbologies(mask);
            if !gray.is_empty() {
                let boxes = proposals
                    .iter()
                    .filter(|p| inside_fraction(&p.polygon, image.width, image.height) >= 0.9);
                let extra = fast_linear::recover_gray_linear(
                    image,
                    boxes,
                    &gray,
                    reads,
                    &mut self.gray_misses,
                    sampler,
                );
                push_apart(reads, linear_duplicates::merge(extra, image));
            }
            // Small reads in a large frame: decode the boxes of a finer vote, the retail
            // scan's when it voted again, with the first boxes' readers and then the gray
            // readers. Retail symbols there are the retail scan's. A very large frame with
            // several boxes and no linear read votes again too.
            if oriented_mask != 0 {
                use crate::scanner::segment_voting::{empty_frame_boxes, fine_boxes};
                let linear = reads.iter().filter(|read| is_linear_read(read));
                let linear: Vec<_> = linear.map(|read| read.polygon).collect();
                let mut boxes = if let Some(fine) = retail.and_then(|retail| retail.fine.clone()) {
                    fine
                } else if linear.is_empty() {
                    empty_frame_boxes(image, boxes).unwrap_or_default()
                } else {
                    fine_boxes(image, &linear, boxes).unwrap_or_default()
                };
                boxes.retain(|p| apart(reads, &p.polygon));
                if !boxes.is_empty() {
                    let mask = oriented_mask;
                    let found = read_boxes(
                        image,
                        &boxes,
                        mask,
                        FINE_ITF_DIGITS,
                        reads,
                        &mut self.gray_misses,
                        sampler,
                    );
                    push_apart(reads, found);
                }
            }
            if options.include_regions {
                unread.extend(pending);
            }
        });
        self.fast_profiles = profiles;
    }
}

#[cfg(test)]
mod separate_outlines_tests {
    use super::separate_outlines;

    #[test]
    fn overlapping_reads_of_one_symbol_count_once() {
        let at = |x: f64| [[x, 0.], [x + 100., 0.], [x + 100., 30.], [x, 30.]];
        // Two boxes of the first symbol read it; two further symbols lie apart.
        let outlines = [at(0.), at(10.), at(200.), at(400.)];
        assert_eq!(separate_outlines(&outlines), 3);
        assert_eq!(separate_outlines(&[]), 0);
    }
}

#[cfg(test)]
mod inside_fraction_tests {
    use super::inside_fraction;

    #[test]
    fn measures_the_part_of_a_box_inside_the_image() {
        let inside = [[10., 10.], [50., 10.], [50., 30.], [10., 30.]];
        assert!((inside_fraction(&inside, 100, 100) - 1.).abs() < 1e-9);
        // Half of the box lies left of the image.
        let half = [[-20., 10.], [20., 10.], [20., 30.], [-20., 30.]];
        assert!((inside_fraction(&half, 100, 100) - 0.5).abs() < 1e-9);
        // A diamond around the image corner (0, 0) has a quarter of its area inside.
        let diamond = [[0., -10.], [10., 0.], [0., 10.], [-10., 0.]];
        assert!((inside_fraction(&diamond, 100, 100) - 0.25).abs() < 1e-9);
        let outside = [[200., 10.], [240., 10.], [240., 30.], [200., 30.]];
        assert!(inside_fraction(&outside, 100, 100).abs() < 1e-9);
    }
}

#[cfg(test)]
mod read_evened_tests {
    use super::*;
    use crate::multiformat::gray_ean::encode;
    use crate::multiformat::numeric::f64_u8;

    /// A symbol away from the image's corner, in a light that falls to a tenth along it.
    #[test]
    fn reads_get_their_place_in_the_image() {
        let bars = encode(&[4, 0, 0, 3, 9, 9, 4, 1, 5, 5, 4, 8, 6]);
        let (width, height) = (600, 260);
        let [left, top, right, bottom] = [170, 90, 170 + 3 * 95, 190];
        let pixels: Vec<u8> = (0..width * height)
            .map(|at| {
                let [x, y] = [at % width, at / width];
                let bar = (top..bottom).contains(&y)
                    && (left..right).contains(&x)
                    && bars[(x - left) / 3] > 0.5;
                let light = 250. * 0.1_f64.powf(usize_f64(x) / usize_f64(width));
                f64_u8(if bar { light * 0.5 } else { light })
            })
            .collect();
        let edges = [left, top, right, bottom].map(usize_f64);
        let polygon = [[0, 1], [2, 1], [2, 3], [0, 3]].map(|c| c.map(|i: usize| edges[i]));
        let image = Gray::new(&pixels, width, height);
        let best = Proposal { polygon, score: 1. };
        let mut sampler = fast_profile::Sampler::default();
        let reads = read_evened(image, best, RETAIL_MASK, &mut sampler);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "4003994155486");
        for (corner, drawn) in reads[0].polygon.iter().zip(polygon) {
            let away = [0, 1].map(|i| (corner[i] - drawn[i]).abs());
            assert!(away[0] < 6. && away[1] < 12., "{:?}", reads[0].polygon);
        }
    }
}
