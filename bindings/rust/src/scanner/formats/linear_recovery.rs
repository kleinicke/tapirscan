//! Ordered, bounded recovery of linear symbols inside localized source regions.
use super::{
    BOXED_LINEAR, Found, SHORT_RETAIL, averaged_pixels, is_label_sheet_sized, is_large_frame,
    is_linear_read, requested,
};
use crate::Format;
use crate::multiformat::formats::{
    CODABAR, CODE11, DATALOGIC25, IATA25, INDUSTRIAL25, ITF, LINEAR_MASK, MATRIX25, MSI_PLESSEY,
    PHARMACODE, RETAIL_MASK, TELEPEN_NUMERIC, UPCE,
};
use crate::multiformat::numeric::{f64_f32, f64_usize, usize_f64};
use crate::multiformat::{fast_profile, stripes};
use crate::scanner::geometry::{distance, overlap_quads};
use crate::scanner::pipeline::Voted;
use crate::scanner::read::Read;
use crate::scanner::segment_voting;
use crate::scanner::{
    Gray, Proposal, Quad, SHEET_READS, ScanOptions, Scanner, even_light, fast_linear,
    linear_duplicates, pipeline, signal_recovery, texture,
};

/// Boxes that, with half of [`crate::SHEET_READS`] read from them, also mark a sheet: rotated
/// symbols spend the shared recovery budgets before eight of them are read.
const SHEET_BOXES: usize = 16;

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

/// Fewest digits of ITF read in the boxes of a finer vote, in those of a sheet's, and in both
/// with a close fit.
const FINE_ITF_DIGITS: usize = 8;
const SHEET_ITF_DIGITS: usize = 6;
const CLOSE_ITF_DIGITS: usize = 4;
/// Largest residuals of MSI and of shorter ITF fitted to the gray levels of such a box.
const FINE_MSI_RESIDUAL: f64 = 0.04;
const FINE_ITF_RESIDUAL: f64 = 0.02;

/// Read the linear formats of `mask` in `boxes` of a second vote, then from the gray levels of
/// those still unread and not often `missed` the formats other than EAN/UPC. Such boxes include
/// unread 2D rows, in which MSI and short ITF, with a weak or no check digit, can read: MSI and
/// ITF of fewer than `itf_digits` need a close fit.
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
    reads.retain(|read| read.format != Format::Itf || read.text.len() >= itf_digits);
    let gray = fast_linear::gray_symbologies(mask);
    if !gray.is_empty() {
        let rest = boxes.iter().filter(|p| apart(&reads, &p.polygon));
        let known: Vec<_> = known.iter().chain(&reads).cloned().collect();
        let found = fast_linear::recover_gray_linear(image, rest, &gray, &known, missed, sampler);
        reads.extend(found.into_iter().filter(|read| {
            let close = |limit| read.error.is_some_and(|error| error <= limit);
            match read.format {
                Format::MsiPlessey => close(FINE_MSI_RESIDUAL),
                Format::Itf => {
                    let digits = read.text.len();
                    digits >= itf_digits || digits >= CLOSE_ITF_DIGITS && close(FINE_ITF_RESIDUAL)
                }
                _ => true,
            }
        }));
    }
    reads
}

/// Read those of `boxes` that no read overlaps, one after the other, until `misses` in a row
/// read nothing, or only until the first read.
pub(crate) fn read_open(
    boxes: impl IntoIterator<Item = Proposal>,
    misses: usize,
    first_only: bool,
    reads: &mut Vec<Read>,
    mut read: impl FnMut(Proposal) -> Vec<Read>,
) {
    let (mut boxes, mut left) = (boxes.into_iter(), misses);
    while left > 0 && (!first_only || reads.is_empty()) {
        let Some(proposal) = boxes.next() else {
            return;
        };
        if apart(reads, &proposal.polygon) {
            let found = read(proposal);
            left = if found.is_empty() { left - 1 } else { misses };
            push_apart(reads, found);
        }
    }
}

/// The last pass of Low, over a sheet of small symbols: the boxes of a finer vote. `proposals`
/// are the first ones of the first vote, `whole` those of its tried boxes that are undivided.
pub(crate) fn read_small_symbols(
    image: Gray<'_>,
    proposals: &[Proposal],
    whole: &[Proposal],
    mask: u64,
    first_only: bool,
    sampler: &mut fast_profile::Sampler,
    reads: &mut Vec<Read>,
) {
    const MISSES: usize = 6;
    // Part of a longer symbol can look like a short one.
    let mask = mask & LINEAR_MASK & !SHORT_RETAIL;
    if mask == 0 || first_only && !reads.is_empty() {
        return;
    }
    let open = proposals.iter().filter(|p| apart(reads, &p.polygon));
    let values = values(reads.iter().filter(|read| is_linear_read(read)));
    let boxes = segment_voting::small_symbol_boxes(image, values, open, whole);
    let missed = &mut Vec::new();
    read_open(boxes, MISSES, first_only, reads, |proposal| {
        read_box(image, proposal, false, mask, missed, sampler)
    });
}

/// The linear reads of a box that no read overlaps, by the gray levels of a retail symbol if
/// `retail`.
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

/// Most pixels of a copy that is read again.
const COPIED_PIXELS: usize = 1 << 19;

/// The [`read_box`] of a copy of the part of the image around the box, reduced by `factor` and
/// with `even` light.
fn read_copy(
    image: Gray<'_>,
    mut best: Proposal,
    (factor, even): (usize, bool),
    mask: u64,
    sampler: &mut fast_profile::Sampler,
) -> Vec<Read> {
    let quad = best.polygon.map(|corner| corner.map(f64_f32));
    let Some([left, top, right, bottom]) =
        signal_recovery::crop_bounds(&quad, image.width, image.height)
    else {
        return Vec::new();
    };
    let size = [right - left, bottom - top];
    if mask == 0 || size[0] * size[1] > COPIED_PIXELS * factor * factor {
        return Vec::new();
    }
    let rows = image.data[top * image.width..bottom * image.width].chunks_exact(image.width);
    let part: Vec<_> = rows.map(|row| &row[left..right]).collect();
    let (mut out, mut copy) = (size, part.concat());
    if factor > 1 {
        (out, copy) = averaged_pixels(&copy, size, size[0].max(size[1]) / factor);
    }
    if even {
        copy = even_light::evened(Gray::new(&copy, out[0], out[1]));
    }
    let origin = [left, top].map(usize_f64);
    let scale = [0, 1].map(|i| usize_f64(size[i]) / usize_f64(out[i]));
    for corner in &mut best.polygon {
        *corner = [0, 1].map(|i| (corner[i] - origin[i]) / scale[i]);
    }
    let copy = Gray::new(&copy, out[0], out[1]);
    let mut reads = read_box(copy, best, true, mask, &mut Vec::new(), sampler);
    for read in &mut reads {
        for corner in read.sources.iter_mut().chain([&mut read.polygon]).flatten() {
            *corner = [0, 1].map(|i| corner[i] * scale[i] + origin[i]);
        }
    }
    reads
}

/// The [`read_box`] of a copy with even light, reduced by `factor`. Even light also brings out
/// what covers a code, and only the check digit or the fixed shapes of the characters tell the
/// numbers made up there: ITF and Codabar have neither and are read from a reduced copy only.
fn read_evened(
    image: Gray<'_>,
    best: Proposal,
    factor: usize,
    mask: u64,
    sampler: &mut fast_profile::Sampler,
) -> Vec<Read> {
    const UNCHECKED: u64 = ITF | CODABAR;
    let reads = read_copy(image, best, (factor, true), mask & !UNCHECKED, sampler);
    if factor == 1 || !reads.is_empty() {
        return reads;
    }
    read_copy(image, best, (factor, false), mask & UNCHECKED, sampler)
}

/// How many pixels become one where a box is larger than it needs to be: a module of an EAN-13
/// as long keeps 3.5 pixels. In a large symbol, a line of pixels takes specks and scratches of
/// worn print for bars and spaces; a pixel of a reduced copy is the mean of several.
fn reduction(best: &Proposal) -> usize {
    let module = distance(best.polygon[0], best.polygon[1]) / 95.;
    f64_usize(module / 3.5).clamp(1, 4)
}

/// The number of different values among `reads`.
fn values<'a>(reads: impl Iterator<Item = &'a Read>) -> usize {
    let mut values: Vec<_> = reads.map(|r| (r.format as u64, &r.text)).collect();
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
        let boxes = segment_voting::sheet_boxes(image, values(reads.iter()), &outlines);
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
    /// while its boxes read. One box of the frame gets a copy with even light: the first large
    /// one is read from a reduced copy only, a smaller one before it if it does not read. The gray levels of the boxes `tried` read no retail symbol before.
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
            (closer_boxes, 2, !0),
            (low_boxes, 2, !UPCE),
        ];
        let mask = mask & (RETAIL_MASK | BOXED_LINEAR);
        if mask == 0 {
            return Vec::new();
        }
        let printed = |p: &Proposal| !texture::texture_proposal(image, &p.polygon);
        let first_only = options.stop_after_first;
        let mut profiles = std::mem::take(&mut self.fast_profiles);
        let reads = profiles.with_source_cache(image, |sampler| {
            let mut reads = Vec::new();
            let mut copy = true;
            for (vote, misses, formats) in VOTES {
                let mask = mask & formats;
                let boxes = vote(image).into_iter().filter(printed);
                read_open(boxes, misses, first_only, &mut reads, |best| {
                    let factor = reduction(&best);
                    if factor > 1 && std::mem::take(&mut copy) {
                        return read_evened(image, best, factor, mask, sampler);
                    }
                    let known = tried
                        .iter()
                        .any(|old| pipeline::same_box(old, &best.polygon));
                    let mut found =
                        read_box(image, best, !known, mask, &mut self.gray_misses, sampler);
                    if found.is_empty() && std::mem::take(&mut copy) {
                        found = read_evened(image, best, factor, mask, sampler);
                    }
                    found
                });
                if !reads.is_empty() {
                    break;
                }
            }
            reads
        });
        self.fast_profiles = profiles;
        reads
    }

    /// Add to `result` the linear reads of `mask` in the boxes and rows of the `retail` scan, or
    /// without one in the `voted` boxes.
    pub(super) fn recover_linear_regions(
        &mut self,
        image: Gray<'_>,
        options: ScanOptions,
        mask: u64,
        retail: Option<&pipeline::Retail>,
        voted: Option<Voted>,
        result: &mut Found,
    ) {
        let Found { reads, unread, .. } = result;
        let mut profiles = std::mem::take(&mut self.fast_profiles);
        profiles.with_source_cache(image, |sampler| {
            // The boxes and their reads from the retail scan, or from this pass's own segment
            // voting, whose boxes follow rotated and warped bars. Every non-retail linear format
            // reuses the localized boxes; Low does the same in its fast path. DataBar and
            // DataBar Expanded gained most (Low reads them best).
            let oriented_mask = mask & BOXED_LINEAR;
            let boxes_here;
            let (boxes, (mut found, mut pending)) = if let Some(retail) = retail {
                (&retail.boxes, retail.linear.clone())
            } else {
                let mut voted = voted.unwrap_or_else(|| Voted::new(image, false, sampler));
                let rows = std::mem::take(voted.read_rows(image, oriented_mask, sampler));
                boxes_here = voted.boxes;
                (&boxes_here, rows)
            };
            let proposals = &boxes.proposals;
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
                let stripes = stripes::detect(image);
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
            }
            reads.extend(found);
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
mod read_copy_tests {
    use super::*;
    use crate::multiformat::gray_ean::encode;
    use crate::multiformat::numeric::f64_u8;

    /// Read a symbol of `module` pixels per module away from the image's corner, whose places
    /// have the gray levels that `level` gives for them and whether they lie on a bar, from its
    /// copy reduced by `factor`.
    fn check(module: usize, factor: usize, level: impl Fn([usize; 2], bool) -> f64) {
        let bars = encode(&[4, 0, 0, 3, 9, 9, 4, 1, 5, 5, 4, 8, 6]);
        let (width, height) = (200 * module, 87 * module);
        let [left, top, right, bottom] = [57, 30, 57 + 95, 63].map(|at| at * module);
        let pixels: Vec<u8> = (0..width * height)
            .map(|at| {
                let [x, y] = [at % width, at / width];
                let bar = (top..bottom).contains(&y)
                    && (left..right).contains(&x)
                    && bars[(x - left) / module] > 0.5;
                f64_u8(level([x, y], bar))
            })
            .collect();
        let edges = [left, top, right, bottom].map(usize_f64);
        let polygon = [[0, 1], [2, 1], [2, 3], [0, 3]].map(|c| c.map(|i: usize| edges[i]));
        let image = Gray::new(&pixels, width, height);
        let best = Proposal { polygon, score: 1. };
        let mut sampler = fast_profile::Sampler::default();
        let missed = read_box(
            image,
            best,
            true,
            RETAIL_MASK,
            &mut Vec::new(),
            &mut sampler,
        );
        assert_eq!(missed.len(), 0);
        assert_eq!(reduction(&best), factor);
        let reads = read_evened(image, best, factor, RETAIL_MASK, &mut sampler);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "4003994155486");
        for (corner, drawn) in reads[0].polygon.iter().zip(polygon) {
            let away = [0, 1].map(|i| (corner[i] - drawn[i]).abs() / usize_f64(module));
            assert!(away[0] < 2. && away[1] < 4., "{:?}", reads[0].polygon);
        }
    }

    /// The light at `x` that falls to a hundredth within `reach` pixels.
    fn falling(x: usize, reach: f64) -> f64 {
        250. * 0.01_f64.powf(usize_f64(x) / reach)
    }

    #[test]
    fn light_that_falls_along_a_symbol_is_evened() {
        check(3, 1, |[x, _], bar| {
            falling(x, 600.) * if bar { 0.5 } else { 1. }
        });
    }

    #[test]
    fn a_large_symbol_with_specks_in_its_bars_is_reduced() {
        // Every third block of two by two pixels, by a hash of its place.
        let speck = |[x, y]: [usize; 2]| (x / 2 * 7919 + y / 2 * 104_729) % 1009 % 3 == 0;
        check(14, 4, |at, bar| if bar && !speck(at) { 40. } else { 220. });
        // Light on dark, in falling light.
        check(14, 4, |at, bar| {
            falling(at[0], 5600.) * if bar && !speck(at) { 1. } else { 0.3 }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::blur::phi;
    use crate::multiformat::numeric::{f32_u8, f32_usize, usize_f32};

    /// The ITF symbols that a box around bars and spaces of `widths` modules reads. A module is
    /// 1.6 pixels wide, blurred by 0.8 modules, with a ripple of `noise` gray levels.
    fn read(widths: &[f32], noise: f32) -> Vec<Read> {
        const MODULE: f32 = 1.6;
        const HIGH: usize = 60;
        let mut edges = vec![15.];
        for width in widths {
            edges.push(edges[edges.len() - 1] + width);
        }
        let last = edges[edges.len() - 1];
        let width = f32_usize((last + 15.) * MODULE);
        let level = |x: usize| {
            let share = |edge: f32| phi(((usize_f32(x) + 0.5) / MODULE - edge) / 0.8);
            let (bars, _) = edges.as_chunks();
            let dark: f32 = bars.iter().map(|&[a, b]| share(a) - share(b)).sum();
            f32_u8(200. - 140. * dark + noise * (usize_f32(x) * 2.3).sin())
        };
        let row: Vec<u8> = (0..width).map(level).collect();
        let pixels = row.repeat(HIGH);
        let [left, right] = [edges[0] - 1., last + 1.].map(|edge| f64::from(edge * MODULE));
        let polygon = [[left, 5.], [right, 5.], [right, 55.], [left, 55.]];
        let boxes = [Proposal { polygon, score: 1. }];
        let image = Gray::new(&pixels, width, HIGH);
        let sampler = &mut fast_profile::Sampler::default();
        read_boxes(
            image,
            &boxes,
            ITF,
            FINE_ITF_DIGITS,
            &[],
            &mut Vec::new(),
            sampler,
        )
    }

    #[test]
    fn short_itf_in_a_finer_box_needs_four_digits_and_a_close_fit() {
        const START: [f32; 4] = [1.; 4];
        const ONE_TWO: [f32; 10] = [3., 1., 1., 3., 1., 1., 1., 1., 3., 3.];
        const THREE_FOUR: [f32; 10] = [3., 1., 3., 1., 1., 3., 1., 1., 1., 3.];
        const STOP: [f32; 3] = [3., 1., 1.];
        let four = [&START[..], &ONE_TWO, &THREE_FOUR, &STOP].concat();
        for noise in [0., 10.] {
            let reads = read(&four, noise);
            assert_eq!(reads.len(), 1, "{noise}");
            assert_eq!(reads[0].text, "1234");
        }
        assert!(read(&four, 20.).is_empty());
        let two = [&START[..], &ONE_TWO, &STOP].concat();
        assert!(read(&two, 0.).is_empty());
    }
}
