#[cfg(not(feature = "low"))]
use super::fast_linear::SourceProfile;
use super::{Error, Image, ImageView, Proposal, Quad, Result, ScanOptions, Scanner};
use barcode_research_core::{frame::Barcode, multi_scan::Policy};

pub(crate) mod segment_voting;
#[cfg(not(feature = "low"))]
mod source_evidence;
#[cfg(not(feature = "low"))]
pub(crate) use source_evidence::strong_invalid_rival;
#[cfg(not(feature = "low"))]
use source_evidence::{recovered_ean_source_agreement, source_contradiction};

struct Localization {
    proposals: Vec<Proposal>,
    omitted: usize,
    work_limited: bool,
    /// Segment-voting boxes beyond the proposal limit; on a sheet of symbols, those that
    /// are no texture are scanned.
    #[cfg(not(feature = "low"))]
    sheet: Vec<Proposal>,
}

/// Further boxes scanned together.
#[cfg(not(feature = "low"))]
const SHEET_BATCH: usize = 24;

/// Per-scan decisions, never stored on Scanner.
#[derive(Clone, Copy)]
pub(crate) struct ScanContext {
    pub options: ScanOptions,
    pub consolidate: bool,
    pub shared_retail: bool,
    /// The selected formats. Medium's profile retries read only EAN-13 and UPC-A, so a
    /// selection without them skips those.
    #[cfg(not(feature = "low"))]
    pub selected: u64,
}

impl ScanContext {
    /// Whether EAN-13 or UPC-A is selected.
    #[cfg(not(feature = "low"))]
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
    #[cfg(feature = "low")]
    let _ = coverage;
    checked_image(image)?;
    if context.shared_retail && image.channels == 1 {
        let mut packed = std::mem::take(&mut scanner.retail_rgba);
        retail_pixels(image, &mut packed);
        let result = scan_prepared(
            scanner,
            Image {
                data: &packed,
                width: image.width,
                height: image.height,
                channels: 4,
                stride: image.width * 4,
            },
            context,
            coverage,
        );
        scanner.retail_rgba = packed;
        return result;
    }
    scan_prepared(scanner, image, context, coverage)
}

#[expect(
    clippy::too_many_lines,
    reason = "Keep the ordered scan stages together."
)]
fn scan_prepared(
    scanner: &mut Scanner,
    image: Image<'_>,
    context: ScanContext,
    coverage: &[Quad],
) -> std::result::Result<Result, Error> {
    let ScanContext {
        options,
        consolidate,
        shared_retail,
        ..
    } = context;
    let im = checked_image(image)?;
    #[cfg(feature = "low")]
    let localization = localize(scanner.localizer.detect(im)?, image);
    #[cfg(not(feature = "low"))]
    let localization = localize(im, image);
    let mut candidates: Vec<_> = localization.proposals.iter().map(|p| p.polygon).collect();
    // Low also scans the whole frame as one box.
    let search_window = if cfg!(feature = "low") {
        Some(frame_box(image)?)
    } else {
        None
    };
    candidates.extend(search_window);
    let policy = scan_policy(image, &localization.proposals, coverage, options);

    #[cfg(not(feature = "low"))]
    scanner
        .regions
        .retail_configure(if shared_retail { 15 } else { 1 })?;
    #[cfg(feature = "low")]
    let _ = shared_retail;
    let mut scan = scanner.regions.scan(im, &candidates, policy)?;
    #[cfg(not(feature = "low"))]
    let mut retail = finish_retail(&mut scan, &mut scanner.regions, im);
    #[cfg(not(feature = "low"))]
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
        drop_short_ghosts(&scan, &mut retail);
        merge_cross_list_duplicates(&scan, &mut retail);
        finish_primary(&mut scan, image, consolidate, options.multiple);
        return Ok(Result {
            proposals: localization.proposals,
            further_proposals: localization.sheet,
            #[cfg(not(feature = "low"))]
            fine_proposals: None,
            localization_omitted: localization.omitted,
            localization_work_limited: localization.work_limited,
            search_window,
            scan,
            options,
            recovery: None,
            retail,
        });
    }
    // A sheet of symbols read through many of its first boxes: scan its further boxes.
    #[cfg(not(feature = "low"))]
    if scan.frame.barcodes.len() + retail.len() >= crate::SHEET_READS {
        let sheet: Vec<Quad> = localization
            .sheet
            .iter()
            .map(|p| p.polygon)
            .filter(|q| !super::texture::texture_proposal(image, q))
            .collect();
        for batch in sheet.chunks(SHEET_BATCH) {
            retail.extend(scan_extra_boxes(
                scanner,
                im,
                batch,
                policy,
                shared_retail,
                &mut scan,
            )?);
        }
    }
    #[cfg(feature = "low")]
    let mut retail = Vec::new();
    #[cfg(not(feature = "low"))]
    let recovery = recover(
        scanner,
        image,
        &mut scan,
        coverage,
        options,
        shared_retail,
        &retail,
    )?;
    #[cfg(feature = "low")]
    let recovery: Option<super::read::Recovery> = None;
    if let Some(recovery) = &recovery {
        retail.extend(recovery.retail.iter().cloned());
    }

    #[cfg(not(feature = "low"))]
    if context.primary_selected() {
        let short: Vec<Quad> = retail.iter().map(|r| r.polygon).collect();
        recover_primary_proposals(
            image,
            &localization.proposals,
            &short,
            &mut scan,
            &mut scanner.fast_profiles,
        )?;
    }
    #[cfg(not(feature = "low"))]
    retail.extend(recover_gray_retail(
        image,
        context.selected,
        coverage,
        &localization.proposals,
        &retail,
        &mut scan,
        &mut scanner.fast_profiles,
    )?);
    // Small reads in a large frame: scan the boxes of a finer vote. Before detail recovery,
    // their candidates would take its seeds from symbols of the first boxes.
    #[cfg(not(feature = "low"))]
    let fine_proposals = {
        let reads: Vec<Quad> = scan
            .frame
            .barcodes
            .iter()
            .map(|b| b.detection.polygon)
            .chain(retail.iter().map(|r| r.polygon))
            .collect();
        segment_voting::fine_boxes(image, &reads, &localization.proposals, &localization.sheet)
    };
    #[cfg(not(feature = "low"))]
    if let Some(boxes) = &fine_proposals {
        let boxes: Vec<Quad> = boxes
            .iter()
            .map(|p| p.polygon)
            .filter(|q| !super::texture::texture_proposal(image, q))
            .collect();
        for batch in boxes.chunks(SHEET_BATCH) {
            retail.extend(scan_extra_boxes(
                scanner,
                im,
                batch,
                policy,
                shared_retail,
                &mut scan,
            )?);
        }
    }
    #[cfg(not(feature = "low"))]
    drop_short_ghosts(&scan, &mut retail);
    #[cfg(not(feature = "low"))]
    merge_cross_list_duplicates(&scan, &mut retail);
    finish_primary(&mut scan, image, consolidate, options.multiple);
    Ok(Result {
        proposals: localization.proposals,
        #[cfg(not(feature = "low"))]
        further_proposals: localization.sheet,
        #[cfg(not(feature = "low"))]
        fine_proposals,
        localization_omitted: localization.omitted,
        localization_work_limited: localization.work_limited,
        search_window,
        scan,
        options,
        recovery,
        retail,
    })
}

#[cfg(not(feature = "low"))]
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

#[cfg(not(feature = "low"))]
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

/// Unresolved primary proposals tried with the wide high-pass profile hypothesis.
#[cfg(not(feature = "low"))]
const HIGHPASS_PROPOSALS: usize = 8;

/// Decode up to eight unresolved EAN-13/UPC-A proposals from wide high-pass
/// profiles (blurred or unevenly lit photographs). Restored reads need
/// payload agreement with unmodified source rows, or five supporting rows, and
/// must not be contradicted by the source.
#[cfg(not(feature = "low"))]
fn recover_highpass_proposals(
    image: Image<'_>,
    proposals: &[Proposal],
    scan: &super::ScanResult,
    protected: &[Barcode],
    short: &[Quad],
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> std::result::Result<Vec<super::read::Read>, Error> {
    let selected: Vec<_> = proposals
        .iter()
        .enumerate()
        .filter(|(i, p)| {
            scan.frame
                .candidates
                .get(*i)
                .is_some_and(|c| c.detections.is_empty())
                && !owned_box(p, protected, short)
        })
        .map(|(_, p)| *p)
        .take(HIGHPASS_PROPOSALS)
        .collect();
    let (reads, _) = super::fast_linear::recover_proposals_as(
        image,
        &selected,
        1,
        sampler,
        SourceProfile::Highpass(1.5),
    )?;
    let mut accepted = Vec::new();
    for r in reads {
        let bytes = r.text.as_bytes();
        if bytes.len() != 13 || !bytes.iter().all(u8::is_ascii_digit) {
            continue;
        }
        let digits = std::array::from_fn(|i| bytes[i] - b'0');
        if (r.support >= 5 || recovered_ean_source_agreement(image, r.polygon, &digits))
            && !source_contradiction(image, r.polygon, digits, sampler)?
        {
            accepted.push(r);
        }
    }
    Ok(accepted)
}

/// Whether a box that read nothing shows signs of a retail symbol.
#[cfg(not(feature = "low"))]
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

/// Retry bounded unresolved source proposals with independent row confirmation.
/// Protect reconciled original ownership before adding a new physical read.
#[cfg(not(feature = "low"))]
fn recover_primary_proposals(
    image: Image<'_>,
    proposals: &[Proposal],
    short: &[Quad],
    scan: &mut super::ScanResult,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> std::result::Result<(), Error> {
    sampler.with_source_cache(checked_image(image)?, |sampler| {
        recover_primary_profiles(image, proposals, short, scan, sampler)
    })
}

/// Whether a box is mostly covered by a read: its bars are no unresolved EAN-13/UPC-A.
#[cfg(not(feature = "low"))]
fn owned_box(p: &Proposal, protected: &[Barcode], short: &[Quad]) -> bool {
    protected
        .iter()
        .map(|b| &b.detection.polygon)
        .chain(short)
        .any(|q| super::geometry::overlap_quads(&p.polygon, q).1 >= 0.3)
}

/// `short` holds the frame's EAN-8 and UPC-E reads, whose boxes are not retried.
#[cfg(not(feature = "low"))]
fn recover_primary_profiles(
    image: Image<'_>,
    proposals: &[Proposal],
    short: &[Quad],
    scan: &mut super::ScanResult,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> std::result::Result<(), Error> {
    let protected = protected_primary(image, &scan.frame.barcodes);
    let all_proposals = proposals;
    let mut unresolved: Vec<_> = proposals
        .iter()
        .enumerate()
        .filter(|(i, p)| {
            recovery_evidence(p, scan.frame.candidates.get(*i)) && !owned_box(p, &protected, short)
        })
        .collect();
    unresolved.sort_by_key(|(i, _)| std::cmp::Reverse(scan.frame.candidates[*i].work.guard_pass));
    let proposals: Vec<_> = unresolved.into_iter().take(2).map(|(_, p)| *p).collect();
    let (extra, _) = super::fast_linear::recover_proposals(image, &proposals, 1, sampler)?;
    let (restored, _) = super::fast_linear::recover_proposals_as(
        image,
        &proposals,
        1,
        sampler,
        SourceProfile::Gray(1.0),
    )?;
    let highpass =
        recover_highpass_proposals(image, all_proposals, scan, &protected, short, sampler)?;
    admit_primary_reads(
        image,
        scan,
        protected,
        extra.into_iter().chain(restored).chain(highpass),
    )
}

/// Unread boxes read from their gray levels, and the distance between the corners of
/// two boxes on the same symbol, in box lengths.
#[cfg(not(feature = "low"))]
const GRAY_BOXES: usize = 6;
#[cfg(not(feature = "low"))]
const SAME_BOX: f64 = 0.06;

/// Read the retail symbols in the first unread boxes from their gray levels, next to
/// other reads only in boxes with signs of a retail symbol. `short` holds the frame's
/// EAN-8 and UPC-E reads; returns the new ones.
#[cfg(not(feature = "low"))]
fn recover_gray_retail(
    image: Image<'_>,
    selected: u64,
    coverage: &[Quad],
    proposals: &[Proposal],
    short: &[super::read::Read],
    scan: &mut super::ScanResult,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> std::result::Result<Vec<super::read::Read>, Error> {
    let im = checked_image(image)?;
    let protected = protected_primary(image, &scan.frame.barcodes);
    let short: Vec<Quad> = short.iter().map(|r| r.polygon).collect();
    let blank = protected.is_empty() && short.is_empty();
    let uncovered = super::formats::uncovered_mask(proposals, coverage, u64::MAX);
    let same = |a: &Quad, b: &Quad| {
        let distance = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]);
        let near = SAME_BOX * distance(a[0], a[1]);
        [0, 2]
            .iter()
            .any(|turn| (0..4).all(|k| distance(a[k], b[(k + turn) % 4]) < near))
    };
    let mut tried: Vec<Quad> = Vec::new();
    let mut reads = Vec::new();
    for (i, proposal) in proposals.iter().enumerate() {
        if uncovered >> i & 1 == 0
            || !(blank
                || recovery_evidence(proposal, scan.frame.candidates.get(i))
                    && !owned_box(proposal, &protected, &short))
            || tried.iter().any(|other| same(&proposal.polygon, other))
        {
            continue;
        }
        reads.extend(super::fast_linear::read_gray_retail(
            im,
            proposal.polygon,
            selected,
            sampler,
        ));
        tried.push(proposal.polygon);
        if tried.len() == GRAY_BOXES {
            break;
        }
    }
    let (primary, short) = reads.into_iter().partition(|read| read.format == "EAN13");
    admit_primary_reads(image, scan, protected, primary)?;
    Ok(short)
}

/// Drop the boxes on stripes, rings, random bar patterns and similar textures, which can
/// hold no symbol: retrying them costs most of the scan of such frames.
fn without_textures(mut proposals: Vec<Proposal>, image: Image<'_>) -> Vec<Proposal> {
    proposals.retain(|p| !super::texture::texture_proposal(image, &p.polygon));
    proposals
}

#[cfg(feature = "low")]
fn localize(found: barcode_research_core::stripes::Result, image: Image<'_>) -> Localization {
    let proposals = without_textures(found.proposals, image);
    Localization {
        omitted: found.omitted + proposals.len(),
        work_limited: found.limited || !proposals.is_empty(),
        proposals,
    }
}

/// Medium localizes by bar-segment voting: one box per symbol. It also tries the first
/// box sheared to follow its bars, which needs no texture test.
#[cfg(not(feature = "low"))]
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

/// The whole frame as a box.
fn frame_box(image: Image<'_>) -> std::result::Result<Quad, Error> {
    let right = f64::from(u32::try_from(image.width - 1).map_err(|_| Error::Parameters)?);
    let bottom = f64::from(u32::try_from(image.height - 1).map_err(|_| Error::Parameters)?);
    Ok([[0., 0.], [right, 0.], [right, bottom], [0., bottom]])
}

fn scan_policy(
    image: Image<'_>,
    proposals: &[Proposal],
    coverage: &[Quad],
    options: ScanOptions,
) -> Policy {
    #[cfg(feature = "low")]
    let _ = (image, proposals, coverage);
    #[cfg(not(feature = "low"))]
    let (retry_mask, low_resolution_mask) = super::detail::retry_masks(image, proposals);
    Policy {
        complete: options.finish_candidates,
        #[cfg(not(feature = "low"))]
        candidate_retry_mask: super::formats::uncovered_mask(proposals, coverage, retry_mask),
        #[cfg(not(feature = "low"))]
        low_resolution_mask: super::formats::uncovered_mask(
            proposals,
            coverage,
            low_resolution_mask,
        ),
        transition_cleanup: true,
        source_identity: true,
        interior_normalization: true,
        guard_bias: true,
        ..Policy::default()
    }
}

/// Scan `boxes` after the first candidates, without per-box retries, and append the
/// results to `scan`.
#[cfg(not(feature = "low"))]
fn scan_extra_boxes(
    scanner: &mut Scanner,
    im: ImageView<'_>,
    boxes: &[Quad],
    policy: Policy,
    shared_retail: bool,
    scan: &mut super::ScanResult,
) -> std::result::Result<Vec<super::read::Read>, Error> {
    let index = scan.frame.candidates.len();
    let policy = Policy {
        candidate_retry_mask: 0,
        low_resolution_mask: 0,
        ..policy
    };
    scanner
        .regions
        .retail_configure(if shared_retail { 15 } else { 1 })?;
    let mut extra = scanner.regions.scan(im, boxes, policy)?;
    let retail = finish_retail(&mut extra, &mut scanner.regions, im);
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
    Ok(retail)
}

#[cfg(not(feature = "low"))]
fn finish_retail(
    scan: &mut super::ScanResult,
    regions: &mut super::RegionScanner,
    im: ImageView<'_>,
) -> Vec<super::read::Read> {
    let Some(retail) = regions.retail_finish_typed(im, &scan.frame, false) else {
        return Vec::new();
    };
    scan.frame.unfinished |= retail.unfinished;
    retail
        .detections
        .into_iter()
        .map(|d| super::read::Read::retail(d.digits, d.polygon, d.support))
        .collect()
}

#[cfg(not(feature = "low"))]
fn recover(
    scanner: &mut Scanner,
    image: Image<'_>,
    scan: &mut super::ScanResult,
    coverage: &[Quad],
    options: ScanOptions,
    shared_retail: bool,
    retail: &[super::read::Read],
) -> std::result::Result<Option<super::read::Recovery>, Error> {
    let result = super::detail::recover(
        image,
        &mut scan.frame.barcodes,
        &mut scanner.recovery,
        &mut scanner.recovery_pixels,
        coverage,
        retail,
        super::detail::RecoveryOptions {
            texture: &|q| super::texture::texture_proposal(image, q),
            complete: options.finish_candidates,
            shared_retail,
            diagnostics: options.retain_diagnostics,
        },
    )?;
    scan.frame.unfinished = true;
    Ok(Some(result))
}

fn retail_pixels(image: Image<'_>, pixels: &mut Vec<u8>) {
    // Grayscale keeps RGB interpolation and color-profile eligibility.
    // Color inputs already provide identical channel-aware samples without packing.
    pixels.resize(image.width * image.height * 4, 255);
    let rows = image
        .data
        .chunks(image.stride)
        .zip(pixels.chunks_exact_mut(image.width * 4));
    for (source, target) in rows {
        let target = target.as_chunks_mut::<4>().0;
        for (&gray, out) in source[..image.width].iter().zip(target) {
            *out = [gray, gray, gray, 255];
        }
    }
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

pub(super) fn select_one(reads: &mut Vec<Barcode>) {
    // A strict improvement preserves the first result on equal support.
    let mut best = 0;
    for i in 1..reads.len() {
        if reads[i].detection.support > reads[best].detection.support {
            best = i;
        }
    }
    if !reads.is_empty() {
        let selected = reads.remove(best);
        reads.clear();
        reads.push(selected);
    }
}

fn finish_primary(
    scan: &mut super::ScanResult,
    image: Image<'_>,
    consolidate: bool,
    multiple: bool,
) {
    if consolidate {
        super::linear_duplicates::merge_primary(&mut scan.frame.barcodes, image);
    }
    if !multiple {
        select_one(&mut scan.frame.barcodes);
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, not(feature = "low")))]
mod recovery_tests;

#[cfg(all(test, not(feature = "low")))]
mod recovered_source_tests;

#[cfg(all(test, not(feature = "low")))]
mod independent_source_rows_tests;

/// Drop UPC-E/EAN-8 reads centred inside an EAN-13/UPC-A read: part-symbol ghosts.
#[cfg(not(feature = "low"))]
fn drop_short_ghosts(scan: &super::ScanResult, retail: &mut Vec<super::read::Read>) {
    let long: Vec<Quad> = scan
        .frame
        .barcodes
        .iter()
        .map(|b| b.detection.polygon)
        .chain(
            retail
                .iter()
                .filter(|r| matches!(r.format.as_str(), "EAN13" | "UPCA"))
                .map(|r| r.polygon),
        )
        .collect();
    retail.retain(|r| {
        if !matches!(r.format.as_str(), "UPCE" | "EAN8") {
            return true;
        }
        let c = [
            r.polygon.iter().map(|p| p[0]).sum::<f64>() / 4.,
            r.polygon.iter().map(|p| p[1]).sum::<f64>() / 4.,
        ];
        !long.iter().any(|q| super::formats::contains_point(c, q))
    });
}

/// One read per symbol across the primary and retail lists: drop a retail read when a primary
/// read or a better-supported retail read with the same payload (UPC-A as EAN-13) lies within
/// half the longer read's long side and the two overlap or one is a fragment (less than half the
/// other's short side). Separate equal symbols stay apart.
#[cfg(not(feature = "low"))]
fn merge_cross_list_duplicates(scan: &super::ScanResult, retail: &mut Vec<super::read::Read>) {
    let centre = |q: &Quad| {
        [
            q.iter().map(|p| p[0]).sum::<f64>() / 4.,
            q.iter().map(|p| p[1]).sum::<f64>() / 4.,
        ]
    };
    let side =
        |q: &Quad, k: usize| (q[k][0] - q[(k + 1) % 4][0]).hypot(q[k][1] - q[(k + 1) % 4][1]);
    let long = |q: &Quad| (0..4).map(|k| side(q, k)).fold(0., f64::max);
    let short = |q: &Quad| (0..4).map(|k| side(q, k)).fold(f64::INFINITY, f64::min);
    let same_symbol = |a: &Quad, b: &Quad| {
        super::geometry::overlap_quads(a, b).0 > 0.
            || short(a) < 0.5 * short(b)
            || short(b) < 0.5 * short(a)
            || super::geometry::adjacent_strips(a, b)
    };
    let normalized = |t: &str| {
        if t.len() == 12 {
            format!("0{t}")
        } else {
            t.to_string()
        }
    };
    let primary: Vec<(String, [f64; 2], f64, Quad)> = scan
        .frame
        .barcodes
        .iter()
        .map(|b| {
            let text = b
                .detection
                .digits
                .iter()
                .map(|d| char::from(b'0' + d))
                .collect();
            (
                text,
                centre(&b.detection.polygon),
                long(&b.detection.polygon),
                b.detection.polygon,
            )
        })
        .collect();
    let mut order: Vec<usize> = (0..retail.len()).collect();
    order.sort_by(|&a, &b| retail[b].support.cmp(&retail[a].support));
    let mut keep = vec![true; retail.len()];
    let mut kept: Vec<usize> = Vec::new();
    for &i in &order {
        let text = normalized(&retail[i].text);
        let (c, l) = (centre(&retail[i].polygon), long(&retail[i].polygon));
        let near = |c2: [f64; 2], l2: f64| (c[0] - c2[0]).hypot(c[1] - c2[1]) < 0.5 * l.max(l2);
        let q = retail[i].polygon;
        let duplicate = primary
            .iter()
            .any(|(t, pc, pl, pq)| *t == text && near(*pc, *pl) && same_symbol(pq, &q))
            || kept.iter().any(|&k| {
                normalized(&retail[k].text) == text
                    && near(centre(&retail[k].polygon), long(&retail[k].polygon))
                    && same_symbol(&retail[k].polygon, &q)
            });
        if duplicate {
            keep[i] = false;
        } else {
            kept.push(i);
        }
    }
    let mut index = 0;
    retail.retain(|_| {
        index += 1;
        keep[index - 1]
    });
}
