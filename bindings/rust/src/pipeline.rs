//! The retail scan of Medium: EAN-13 (with UPC-A) in the rows of the boxes of the bar-segment
//! vote, then EAN-13, EAN-8 and UPC-E in the gray levels of those that stay unread.
use super::{Effort, Error, Image, Proposal, Quad, read::Read, segment_voting};
use barcode_multiformat::fast_profile::Sampler;

/// Boxes scanned together.
const BATCH: usize = 24;

/// The boxes of a frame and what the retail scan read in them.
#[derive(Default)]
pub(crate) struct Retail {
    /// The first boxes of the vote, and its first one again, sheared to follow its bars.
    pub proposals: Vec<Proposal>,
    /// Boxes beyond the proposal limit, which are scanned on a sheet of symbols.
    pub further: Vec<Proposal>,
    /// Boxes of the finer vote over a frame with small reads, when it ran.
    pub fine: Option<Vec<Proposal>>,
    pub reads: Reads,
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
}

/// Scan `image` for the retail formats among `selected`, but not the boxes under `coverage`.
/// The scan ends early after an EAN-13 or UPC-A read if `first` is set.
pub(crate) fn scan(
    image: Image<'_>,
    selected: u64,
    first: bool,
    coverage: &[Quad],
    sampler: &mut Sampler,
) -> Result<Retail, Error> {
    let (proposals, further) = localize(image)?;
    let mut reads = Reads::default();
    let mut fine = None;
    reads.scan_rows(image, &proposals, coverage, sampler)?;
    let ends = |read: &Read| {
        super::formats::requested(read.clone(), selected).is_some()
            && !super::texture::texture_read(image, &read.polygon)
    };
    if !(first && reads.long.iter().any(ends)) {
        // A sheet of symbols read through many of its first boxes: scan its further boxes.
        if reads.long.len() >= crate::SHEET_READS {
            let boxes = without_textures(further.clone(), image);
            reads.scan_rows(image, &boxes, coverage, sampler)?;
        }
        let boxes = [&proposals, &further].map(Vec::as_slice);
        reads.scan_gray(image, selected, coverage, boxes, sampler)?;
        // Small reads in a large frame: scan the boxes of a finer vote.
        fine = segment_voting::fine_boxes(image, &reads.outlines(), &proposals, &further);
        if let Some(fine) = &fine {
            let boxes = without_textures(fine.clone(), image);
            reads.scan_rows(image, &boxes, coverage, sampler)?;
            reads.scan_gray(image, selected, coverage, [&[], fine], sampler)?;
        }
        reads.scan_neighbours(image, selected, coverage, sampler)?;
        reads.drop_short_ghosts();
    }
    Ok(Retail {
        proposals,
        further,
        fine,
        reads,
    })
}

impl Reads {
    fn outlines(&self) -> Vec<Quad> {
        let reads = self.long.iter().chain(&self.short);
        reads.map(|read| read.polygon).collect()
    }

    /// Read EAN-13 in the rows of `boxes`.
    fn scan_rows(
        &mut self,
        image: Image<'_>,
        boxes: &[Proposal],
        coverage: &[Quad],
        sampler: &mut Sampler,
    ) -> Result<(), Error> {
        let open = |p: &&Proposal| !super::formats::covered(&p.polygon, coverage);
        let boxes: Vec<_> = boxes.iter().filter(open).copied().collect();
        for batch in boxes.chunks(BATCH) {
            let (reads, _) = sampler.with_source_cache(image.view()?, |sampler| {
                super::fast_linear::recover_proposals(
                    image,
                    batch,
                    barcode_multiformat::formats::EAN13,
                    sampler,
                )
            })?;
            self.admit(image, reads);
        }
        Ok(())
    }

    /// Add the EAN-13 reads of `found` with enough rows that belong to no symbol already read.
    fn admit(&mut self, image: Image<'_>, found: Vec<Read>) {
        let mut known = super::linear_duplicates::merge_output(self.long.clone(), image);
        let on = |a: &Read, b: &Read| super::geometry::overlap_quads(&a.polygon, &b.polygon).0;
        for read in found {
            let mut others = known.iter().chain(&self.long);
            if read.support < crate::read::FIRST_LINEAR_SUPPORT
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
                let mut same = known.iter().filter(|old| old.text == new.text);
                same.any(|old| on(new, old) > 0.)
            }) {
                continue;
            }
            known.extend(whole);
            self.long.push(read);
        }
    }

    /// Read the retail symbols in the gray levels of unread boxes: in the `first` ones and, on
    /// a sheet of symbols, in the `further` ones.
    fn scan_gray(
        &mut self,
        image: Image<'_>,
        selected: u64,
        coverage: &[Quad],
        [first, further]: [&[Proposal]; 2],
        sampler: &mut Sampler,
    ) -> Result<(), Error> {
        let im = image.view()?;
        let known = super::linear_duplicates::merge_output(self.long.clone(), image);
        let known: Vec<Quad> = known.iter().map(|read| read.polygon).collect();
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
            if i >= first.len() && earlier + found < crate::SHEET_READS || misses == 0 {
                break;
            }
            if super::formats::covered(quad, coverage)
                || self.tried.iter().any(|other| same_box(quad, other))
                || i >= first.len() && super::texture::texture_proposal(image, quad)
            {
                continue;
            }
            self.tried.push(*quad);
            let parts = beside(quad, &known);
            if parts.is_empty() {
                continue;
            }
            let reads: Vec<_> = parts
                .into_iter()
                .flat_map(|part| super::fast_linear::read_gray_retail(im, part, selected, sampler))
                .collect();
            misses = if reads.is_empty() { misses - 1 } else { most };
            found += reads.len();
            for read in reads {
                let on = |old: &Quad| super::geometry::overlap_quads(old, &read.polygon).0;
                if read.format == "EAN13" {
                    long.push(read);
                } else if !known.iter().any(|old| on(old) >= SAME_SYMBOL)
                    && !self.short.iter().any(|old| on(&old.polygon) >= SAME_SYMBOL)
                {
                    self.short.push(read);
                }
            }
        }
        self.admit(image, long);
        Ok(())
    }

    /// Read the retail symbols of a sheet beside those already read, and beside these in turn: many
    /// a symbol on it has no box of its own.
    fn scan_neighbours(
        &mut self,
        image: Image<'_>,
        selected: u64,
        coverage: &[Quad],
        sampler: &mut Sampler,
    ) -> Result<(), Error> {
        /// Share of a place in one tried from which on it is the same.
        const TRIED: f64 = 0.65;
        let im = image.view()?;
        let mut places = self.outlines();
        if places.len() < crate::SHEET_READS {
            return Ok(());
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
                    super::fast_linear::read_beside(im, place, after, free, selected, sampler);
                places.extend(reads.iter().map(|read| read.polygon));
                open.extend(reads.iter().map(|read| read.polygon));
                found.extend(reads);
            }
        }
        let (long, short): (Vec<_>, _) = found.into_iter().partition(|r| r.format == "EAN13");
        self.short.extend(short);
        self.admit(image, long);
        Ok(())
    }

    /// Drop UPC-E/EAN-8 reads centred inside an EAN-13/UPC-A read: part-symbol ghosts.
    fn drop_short_ghosts(&mut self) {
        self.short.retain(|r| {
            let center = [0, 1].map(|k| r.polygon.iter().map(|p| p[k]).sum::<f64>() / 4.);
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

/// The parts of `quad` along its scan axis beside the `reads` in it that may hold another
/// symbol; the whole one without reads.
fn beside(quad: &Quad, reads: &[Quad]) -> Vec<Quad> {
    /// Least share of the box: UPC-E takes 0.32 of a box with an EAN-13 symbol.
    const LEAST: f64 = 0.25;
    let [a, b] = [1, 3].map(|k| [quad[k][0] - quad[0][0], quad[k][1] - quad[0][1]]);
    let area = a[0] * b[1] - a[1] * b[0];
    let share = |p: &[f64; 2]| ((p[0] - quad[0][0]) * b[1] - (p[1] - quad[0][1]) * b[0]) / area;
    let mut open = vec![[0_f64, 1.]];
    for read in reads {
        if super::geometry::overlap_quads(quad, read).1 < OWNED {
            continue;
        }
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
fn without_textures(mut proposals: Vec<Proposal>, image: Image<'_>) -> Vec<Proposal> {
    proposals.retain(|p| !super::texture::texture_proposal(image, &p.polygon));
    proposals
}

/// The boxes of the bar-segment vote, one for each symbol, with the first one again sheared to
/// follow its bars, and those beyond the proposal limit.
fn localize(image: Image<'_>) -> Result<(Vec<Proposal>, Vec<Proposal>), Error> {
    let voted = segment_voting::localize(image, Effort::Medium);
    let mut proposals = without_textures(voted.proposals, image);
    let im = image.view()?;
    let sheared = proposals
        .first()
        .and_then(|p| barcode_multiformat::shear::refine(im, p.polygon));
    proposals.extend(sheared);
    Ok((proposals, voted.more))
}

#[cfg(test)]
mod tests;
