use super::{
    Error, Image, ImageView, Proposal, Quad, Result, ScanOptions, Scanner, segment_voting,
};
use barcode_research_core::frame::Barcode;
use barcode_research_core::multi_scan::Policy;

mod retry_mask;
mod source_evidence;
pub(crate) use source_evidence::strong_invalid_rival;

struct Localization {
    proposals: Vec<Proposal>,
    omitted: usize,
    work_limited: bool,
    /// Segment-voting boxes beyond the proposal limit; on a sheet of symbols, those that
    /// are no texture are scanned.
    sheet: Vec<Proposal>,
}

/// Further boxes scanned together.
const SHEET_BATCH: usize = 24;

/// Per-scan decisions, never stored on Scanner.
#[derive(Clone, Copy)]
pub(crate) struct ScanContext {
    pub options: ScanOptions,
    pub consolidate: bool,
    /// The selected formats. Medium's profile retries read only EAN-13 and UPC-A, so a
    /// selection without them skips those.
    pub selected: u64,
}

impl ScanContext {
    /// Whether EAN-13 or UPC-A is selected.
    fn primary_selected(self) -> bool {
        self.selected & crate::formats::PRIMARY_RETAIL != 0
    }
}

pub(super) fn scan(
    scanner: &mut Scanner,
    image: Image<'_>,
    context: ScanContext,
    coverage: &[Quad],
) -> std::result::Result<Result, Error> {
    let ScanContext {
        options,
        consolidate,
        ..
    } = context;
    let im = checked_image(image)?;
    let localization = localize(im, image);
    let candidates: Vec<_> = localization.proposals.iter().map(|p| p.polygon).collect();
    let policy = scan_policy(image, &localization.proposals, coverage);

    let mut scan = scanner.regions.scan(im, &candidates, policy)?;
    if options.stop_after_first
        && scan.frame.barcodes.iter().any(|b| {
            let detection = &b.detection;
            let requested = context.selected & barcode_multiformat::formats::EAN13 != 0
                || (context.selected & barcode_multiformat::formats::UPCA != 0
                    && detection.digits[0] == 0);
            requested
                && detection.support >= crate::read::FIRST_LINEAR_SUPPORT
                && !super::texture::texture_read(image, &detection.polygon)
        })
    {
        finish_primary(&mut scan, image, consolidate);
        return Ok(Result {
            proposals: localization.proposals,
            further_proposals: localization.sheet,
            fine_proposals: None,
            localization_omitted: localization.omitted,
            localization_work_limited: localization.work_limited,
            scan,
            options,
            gray: super::GrayRetail::default(),
        });
    }
    // A sheet of symbols read through many of its first boxes: scan its further boxes.
    if scan.frame.barcodes.len() >= crate::SHEET_READS {
        scan_extra_boxes(scanner, image, &localization.sheet, policy, &mut scan)?;
    }
    if context.primary_selected() {
        recover_primary_proposals(
            image,
            &localization.proposals,
            &mut scan,
            &mut scanner.fast_profiles,
        )?;
    }
    let mut gray = super::GrayRetail::default();
    recover_gray_retail(
        image,
        context.selected,
        coverage,
        [&localization.proposals, &localization.sheet],
        &mut scan,
        &mut gray,
        &mut scanner.fast_profiles,
    )?;
    // Small reads in a large frame: scan the boxes of a finer vote.
    let fine_proposals = {
        let reads: Vec<Quad> = scan
            .frame
            .barcodes
            .iter()
            .map(|b| b.detection.polygon)
            .chain(gray.short.iter().map(|r| r.polygon))
            .collect();
        segment_voting::fine_boxes(image, &reads, &localization.proposals, &localization.sheet)
    };
    if let Some(fine) = &fine_proposals {
        scan_extra_boxes(scanner, image, fine, policy, &mut scan)?;
        recover_gray_retail(
            image,
            context.selected,
            coverage,
            [&[], fine],
            &mut scan,
            &mut gray,
            &mut scanner.fast_profiles,
        )?;
    }
    read_neighbours(
        image,
        context.selected,
        coverage,
        &mut scan,
        &mut gray.short,
        &mut scanner.fast_profiles,
    )?;
    drop_short_ghosts(&scan, &mut gray.short);
    finish_primary(&mut scan, image, consolidate);
    Ok(Result {
        proposals: localization.proposals,
        further_proposals: localization.sheet,
        fine_proposals,
        localization_omitted: localization.omitted,
        localization_work_limited: localization.work_limited,
        scan,
        options,
        gray,
    })
}

fn protected_primary(image: Image<'_>, reads: &[Barcode]) -> Vec<Barcode> {
    let mut protected = reads
        .iter()
        .map(|b| Barcode {
            detection: b.detection.clone(),
            candidate_indices: b.candidate_indices.clone(),
        })
        .collect::<Vec<_>>();
    super::linear_duplicates::merge_primary(&mut protected, image);
    protected
}

fn admit_primary_reads(
    image: Image<'_>,
    scan: &mut super::ScanResult,
    mut protected: Vec<Barcode>,
    reads: impl IntoIterator<Item = super::read::Read>,
) -> std::result::Result<(), Error> {
    for r in reads {
        if r.support < 3
            || protected
                .iter()
                .chain(&scan.frame.barcodes)
                .any(|b| super::geometry::overlap_quads(&r.polygon, &b.detection.polygon).0 >= 0.65)
        {
            continue;
        }
        let bytes = r.text.as_bytes();
        if bytes.len() == 13 && bytes.iter().all(u8::is_ascii_digit) {
            let digits = std::array::from_fn(|i| bytes[i] - b'0');
            // A new same-value read intersecting existing ownership is not an
            // independently established instance. Preserve the existing read;
            // separated physical copies remain eligible for recovery.
            if protected.iter().chain(&scan.frame.barcodes).any(|b| {
                b.detection.digits == digits
                    && super::geometry::overlap_quads(&r.polygon, &b.detection.polygon).0 > 0.
            }) {
                continue;
            }
            let barcode = Barcode {
                detection: barcode_research_core::candidate_scanner::Detection {
                    digits,
                    polygon: r.polygon,
                    support: usize::try_from(r.support).map_err(|_| Error::Parameters)?,
                    axis: r.axis.unwrap_or(0),
                },
                candidate_indices: Vec::new(),
            };
            // These are optional hypotheses, not existing frame ownership. A
            // second same-value band needs a separated measured extent before
            // it can be admitted as another physical symbol. Keep original
            // frame reads and their geometry untouched.
            let owners = protected_primary(image, std::slice::from_ref(&barcode));
            if owners.iter().any(|new| {
                protected.iter().any(|old| {
                    old.detection.digits == new.detection.digits
                        && super::geometry::overlap_quads(
                            &new.detection.polygon,
                            &old.detection.polygon,
                        )
                        .0 > 0.
                })
            }) {
                continue;
            }
            protected.extend(owners);
            scan.frame.barcodes.push(barcode);
        }
    }
    Ok(())
}

/// Whether a box that read nothing shows signs of a retail symbol.
fn recovery_evidence(
    proposal: &Proposal,
    candidate: Option<&barcode_research_core::candidate_scanner::Candidate>,
) -> bool {
    candidate.is_some_and(|c| {
        (c.work.guard_pass > 0
            || (c.work.invalid_visual_seen == 0
                && c.work.invalid_veto_reads == 0
                && (proposal.score >= 0.95 || c.work.forward_blur_windows >= 4)))
            && c.detections.is_empty()
    })
}

/// Whether a box is mostly covered by a read: its bars are no unresolved EAN-13/UPC-A.
fn owned_box(p: &Proposal, protected: &[Barcode]) -> bool {
    protected
        .iter()
        .any(|b| super::geometry::overlap_quads(&p.polygon, &b.detection.polygon).1 >= OWNED)
}
/// Share of a box that a read in it takes.
const OWNED: f64 = 0.3;

/// The parts of `quad` along its scan axis beside the `reads` in it that may hold another
/// symbol; the whole one without reads.
fn beside(quad: &Quad, reads: &[Barcode]) -> Vec<Quad> {
    /// Least share of the box: UPC-E takes 0.32 of a box with an EAN-13 symbol.
    const LEAST: f64 = 0.25;
    let [a, b] = [1, 3].map(|k| [quad[k][0] - quad[0][0], quad[k][1] - quad[0][1]]);
    let area = a[0] * b[1] - a[1] * b[0];
    let share = |p: &[f64; 2]| ((p[0] - quad[0][0]) * b[1] - (p[1] - quad[0][1]) * b[0]) / area;
    let mut open = vec![[0_f64, 1.]];
    for read in reads {
        if super::geometry::overlap_quads(quad, &read.detection.polygon).1 < OWNED {
            continue;
        }
        let ends = read.detection.polygon.iter().map(share);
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

/// Retry the two unread boxes with the most guard bars, their reads confirmed by several
/// rows.
fn recover_primary_proposals(
    image: Image<'_>,
    proposals: &[Proposal],
    scan: &mut super::ScanResult,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> std::result::Result<(), Error> {
    let protected = protected_primary(image, &scan.frame.barcodes);
    let mut unresolved: Vec<_> = proposals
        .iter()
        .enumerate()
        .filter(|(i, p)| {
            recovery_evidence(p, scan.frame.candidates.get(*i)) && !owned_box(p, &protected)
        })
        .collect();
    unresolved.sort_by_key(|(i, _)| std::cmp::Reverse(scan.frame.candidates[*i].work.guard_pass));
    let proposals: Vec<_> = unresolved.into_iter().take(2).map(|(_, p)| *p).collect();
    let (extra, _) = sampler.with_source_cache(checked_image(image)?, |sampler| {
        super::fast_linear::recover_proposals(image, &proposals, 1, sampler)
    })?;
    admit_primary_reads(image, scan, protected, extra)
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

/// Read the retail symbols in unread boxes from their gray levels, EAN-8 and UPC-E into
/// `short`: in the `first` boxes and, on a sheet of symbols, in the `further` ones.
fn recover_gray_retail(
    image: Image<'_>,
    selected: u64,
    coverage: &[Quad],
    [first, further]: [&[Proposal]; 2],
    scan: &mut super::ScanResult,
    super::GrayRetail { short, tried }: &mut super::GrayRetail,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> std::result::Result<(), Error> {
    let im = checked_image(image)?;
    let protected = protected_primary(image, &scan.frame.barcodes);
    let earlier = scan.frame.barcodes.len() + short.len();
    let most = if earlier == 0 {
        GRAY_MISSES
    } else {
        GRAY_MISSES_BESIDE
    };
    let mut misses = most;
    let mut primary = Vec::new();
    let mut found = 0;
    for (i, proposal) in first.iter().chain(further).enumerate() {
        let quad = &proposal.polygon;
        if i >= first.len() && earlier + found < crate::SHEET_READS || misses == 0 {
            break;
        }
        if super::formats::covered(quad, coverage)
            || tried.iter().any(|other| same_box(quad, other))
            || i >= first.len() && super::texture::texture_proposal(image, quad)
        {
            continue;
        }
        tried.push(*quad);
        let parts = beside(quad, &protected);
        if parts.is_empty() {
            continue;
        }
        let reads: Vec<_> = parts
            .into_iter()
            .flat_map(|part| super::fast_linear::read_gray_retail(im, part, selected, sampler))
            .collect();
        if reads.is_empty() {
            misses -= 1;
        } else {
            misses = most;
        }
        found += reads.len();
        for read in reads {
            if read.format == "EAN13" {
                primary.push(read);
            } else if !short
                .iter()
                .map(|r| &r.polygon)
                .chain(protected.iter().map(|b| &b.detection.polygon))
                .any(|old| super::geometry::overlap_quads(old, &read.polygon).0 >= SAME_SYMBOL)
            {
                short.push(read);
            }
        }
    }
    admit_primary_reads(image, scan, protected, primary)
}

/// Read the retail symbols of a sheet beside those already read, and beside these in turn: many
/// a symbol on it has no box of its own.
fn read_neighbours(
    image: Image<'_>,
    selected: u64,
    coverage: &[Quad],
    scan: &mut super::ScanResult,
    short: &mut Vec<super::read::Read>,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> std::result::Result<(), Error> {
    /// Share of a place in one tried from which on it is the same.
    const TRIED: f64 = 0.65;
    let im = checked_image(image)?;
    let primary = scan.frame.barcodes.iter().map(|b| b.detection.polygon);
    let mut places: Vec<Quad> = primary
        .chain(short.iter().map(|read| read.polygon))
        .collect();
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
            let reads = super::fast_linear::read_beside(im, place, after, free, selected, sampler);
            places.extend(reads.iter().map(|read| read.polygon));
            open.extend(reads.iter().map(|read| read.polygon));
            found.extend(reads);
        }
    }
    let (primary, others): (Vec<_>, _) = found.into_iter().partition(|r| r.format == "EAN13");
    short.extend(others);
    let protected = protected_primary(image, &scan.frame.barcodes);
    admit_primary_reads(image, scan, protected, primary)
}

/// Drop the boxes on stripes, rings, random bar patterns and similar textures, which can
/// hold no symbol: retrying them costs most of the scan of such frames.
fn without_textures(mut proposals: Vec<Proposal>, image: Image<'_>) -> Vec<Proposal> {
    proposals.retain(|p| !super::texture::texture_proposal(image, &p.polygon));
    proposals
}

/// Medium localizes by bar-segment voting: one box per symbol. It also tries the first
/// box sheared to follow its bars, which needs no texture test.
fn localize(im: ImageView<'_>, image: Image<'_>) -> Localization {
    let voted = segment_voting::localize(image);
    let mut proposals = without_textures(voted.proposals, image);
    let omitted = proposals.len().saturating_sub(1);
    let sheared = proposals
        .first()
        .and_then(|p| barcode_research_core::shear::refine(im, p.polygon));
    proposals.extend(sheared);
    Localization {
        proposals,
        omitted,
        work_limited: omitted > 0,
        sheet: voted.more,
    }
}

fn scan_policy(image: Image<'_>, proposals: &[Proposal], coverage: &[Quad]) -> Policy {
    let retry_mask = retry_mask::retry_mask(image, proposals);
    Policy {
        candidate_retry_mask: super::formats::uncovered_mask(proposals, coverage, retry_mask),
        transition_cleanup: true,
        source_identity: true,
        interior_normalization: true,
        guard_bias: true,
        ..Policy::default()
    }
}

/// Scan the boxes of `proposals` that are not on textures after the first candidates,
/// without per-box retries, and append the results to `scan`.
fn scan_extra_boxes(
    scanner: &mut Scanner,
    image: Image<'_>,
    proposals: &[Proposal],
    policy: Policy,
    scan: &mut super::ScanResult,
) -> std::result::Result<(), Error> {
    let im = checked_image(image)?;
    let policy = Policy {
        candidate_retry_mask: 0,
        ..policy
    };
    let boxes: Vec<Quad> = proposals
        .iter()
        .map(|p| p.polygon)
        .filter(|q| !super::texture::texture_proposal(image, q))
        .collect();
    for batch in boxes.chunks(SHEET_BATCH) {
        let index = scan.frame.candidates.len();
        let extra = scanner.regions.scan(im, batch, policy)?;
        for mut candidate in extra.frame.candidates {
            candidate.index += index;
            scan.frame.candidates.push(candidate);
        }
        for mut barcode in extra.frame.barcodes {
            for i in &mut barcode.candidate_indices {
                *i += index;
            }
            scan.frame.barcodes.push(barcode);
        }
        for mut error in extra.errors {
            error.candidate_index += index;
            scan.errors.push(error);
        }
        scan.frame.unfinished |= extra.frame.unfinished;
    }
    Ok(())
}

pub(crate) fn checked_image(image: Image<'_>) -> std::result::Result<ImageView<'_>, Error> {
    if image.width < 3 || image.height < 3 {
        return Err(Error::Parameters);
    }
    ImageView::new(
        image.data,
        image.width,
        image.height,
        image.channels,
        image.stride,
    )
}

fn finish_primary(scan: &mut super::ScanResult, image: Image<'_>, consolidate: bool) {
    if consolidate {
        super::linear_duplicates::merge_primary(&mut scan.frame.barcodes, image);
    }
}

/// Drop UPC-E/EAN-8 reads centred inside an EAN-13/UPC-A read: part-symbol ghosts.
fn drop_short_ghosts(scan: &super::ScanResult, short: &mut Vec<super::read::Read>) {
    short.retain(|r| {
        let center = [0, 1].map(|k| r.polygon.iter().map(|p| p[k]).sum::<f64>() / 4.);
        let mut long = scan.frame.barcodes.iter();
        !long.any(|b| super::formats::contains_point(center, &b.detection.polygon))
    });
}

#[cfg(test)]
mod recovery_tests;
