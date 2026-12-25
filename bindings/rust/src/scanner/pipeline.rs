//! The retail scan of Medium: EAN-13 (with UPC-A) in the rows of the boxes of the bar-segment
//! vote, then EAN-13, EAN-8 and UPC-E in the gray levels of those that stay unread.
use super::{
    Effort, Gray, Proposal, Quad,
    formats::{BOXED_LINEAR, PRIMARY_RETAIL},
    read::{Read, Region},
    segment_voting::{self, Localized},
};
use crate::Format;
use crate::multiformat::fast_profile::Sampler;
use crate::multiformat::{Detection, Scan, formats, shear};
use crate::scanner::{SHEET_READS, read};

/// Boxes scanned together.
const BATCH: usize = 24;

/// The boxes of the vote over a frame, and what a first-hit scan read in their rows.
#[derive(Default)]
pub(crate) struct Voted {
    pub boxes: Localized,
    /// The boxes that seem to lie on a texture, which only formats other than EAN/UPC read.
    pub textures: Vec<Proposal>,
    /// The reads of every linear format, and the boxes without one.
    pub rows: Option<(Vec<Read>, Vec<Region>)>,
}

impl Voted {
    /// Vote over `image`; with `retail` formats, boxes on textures are set apart.
    pub(crate) fn new(image: Gray<'_>, retail: bool, sampler: &mut Sampler) -> Self {
        let mut boxes = segment_voting::localize(image, Effort::Medium, sampler);
        let mut textures = Vec::new();
        if retail {
            let repeats = |p: &Proposal| super::texture::texture_proposal(image, &p.polygon);
            (textures, boxes.proposals) = boxes.proposals.into_iter().partition(repeats);
        }
        Self {
            boxes,
            textures,
            rows: None,
        }
    }

    /// The rows of the boxes, read in `formats` unless they were before.
    pub(crate) fn read_rows(
        &mut self,
        image: Gray<'_>,
        formats: u64,
        sampler: &mut Sampler,
    ) -> &mut (Vec<Read>, Vec<Region>) {
        let boxes = &self.boxes.proposals;
        let read = || super::fast_linear::recover_proposals(image, boxes, formats, sampler);
        self.rows.get_or_insert_with(read)
    }
}

/// The boxes of a frame and what the retail scan read in them.
#[derive(Default)]
pub(crate) struct Retail {
    /// The boxes that seem to lie on a texture, which only the other linear formats read.
    pub textures: Vec<Proposal>,
    /// The boxes of the vote, and its first one again, sheared, if its rows were not read.
    pub boxes: Localized,
    /// Boxes of the finer vote over a frame with small reads, when it ran.
    pub fine: Option<Vec<Proposal>>,
    pub reads: Reads,
    /// The reads of the other linear formats in the rows of the boxes, and their unread regions.
    pub linear: (Vec<Read>, Vec<Region>),
}

/// The reads of the retail scan. They are not merged: each keeps the outline that was decoded.
#[derive(Default)]
pub(crate) struct Reads {
    /// EAN-13, which UPC-A is part of.
    pub long: Vec<Read>,
    /// EAN-8 and UPC-E.
    pub short: Vec<Read>,
    /// The boxes whose gray levels were read.
    pub tried: Vec<Quad>,
    /// The symbols of `long` as far as their bars reach.
    whole: Vec<Read>,
    /// The outlines of the reads of other formats.
    others: Vec<Quad>,
}

/// Scan `image` for the retail formats among `selected` in the `voted` boxes, beside what the
/// `scans` of the whole image read.
pub(crate) fn scan(
    image: Gray<'_>,
    selected: u64,
    voted: Option<Voted>,
    scans: &[Scan],
    sampler: &mut Sampler,
) -> Retail {
    let voted = voted.unwrap_or_else(|| Voted::new(image, true, sampler));
    let Voted {
        mut boxes,
        textures,
        rows,
    } = voted;
    let polygon = |read: &Detection| read.polygon.map(|point| point.map(f64::from));
    let swept = scans.iter().flat_map(|scan| &scan.barcodes);
    // The boxes on a sure read of the sweep hold no retail symbol.
    let coverage: Vec<Quad> = if selected & PRIMARY_RETAIL == 0 {
        Vec::new()
    } else {
        let sure = |read: &&Detection| match read.format {
            Format::Code128 => read.support >= 3 && read.error <= 0.08,
            Format::Code39 => read.support >= 8 && read.error <= 0.035 && read.text.len() >= 8,
            _ => false,
        };
        swept.clone().filter(sure).map(polygon).collect()
    };
    let coverage = &coverage;
    let others = swept.map(polygon).collect();
    let mut reads = Reads {
        others,
        ..Reads::default()
    };
    let mut linear = (Vec::new(), Vec::new());
    // The boxes whose rows the other linear formats have yet to read.
    let mut open = 0;
    if let Some((found, unread)) = rows {
        let (retail, others): (Vec<_>, _) =
            found.into_iter().partition(|r| read::is_retail(r.format));
        let long = retail.into_iter().filter(|read| {
            read.format == Format::Ean13 && !super::formats::covered(&read.polygon, coverage)
        });
        reads.admit(image, long.collect());
        linear = (others, unread);
        open = boxes.proposals.len();
    } else {
        reads.scan_rows(image, &boxes.proposals, coverage, sampler);
    }
    // The first box again, sheared to follow its bars, for what its rows leave unread.
    let whole: Vec<Quad> = reads.whole.iter().map(|read| read.polygon).collect();
    let unread = |first: &&Proposal| !beside(&first.polygon, &whole, &[]).is_empty();
    let sheared = boxes.proposals.first().filter(unread);
    let sheared = sheared.and_then(|p| shear::refine(image, p.polygon));
    reads.scan_rows(image, sheared.as_slice(), coverage, sampler);
    boxes.proposals.extend(sheared);
    // A sheet of symbols read through many of its first boxes: scan its further boxes.
    if reads.long.len() >= SHEET_READS {
        let boxes = without_textures(boxes.more.clone(), image);
        reads.scan_rows(image, &boxes, coverage, sampler);
    }
    // Bars of another format hold no retail symbol: its rows cost far less than the gray
    // levels of its box.
    let formats = selected & BOXED_LINEAR;
    if formats != 0 {
        let (found, unread) = sampler.with_source_cache(image, |sampler| {
            let open = &boxes.proposals[open..];
            super::fast_linear::recover_proposals(image, open, formats, sampler)
        });
        linear.0.extend(found);
        linear.1.extend(unread);
        let sure = linear.0.iter().filter(|read| read.can_stop_early());
        reads.others.extend(sure.map(|read| read.polygon));
    }
    let all = [&boxes.proposals, &boxes.more].map(Vec::as_slice);
    reads.scan_gray(image, selected, coverage, all, sampler);
    // Small reads in a large frame: scan the boxes of a finer vote.
    let known = reads.outlines();
    let fine = segment_voting::fine_boxes(image, &known, &boxes);
    if let Some(fine) = &fine {
        let boxes = without_textures(segment_voting::open_boxes(fine, &known), image);
        reads.scan_rows(image, &boxes, coverage, sampler);
        reads.scan_gray(image, selected, coverage, [&boxes, &[]], sampler);
    }
    reads.scan_neighbours(image, selected, coverage, sampler);
    reads.drop_short_ghosts();
    Retail {
        textures,
        boxes,
        fine,
        reads,
        linear,
    }
}

impl Reads {
    fn outlines(&self) -> Vec<Quad> {
        let reads = self.long.iter().chain(&self.short);
        reads.map(|read| read.polygon).collect()
    }

    /// Read EAN-13 in the rows of `boxes`.
    fn scan_rows(
        &mut self,
        image: Gray<'_>,
        boxes: &[Proposal],
        coverage: &[Quad],
        sampler: &mut Sampler,
    ) {
        let open = |p: &&Proposal| !super::formats::covered(&p.polygon, coverage);
        let boxes: Vec<_> = boxes.iter().filter(open).copied().collect();
        for batch in boxes.chunks(BATCH) {
            let (reads, _) = sampler.with_source_cache(image, |sampler| {
                super::fast_linear::recover_proposals(image, batch, formats::EAN13, sampler)
            });
            self.admit(image, reads);
        }
    }

    /// Add the EAN-13 reads of `found` with enough rows that belong to no symbol already read.
    fn admit(&mut self, image: Gray<'_>, found: Vec<Read>) {
        let on = |a: &Read, b: &Read| super::geometry::overlap_quads(&a.polygon, &b.polygon).0;
        for read in found {
            let mut others = self.whole.iter().chain(&self.long);
            if read.support < read::FIRST_LINEAR_SUPPORT
                || others.any(|old| {
                    let on = on(&read, old);
                    on >= 0.65 || on > 0. && old.text == read.text
                })
            {
                continue;
            }
            // Another band of a symbol already read is no second symbol: the bars around both
            // are the same.
            let whole = super::linear_duplicates::merge_output(vec![read.clone()], image);
            if whole.iter().any(|new| {
                let mut same = self.whole.iter().filter(|old| old.text == new.text);
                same.any(|old| on(new, old) > 0.)
            }) {
                continue;
            }
            self.whole.extend(whole);
            self.long.push(read);
        }
    }

    /// Read the retail symbols in the gray levels of unread boxes: in the `first` ones and, on
    /// a sheet of symbols, in the `further` ones.
    fn scan_gray(
        &mut self,
        image: Gray<'_>,
        selected: u64,
        coverage: &[Quad],
        [first, further]: [&[Proposal]; 2],
        sampler: &mut Sampler,
    ) {
        let known: Vec<Quad> = self.whole.iter().map(|read| read.polygon).collect();
        let earlier = self.long.len() + self.short.len();
        let most = if earlier == 0 {
            GRAY_MISSES
        } else {
            GRAY_MISSES_BESIDE
        };
        let mut misses = most;
        let mut long = Vec::new();
        let mut found = 0;
        for (i, proposal) in first.iter().chain(further).enumerate() {
            let quad = &proposal.polygon;
            if i >= first.len() && earlier + found < SHEET_READS || misses == 0 {
                break;
            }
            if super::formats::covered(quad, coverage)
                || self.tried.iter().any(|other| same_box(quad, other))
                || i >= first.len() && super::texture::texture_proposal(image, quad)
            {
                continue;
            }
            self.tried.push(*quad);
            let parts = beside(quad, &known, &self.others);
            let taken =
                |read: &Read| super::geometry::overlap_quads(quad, &read.polygon).1 >= TAKEN;
            if parts.is_empty() || long.iter().chain(&self.short).any(taken) {
                continue;
            }
            let reads: Vec<_> = parts
                .into_iter()
                .flat_map(|part| {
                    super::fast_linear::read_gray_retail(image, part, selected, sampler)
                })
                .collect();
            misses = if reads.is_empty() { misses - 1 } else { most };
            found += reads.len();
            for read in reads {
                let on = |old: &Quad| super::geometry::overlap_quads(old, &read.polygon).0;
                if read.format == Format::Ean13 {
                    long.push(read);
                } else if !known.iter().any(|old| on(old) >= SAME_SYMBOL)
                    && !self.short.iter().any(|old| on(&old.polygon) >= SAME_SYMBOL)
                {
                    self.short.push(read);
                }
            }
        }
        self.admit(image, long);
    }

    /// Read the retail symbols of a sheet beside those already read, and beside these in turn: many
    /// a symbol on it has no box of its own.
    fn scan_neighbours(
        &mut self,
        image: Gray<'_>,
        selected: u64,
        coverage: &[Quad],
        sampler: &mut Sampler,
    ) {
        /// Share of a place in one tried from which on it is the same.
        const TRIED: f64 = 0.65;
        let mut places = self.outlines();
        if places.len() < SHEET_READS {
            return;
        }
        // A strip of a symbol leads to strips of those beside it, which another read of these may
        // not touch: the highest places come first, and a strip counts as one as high as usual.
        let height = |q: &Quad| super::geometry::distance(q[0], q[3]);
        let mut open = places.clone();
        open.sort_by(|a, b| height(a).total_cmp(&height(b)));
        let usual = height(&open[open.len() / 2]);
        let mut tried: Vec<Quad> = Vec::new();
        let mut found = Vec::new();
        while let Some(place) = open.pop() {
            for after in [false, true] {
                let free = |q: &Quad| {
                    let grown = 0.5 * (1. - usual / height(q).max(1.)).min(0.);
                    let edge = |i: usize, j: usize| super::geometry::lerp(q[i], q[j], grown);
                    let high = [edge(0, 3), edge(1, 2), edge(2, 1), edge(3, 0)];
                    let on = |old: &Quad| super::geometry::overlap_quads(old, &high).0;
                    let free = !places.iter().any(|old| on(old) >= SAME_SYMBOL)
                        && !tried.iter().any(|old| on(old) >= TRIED)
                        && !super::formats::covered(q, coverage);
                    if free {
                        tried.push(*q);
                    }
                    free
                };
                let reads =
                    super::fast_linear::read_beside(image, place, after, free, selected, sampler);
                places.extend(reads.iter().map(|read| read.polygon));
                open.extend(reads.iter().map(|read| read.polygon));
                found.extend(reads);
            }
        }
        let (long, short): (Vec<_>, _) = found.into_iter().partition(|r| r.format == Format::Ean13);
        self.short.extend(short);
        self.admit(image, long);
    }

    /// Drop UPC-E/EAN-8 reads centred inside an EAN-13/UPC-A read: part-symbol ghosts.
    fn drop_short_ghosts(&mut self) {
        self.short.retain(|r| {
            let center = super::geometry::middle(&r.polygon);
            let mut long = self.long.iter();
            !long.any(|b| super::formats::contains_point(center, &b.polygon))
        });
    }
}

/// Boxes whose gray levels may read nothing in a frame without a read and beside other reads,
/// and the distance between the corners of two boxes on the same symbol, in box lengths.
const GRAY_MISSES: usize = 6;
const GRAY_MISSES_BESIDE: usize = 3;
const SAME_BOX: f64 = 0.06;
/// Share of the smaller of two reads that they have in common if they are of one symbol.
const SAME_SYMBOL: f64 = 0.3;

/// Whether `a` and `b` are boxes on the same symbol, whichever way round.
pub(crate) fn same_box(a: &Quad, b: &Quad) -> bool {
    let near = SAME_BOX * super::geometry::distance(a[0], a[1]);
    let close =
        |turn: usize| (0..4).all(|k| super::geometry::distance(a[k], b[(k + turn) % 4]) < near);
    close(0) || close(2)
}

/// Share of a box that a read in it takes.
const OWNED: f64 = 0.3;
/// Share of a box that a gray read takes if the box is on the same symbol: one across two
/// labels is read again.
const TAKEN: f64 = 0.6;

/// The parts of `quad` along its scan axis beside the `reads` in it that may hold another
/// symbol; the whole one without reads. A read of the `others` counts however low it is.
fn beside(quad: &Quad, reads: &[Quad], others: &[Quad]) -> Vec<Quad> {
    /// Least share of the box: UPC-E takes 0.32 of a box with an EAN-13 symbol.
    const LEAST: f64 = 0.25;
    /// Share of a read of the `others` that lies in the box, or of the box in the read, from
    /// which on it counts.
    const INSIDE: f64 = 0.6;
    let [a, b] = [1, 3].map(|k| [quad[k][0] - quad[0][0], quad[k][1] - quad[0][1]]);
    let area = a[0] * b[1] - a[1] * b[0];
    let share = |p: &[f64; 2]| ((p[0] - quad[0][0]) * b[1] - (p[1] - quad[0][1]) * b[0]) / area;
    let on = |read: &&Quad| super::geometry::overlap_quads(quad, read);
    let reads = reads.iter().filter(|read| on(read).1 >= OWNED);
    let others = others.iter().filter(|read| on(read).0 >= INSIDE);
    let mut open = vec![[0_f64, 1.]];
    for read in reads.chain(others) {
        let ends = read.iter().map(share);
        let [from, to] = ends.fold([f64::MAX, f64::MIN], |r, u| [r[0].min(u), r[1].max(u)]);
        open = open
            .into_iter()
            .flat_map(|[left, right]| [[left, right.min(from)], [left.max(to), right]])
            .filter(|part| part[1] - part[0] >= LEAST)
            .collect();
    }
    let along = |i: usize, j: usize, u: f64| super::geometry::lerp(quad[i], quad[j], u);
    open.into_iter()
        .map(|[l, r]| {
            [
                along(0, 1, l),
                along(0, 1, r),
                along(3, 2, r),
                along(3, 2, l),
            ]
        })
        .collect()
}

/// Drop the boxes on stripes, rings, random bar patterns and similar textures, which can
/// hold no symbol: retrying them costs most of the scan of such frames.
fn without_textures(mut proposals: Vec<Proposal>, image: Gray<'_>) -> Vec<Proposal> {
    proposals.retain(|p| !super::texture::texture_proposal(image, &p.polygon));
    proposals
}

#[cfg(test)]
mod tests;
