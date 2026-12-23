//! Ordered, bounded recovery of linear symbols inside localized source regions.
use super::{
    BOXED_LINEAR, PRIMARY_RETAIL, first_result, is_label_sheet_sized, is_large_frame,
    is_linear_read, requested,
};
use crate::format_registry::LINEAR_MASK;
use crate::read::{Read, Region};
use crate::{Error, Image, ScanOptions, Scanner, geometry::overlap_quads};
use barcode_multiformat::formats::{
    CODABAR, CODE39, CODE93, CODE128, DATA_BAR, DATA_BAR_EXPANDED, EAN8, ITF, RETAIL_MASK,
};

/// EAN-13/UPC-A reads that mark a large frame as a batch frame (shelf, carton).
const RETAIL_BATCH_READS: usize = 8;

/// Most half-scale proposals decoded per frame, strongest first.
const HALF_SCALE_PROPOSALS: usize = 32;

/// The strongest stripe proposals from one half-scale raster that no full-frame proposal
/// (`known`) covers.
fn half_scale_proposals(
    localizer: &mut barcode_research_core::stripes::Detector,
    image: Image<'_>,
    known: &[barcode_research_core::oriented::Proposal],
) -> Result<Vec<barcode_research_core::oriented::Proposal>, Error> {
    let view = crate::ImageView::new(
        image.data,
        image.width,
        image.height,
        image.channels,
        image.stride,
    )?;
    let side = barcode_research_core::numeric::usize_f64(image.width.max(image.height));
    let candidates = localizer.detect_at(view, side * 0.5)?;
    let mut found: Vec<barcode_research_core::oriented::Proposal> = Vec::new();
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
    Ok(found)
}

/// Boxes that, with half of [`crate::SHEET_READS`] read from them, also mark a sheet: rotated
/// symbols spend the shared recovery budgets before eight of them are read.
const SHEET_BOXES: usize = 16;

/// Whether a first-hit scan already has a read that survives the final checks.
fn stops_here(
    image: Image<'_>,
    reads: &[Read],
    found: &[Read],
    options: ScanOptions,
) -> Result<bool, Error> {
    if !options.stop_after_first || !reads.iter().chain(found).any(Read::can_stop_early) {
        return Ok(false);
    }
    let all: Vec<_> = reads.iter().chain(found).cloned().collect();
    let start = crate::timer::Timer::start();
    Ok(first_result(image, &all, &[], None, options, &start)?.is_some())
}

/// Outlines that do not overlap an earlier one of them: the physical symbols of reads,
/// where several boxes of one symbol can each read it.
fn separate_outlines<'a>(outlines: impl IntoIterator<Item = &'a crate::Quad>) -> usize {
    let mut kept: Vec<&crate::Quad> = Vec::new();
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
        if !reads
            .iter()
            .any(|old| overlap_quads(&read.polygon, &old.polygon).0 > 0.)
        {
            reads.push(read);
        }
    }
}

/// The fraction of quadrilateral `quad`'s area inside a `width` x `height` image.
fn inside_fraction(quad: &[[f64; 2]; 4], width: usize, height: usize) -> f64 {
    let area = |polygon: &[[f64; 2]]| {
        (0..polygon.len())
            .map(|k| {
                let (from, to) = (polygon[k], polygon[(k + 1) % polygon.len()]);
                from[0] * to[1] - to[0] * from[1]
            })
            .sum::<f64>()
            .abs()
            / 2.
    };
    let whole = area(quad);
    if whole <= 0. {
        return 0.;
    }
    let (right, bottom) = (
        barcode_multiformat::numeric::usize_f64(width),
        barcode_multiformat::numeric::usize_f64(height),
    );
    // Clip against each image edge in turn: (axis, bound, whether inside lies below).
    let mut polygon = quad.to_vec();
    for (axis, bound, below) in [
        (0, 0., false),
        (0, right, true),
        (1, 0., false),
        (1, bottom, true),
    ] {
        let inside = |point: [f64; 2]| {
            if below {
                point[axis] <= bound
            } else {
                point[axis] >= bound
            }
        };
        let mut clipped = Vec::with_capacity(polygon.len() + 2);
        for k in 0..polygon.len() {
            let (from, to) = (polygon[k], polygon[(k + 1) % polygon.len()]);
            if inside(from) {
                clipped.push(from);
            }
            if inside(from) != inside(to) {
                let share = (bound - from[axis]) / (to[axis] - from[axis]);
                clipped.push([
                    from[0] + share * (to[0] - from[0]),
                    from[1] + share * (to[1] - from[1]),
                ]);
            }
        }
        polygon = clipped;
    }
    area(&polygon) / whole
}
/// Fewest digits of ITF read in the boxes of a finer vote.
#[cfg(not(feature = "low"))]
const FINE_ITF_DIGITS: usize = 8;
/// Largest residual of MSI fitted to the gray levels of such a box.
#[cfg(not(feature = "low"))]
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
/// those still unread the formats other than EAN/UPC. Such boxes include unread 2D rows, in which MSI
/// and short ITF, with a weak or no check digit, can read: MSI needs a close fit.
fn read_boxes(
    image: Image<'_>,
    boxes: &[crate::Proposal],
    mask: u64,
    known: &[Read],
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> Result<Vec<Read>, Error> {
    let (mut reads, _) = crate::fast_linear::recover_proposals(image, boxes, mask, sampler)?;
    let gray = crate::fast_linear::gray_symbologies(mask);
    if !gray.is_empty() {
        let rest = boxes.iter().filter(|p| unread_by(&reads, p));
        let known: Vec<_> = known.iter().chain(&reads).cloned().collect();
        let found = crate::fast_linear::recover_gray_linear(image, rest, &gray, &known, sampler)?;
        reads.extend(found.into_iter().filter(|read| {
            read.format != "MSIPlessey"
                || (read.payload.error).is_some_and(|error| error <= FINE_MSI_RESIDUAL)
        }));
    }
    reads.retain(|read| read.format != "ITF" || read.text.len() >= FINE_ITF_DIGITS);
    Ok(reads)
}

fn unread_by(reads: &[Read], p: &crate::Proposal) -> bool {
    !reads
        .iter()
        .any(|r| overlap_quads(&r.polygon, &p.polygon).0 > 0.)
}

impl Scanner {
    /// The last pass over a frame in which nothing at all was read: the best box of a vote that
    /// counts faint edges as well, then the best ones of a vote on a finer raster, which a
    /// sheet of small symbols needs. Either goes on while its boxes read. The gray levels of
    /// the boxes `tried` read no retail symbol before.
    pub(super) fn look_again(
        &mut self,
        image: Image<'_>,
        options: ScanOptions,
        mask: u64,
        tried: &[crate::Quad],
    ) -> Result<Vec<Read>, Error> {
        use crate::segment_voting::{closer_boxes, faint_boxes};
        type Vote = fn(Image<'_>) -> Vec<crate::Proposal>;
        const VOTES: [(Vote, usize); 2] = [(faint_boxes, 1), (closer_boxes, 3)];
        let mask = mask & (RETAIL_MASK | BOXED_LINEAR);
        if mask == 0 {
            return Ok(Vec::new());
        }
        let im = crate::pipeline::checked_image(image)?;
        let printed = |p: &crate::Proposal| !crate::texture::texture_proposal(image, &p.polygon);
        let mut profiles = std::mem::take(&mut self.fast_profiles);
        let reads = profiles.with_source_cache(im, |sampler| {
            let mut reads = Vec::new();
            for (vote, patience) in VOTES {
                let mut misses = 0;
                for best in vote(image).into_iter().filter(printed) {
                    if !unread_by(&reads, &best) {
                        continue;
                    }
                    let q = best.polygon;
                    let mut found = Vec::new();
                    if !tried.iter().any(|old| crate::pipeline::same_box(old, &q)) {
                        let gray = crate::fast_linear::read_gray_retail(im, q, mask, sampler);
                        found.extend(gray.into_iter().filter_map(|read| requested(read, mask)));
                    }
                    if found.is_empty() {
                        found = read_boxes(image, &[best], mask, &reads, sampler)?;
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
            Ok(reads)
        });
        self.fast_profiles = profiles;
        reads
    }

    /// The matrix readers take most of the time of a mixed selection. Before them, a
    /// first-hit scan decodes the voted boxes for these linear formats.
    pub(super) fn first_linear(
        &mut self,
        image: Image<'_>,
        options: ScanOptions,
        mask: u64,
    ) -> Result<Option<scanner_types::EngineScan>, Error> {
        if !options.stop_after_first || mask & FIRST_PASS_LINEAR == 0 || mask & !LINEAR_MASK == 0 {
            return Ok(None);
        }
        let start = crate::timer::Timer::start();
        let proposals = crate::segment_voting::localize(image).proposals;
        let mut profiles = std::mem::take(&mut self.fast_profiles);
        let found = profiles.with_source_cache(
            crate::ImageView::new(
                image.data,
                image.width,
                image.height,
                image.channels,
                image.stride,
            )?,
            |sampler| {
                crate::fast_linear::recover_proposals(
                    image,
                    &proposals,
                    mask & FIRST_PASS_LINEAR,
                    sampler,
                )
            },
        );
        self.fast_profiles = profiles;
        let (reads, mut regions) = found?;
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
        image: Image<'_>,
        options: ScanOptions,
        mask: u64,
        primary: Option<&crate::Result>,
        reads: &mut Vec<Read>,
        unread: &mut Vec<Region>,
    ) -> Result<(), Error> {
        let mut profiles = std::mem::take(&mut self.fast_profiles);
        let result = profiles.with_source_cache(
            crate::ImageView::new(
                image.data,
                image.width,
                image.height,
                image.channels,
                image.stride,
            )?,
            |sampler| {
                let localized;
                let voted_further;
                // The first boxes and voting's boxes beyond its limit: the primary scan's, or
                // this pass's own segment voting, whose boxes follow rotated and warped bars.
                let (proposals, further) = if let Some(primary) = primary {
                    (
                        primary.proposals.as_slice(),
                        primary.further_proposals.as_slice(),
                    )
                } else {
                    let voted = crate::segment_voting::localize(image);
                    localized = voted.proposals;
                    voted_further = voted.more;
                    (localized.as_slice(), voted_further.as_slice())
                };
                // Every non-retail linear format reuses the localized boxes; Low does the same in
                // its fast path. DataBar and DataBar Expanded gained most (Low reads them best).
                let oriented_mask = mask & BOXED_LINEAR;
                let (mut found, mut pending) = crate::fast_linear::recover_proposals(
                    image,
                    proposals,
                    oriented_mask,
                    sampler,
                )?;
                if stops_here(image, reads, &found, options)? {
                    reads.append(&mut found);
                    if options.include_regions {
                        unread.extend(pending);
                    }
                    return Ok(());
                }
                // A sheet of symbols read through many of its first boxes: decode the further
                // segment-voting boxes that no read covers. Boxes of one symbol can each read
                // it, so only reads apart from each other count.
                let symbols = separate_outlines(found.iter().map(|read| &read.polygon));
                let sheet_like = symbols >= crate::SHEET_READS
                    || (symbols >= crate::SHEET_READS / 2 && proposals.len() >= SHEET_BOXES);
                if oriented_mask != 0 && sheet_like {
                    // The first boxes share the recovery budgets, which a sheet uses up:
                    // its unread first boxes and further boxes get Low's per box.
                    let sheet: Vec<_> = proposals
                        .iter()
                        .chain(further)
                        .copied()
                        .filter(|p| {
                            !reads
                                .iter()
                                .chain(found.iter())
                                .any(|read| overlap_quads(&read.polygon, &p.polygon).0 > 0.)
                        })
                        .collect();
                    if !sheet.is_empty() {
                        let (extra, _) = crate::fast_linear::recover_sheet(
                            image,
                            &sheet,
                            oriented_mask,
                            sampler,
                        )?;
                        found.extend(extra);
                    }
                }
                // Segment voting (and the retail boxes, on its 768-pixel raster) can miss thin
                // and partial symbols, such as rows of small labels on a large sheet. Frames
                // without a linear read fall back to the sparse search's stripe boxes; reads of 2D
                // formats do not stop it. Large label sheets carry many
                // short Code 128 fields: one read there also takes the stripe boxes, with retail
                // selected only on frames above twice that raster.
                let linear_read = reads.iter().chain(found.iter()).any(is_linear_read);
                let large = is_large_frame(image.width, image.height);
                let label_sheet = is_label_sheet_sized(image.width, image.height)
                    && reads
                        .iter()
                        .chain(found.iter())
                        .any(|read| read.format == "Code128");
                if oriented_mask != 0
                    && (!linear_read || (label_sheet && (primary.is_none() || large)))
                {
                    let im = crate::ImageView::new(
                        image.data,
                        image.width,
                        image.height,
                        image.channels,
                        image.stride,
                    )?;
                    let stripes = self.localizer.detect_sparse(im)?;
                    if !stripes.is_empty() {
                        let (extra, regions) = crate::fast_linear::recover_proposals(
                            image,
                            &stripes,
                            oriented_mask,
                            sampler,
                        )?;
                        found.extend(extra);
                        pending.extend(regions);
                    }
                    if stops_here(image, reads, &found, options)? {
                        reads.append(&mut found);
                        if options.include_regions {
                            unread.extend(pending);
                        }
                        return Ok(());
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
                        .filter(|read| matches!(read.format.as_str(), "EAN13" | "UPCA"))
                        .count()
                        >= RETAIL_BATCH_READS
                {
                    let boxes = half_scale_proposals(&mut self.localizer, image, proposals)?;
                    let (extra, _) = crate::fast_linear::recover_proposals(
                        image,
                        &boxes,
                        mask & RETAIL_MASK,
                        sampler,
                    )?;
                    for read in extra {
                        if !reads
                            .iter()
                            .any(|old| overlap_quads(&old.polygon, &read.polygon).0 > 0.)
                        {
                            reads.push(read);
                        }
                    }
                }
                // Bars blurred together, or about one pixel wide, leave no edges to
                // threshold: read them from the gray levels of the boxes still unread. The
                // long stripes of a textured ground (wood, corrugated board) form boxes
                // reaching far beyond the image, which are left out.
                let gray = crate::fast_linear::gray_symbologies(mask);
                if !gray.is_empty() {
                    let boxes = proposals
                        .iter()
                        .filter(|p| inside_fraction(&p.polygon, image.width, image.height) >= 0.9);
                    let extra = crate::fast_linear::recover_gray_linear(
                        image, boxes, &gray, reads, sampler,
                    )?;
                    push_apart(reads, crate::linear_duplicates::merge(extra, image));
                }
                // Small reads in a large frame: decode the boxes of a finer vote, the primary
                // scan's when it voted again, with the first boxes' readers and then the gray
                // readers. Retail symbols there are the primary scan's. A very large frame with
                // several boxes and no linear read votes again too.
                #[cfg(not(feature = "low"))]
                {
                    let voted;
                    let fine = if let Some(boxes) =
                        primary.and_then(|p| p.fine_proposals.as_deref())
                    {
                        boxes
                    } else {
                        let linear: Vec<_> = reads
                            .iter()
                            .filter(|r| is_linear_read(r))
                            .map(|r| r.polygon)
                            .collect();
                        voted = if linear.is_empty() {
                            crate::segment_voting::empty_frame_boxes(image, proposals, further)
                        } else {
                            crate::segment_voting::fine_boxes(image, &linear, proposals, further)
                        }
                        .unwrap_or_default();
                        &voted
                    };
                    let boxes: Vec<_> = fine
                        .iter()
                        .filter(|p| unread_by(reads, p))
                        .copied()
                        .collect();
                    if !boxes.is_empty() && oriented_mask != 0 {
                        push_apart(
                            reads,
                            read_boxes(image, &boxes, oriented_mask, reads, sampler)?,
                        );
                    }
                }
                if options.include_regions {
                    unread.extend(pending);
                }
                Ok(())
            },
        );
        self.fast_profiles = profiles;
        result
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
