//! Source-profile recovery for localized regions in Medium, High and Very High:
//! contrast, color and polarity variants, band probes, and bridge decoding that
//! proves separate recovered bands belong to one physical symbol.
use super::{Candidate, DENSITY, ROWS, SourceProfile, point, sample_line};
use crate::{
    Error, Image, ImageView, Quad,
    geometry::lerp,
    read::{Read, Region},
};
use barcode_multiformat::linear;
use barcode_research_core::numeric::usize_f64;

/// Reuse confirmed oriented source profiles for localized regions in Medium, High and Very High.
pub(crate) fn recover_proposals(
    image: Image<'_>,
    proposals: &[crate::Proposal],
    mask: u64,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> Result<(Vec<Read>, Vec<Region>), Error> {
    recover_proposals_as(image, proposals, mask, sampler, SourceProfile::Gray(0.))
}
/// Read `symbologies` from the gray levels of rows averaged over the middle half of
/// the bars of each box (see [`barcode_multiformat::gray_linear`]): symbols whose
/// bars and spaces are about one pixel wide, or blurred over several pixels, which
/// thresholded runs miss.
#[cfg(not(feature = "low"))]
pub(crate) fn recover_gray_linear(
    image: Image<'_>,
    proposals: &[crate::Proposal],
    symbologies: &[barcode_multiformat::gray_linear::Symbology],
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> Result<Vec<Read>, Error> {
    let im = ImageView::new(
        image.data,
        image.width,
        image.height,
        image.channels,
        image.stride,
    )?;
    let mut reads = Vec::new();
    for proposal in proposals {
        let q = proposal.polygon;
        // Lengthening serves symbols of pixel-scale modules located in part, so wide
        // modules are read in the box as located only.
        let mut read = read_gray_box(im, q, symbologies, true, sampler);
        let mut current = q;
        for _ in 0..LENGTHENINGS {
            if read.is_some() {
                break;
            }
            let Some((longer, open)) = lengthened(im, current, sampler) else {
                break;
            };
            read = read_gray_box(im, longer, symbologies, false, sampler);
            if !open {
                break;
            }
            current = longer;
        }
        reads.extend(read);
    }
    Ok(reads)
}

/// The gray read of `symbologies` in box `q` (see [`recover_gray_linear`]), with
/// modules wider than the pixel-scale ones if `wide`.
#[cfg(not(feature = "low"))]
fn read_gray_box(
    im: ImageView<'_>,
    q: Quad,
    symbologies: &[barcode_multiformat::gray_linear::Symbology],
    wide: bool,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> Option<Read> {
    const ROWS: usize = 9;
    const PAD: f64 = 0.15;
    // Rows above the middle one, the middle one and those below, summed apart.
    let mut halves: [Vec<f32>; 3] = Default::default();
    for row in 0..ROWS {
        let v = 0.25 + 0.5 * usize_f64(row) / usize_f64(ROWS - 1);
        sampler.sample_limited(im, point(q, -PAD, v), point(q, 1. + PAD, v), 2., 4096);
        let half = &mut halves[match row.cmp(&(ROWS / 2)) {
            std::cmp::Ordering::Less => 0,
            std::cmp::Ordering::Equal => 1,
            std::cmp::Ordering::Greater => 2,
        }];
        if half.is_empty() {
            *half = sampler.values().to_vec();
        } else {
            half.iter_mut()
                .zip(sampler.values())
                .for_each(|(s, v)| *s += v);
        }
    }
    let [upper, middle, lower] = &halves;
    let scale = 1. / barcode_multiformat::numeric::usize_f32(ROWS);
    let sum: Vec<f32> = upper
        .iter()
        .zip(middle)
        .zip(lower)
        .map(|((a, b), c)| (a + b + c) * scale)
        .collect();
    let last = usize_f64(sum.len() - 1);
    let middle = lerp(q[0], q[3], 0.5);
    let end = lerp(q[1], q[2], 0.5);
    let length = (end[0] - middle[0]).hypot(end[1] - middle[1]) * (1. + 2. * PAD);
    let at = |u: f64| barcode_multiformat::numeric::f64_f32((u + PAD) / (1. + 2. * PAD) * last);
    // Bars run across the box: without a check character, require the upper
    // and lower rows to agree, as they do not in other textures.
    let inner = [at(0.), at(1.)];
    let agrees = agreement(upper, lower, inner) >= MIN_AGREEMENT;
    let px_per_sample = barcode_multiformat::numeric::f64_f32(length / last);
    let symbologies = || {
        symbologies
            .iter()
            .filter(|symbology| agrees || symbology.has_check())
    };
    let found = symbologies()
        .find_map(|&symbology| {
            barcode_multiformat::gray_linear::read(symbology, &sum, inner, px_per_sample)
        })
        .or_else(|| {
            if !wide {
                return None;
            }
            symbologies().find_map(|&symbology| {
                barcode_multiformat::gray_linear::read_wide(symbology, &sum, inner, px_per_sample)
            })
        })?;
    let u = |x: f32| f64::from(x) / last * (1. + 2. * PAD) - PAD;
    let (left, right) = (u(found.ends[0]), u(found.ends[1]));
    let read = found.read;
    Some(Read {
        assembled_rows: false,
        text: read.text,
        format: read.format.into(),
        polygon: [
            point(q, left, 0.),
            point(q, right, 0.),
            point(q, right, 1.),
            point(q, left, 1.),
        ],
        support: 1,
        axis: Some(0),
        candidate_indices: None,
        payload_bytes: None,
        addon: None,
        codabar_start_stop: read.codabar_start_stop,
        gs1: Some(read.gs1),
        reader_initialization: read.reader_initialization.then_some(true),
        linked: read.linked,
        structured_append: None,
        payload: crate::read::ReaderPayload {
            error: Some(f64::from(read.error)),
        },
        rank: None,
        sources: Vec::new(),
    })
}

/// Lengthenings of a box whose edges continue as far as the last one looked.
#[cfg(not(feature = "low"))]
const LENGTHENINGS: usize = 2;

/// Box `q` lengthened along its scan axis over the edges that continue beyond its ends
/// in its middle row, up to a light or flat gap of ten pixels: a symbol about a pixel
/// per module is often located only in part. Also whether the edges continue to the
/// end of the reach. `None` if it barely grows.
#[cfg(not(feature = "low"))]
fn lengthened(
    im: ImageView<'_>,
    q: Quad,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> Option<(Quad, bool)> {
    // Box lengths searched beyond each end, samples per pixel and the gap that ends a
    // symbol, in samples.
    const REACH: f64 = 1.5;
    const DENSITY: f64 = 2.;
    const GAP: usize = 20;
    sampler.sample_limited(
        im,
        point(q, -REACH, 0.5),
        point(q, 1. + REACH, 0.5),
        DENSITY,
        4096,
    );
    let values = sampler.values();
    let steps: Vec<f32> = values.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
    let last = usize_f64(steps.len());
    let at = |u: f64| {
        barcode_multiformat::numeric::f64_usize(((u + REACH) / (1. + 2. * REACH) * last).round())
    };
    let (first, end) = (at(0.), at(1.).min(steps.len()));
    if end <= first + GAP {
        return None;
    }
    let inside = steps[first..end].iter().sum::<f32>()
        / barcode_multiformat::numeric::usize_f32(end - first);
    let active = |&step: &f32| step >= inside * 0.3;
    // The last active step before a gap of `GAP` steps, walking out from the box.
    let reach = |walk: &mut dyn Iterator<Item = (usize, &f32)>, from: usize| {
        let mut edge = from;
        for (i, step) in walk {
            if active(step) {
                edge = i;
            } else if i.abs_diff(edge) > GAP {
                break;
            }
        }
        edge
    };
    let right = reach(&mut steps.iter().enumerate().skip(end), end);
    let left = reach(&mut steps.iter().enumerate().take(first).rev(), first);
    let u = |i: usize| usize_f64(i) / last * (1. + 2. * REACH) - REACH;
    let (lo, hi) = (u(left), u(right + 1));
    let open = left == 0 || right + 1 >= steps.len();
    (hi - lo > 1.1).then(|| {
        (
            [
                point(q, lo, 0.),
                point(q, hi, 0.),
                point(q, hi, 1.),
                point(q, lo, 1.),
            ],
            open,
        )
    })
}
/// Correlation of the upper and lower rows of a box that unchecked gray reads need.
#[cfg(not(feature = "low"))]
const MIN_AGREEMENT: f32 = 0.9;

/// Pearson correlation of `upper` and `lower` over the samples from `inner[0]` to `inner[1]`.
#[cfg(not(feature = "low"))]
fn agreement(upper: &[f32], lower: &[f32], inner: [f32; 2]) -> f32 {
    let to = barcode_multiformat::numeric::f32_usize(inner[1]).min(upper.len().min(lower.len()));
    let from = barcode_multiformat::numeric::f32_usize(inner[0].max(0.)).min(to);
    let (upper, lower) = (&upper[from..to], &lower[from..to]);
    let count = barcode_multiformat::numeric::usize_f32(upper.len().max(1));
    let mean = |v: &[f32]| v.iter().sum::<f32>() / count;
    let (mean_upper, mean_lower) = (mean(upper), mean(lower));
    let (mut cross, mut upper_energy, mut lower_energy) = (0., 0., 0.);
    for (u, l) in upper.iter().zip(lower) {
        let (u, l) = (u - mean_upper, l - mean_lower);
        cross += u * l;
        upper_energy += u * u;
        lower_energy += l * l;
    }
    let energy = upper_energy * lower_energy;
    if energy > 0. {
        cross / energy.sqrt()
    } else {
        0.
    }
}
/// Probe unresolved bands before spending the full confirmation budget.
/// Probe observations never become outputs; the established pass starts fresh.
#[cfg(not(feature = "low"))]
fn band_has_evidence(
    candidate: &mut Candidate<'_>,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> bool {
    let previous_runs = sampler.runs.clone();
    let previous_budget = candidate.remaining;
    let previous_restored = candidate.restored;
    for (row, v) in [0.08, 0.22, 0.36, 0.5, 0.64, 0.78, 0.92]
        .into_iter()
        .enumerate()
    {
        sample_line(candidate, sampler, row, v);
        if !candidate.observations.is_empty() {
            break;
        }
    }
    let promising = !candidate.observations.is_empty();
    sampler.runs = previous_runs;
    candidate.observations.clear();
    candidate.row_positions.clear();
    candidate.remaining = previous_budget;
    candidate.restored = previous_restored;
    promising
}

/// [`recover_proposals`] that also returns the unread boxes whose rows decoded the
/// selected formats too rarely for acceptance.
#[cfg(not(feature = "low"))]
pub(crate) fn recover_proposals_hinted(
    image: Image<'_>,
    proposals: &[crate::Proposal],
    mask: u64,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
    hinted: &mut Vec<Quad>,
) -> Result<(Vec<Read>, Vec<Region>), Error> {
    recover_variant(
        image,
        proposals,
        mask,
        sampler,
        SourceProfile::Gray(0.),
        RECOVERY_BUDGETS,
        hinted,
        RecoveryAdmission::Standard,
    )
}

/// [`recover_proposals`] with the sample budgets of Low's fast path, which reads
/// thin or rotated symbols whose dense confirmation rows exhaust the recovery budgets.
#[cfg(not(feature = "low"))]
pub(crate) fn recover_proposals_patient(
    image: Image<'_>,
    proposals: &[crate::Proposal],
    mask: u64,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> Result<(Vec<Read>, Vec<Region>), Error> {
    recover_variant(
        image,
        proposals,
        mask,
        sampler,
        SourceProfile::Gray(0.),
        super::FAST_PATH_BUDGETS,
        &mut Vec::new(),
        RecoveryAdmission::Standard,
    )
}

/// [`recover_proposals`] for the boxes of a sheet of symbols, with the sample budgets of
/// Low's fast path for every 24 boxes: the sheet's symbols share them.
#[cfg(not(feature = "low"))]
pub(crate) fn recover_sheet(
    image: Image<'_>,
    proposals: &[crate::Proposal],
    mask: u64,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> Result<(Vec<Read>, Vec<Region>), Error> {
    let share = |budget: usize| budget * proposals.len().max(24) / 24;
    let budgets = super::Budgets {
        continuity: share(super::FAST_PATH_BUDGETS.continuity),
        refinement: share(super::FAST_PATH_BUDGETS.refinement),
        dense: share(super::FAST_PATH_BUDGETS.dense),
    };
    recover_variant(
        image,
        proposals,
        mask,
        sampler,
        SourceProfile::Gray(0.),
        budgets,
        &mut Vec::new(),
        RecoveryAdmission::Standard,
    )
}

/// Sample budgets of localized recovery: continuity rows, refinement rows and dense rows.
const RECOVERY_BUDGETS: super::Budgets = super::Budgets {
    continuity: 131_072,
    refinement: 32_768,
    dense: 32_768,
};

/// Recover localized regions from source profiles of one `profile` kind.
pub(crate) fn recover_proposals_as(
    image: Image<'_>,
    proposals: &[crate::Proposal],
    mask: u64,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
    profile: SourceProfile,
) -> Result<(Vec<Read>, Vec<Region>), Error> {
    recover_variant(
        image,
        proposals,
        mask,
        sampler,
        profile,
        RECOVERY_BUDGETS,
        &mut Vec::new(),
        RecoveryAdmission::Standard,
    )
}

#[derive(Clone, Copy)]
enum RecoveryAdmission {
    Standard,
    SeparatedRawUpce,
}

/// UPC-E recovery in unread proposals. A UPC-E read is kept only when original
/// (unrefined) source rows that read its payload lie at three or more positions across
/// the box, each at least the read's minimum span from the previous one, and then needs
/// the same confirmation as other recovered reads.
pub(crate) fn recover_uncovered_upce(
    image: Image<'_>,
    proposals: &[crate::Proposal],
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> Result<Vec<Read>, Error> {
    recover_variant(
        image,
        &proposals[..proposals.len().min(2)],
        linear::UPCE,
        sampler,
        SourceProfile::Gray(0.),
        RECOVERY_BUDGETS,
        &mut Vec::new(),
        RecoveryAdmission::SeparatedRawUpce,
    )
    .map(|(reads, _)| reads)
}

fn retain_separated_raw_upce(candidate: &mut Candidate<'_>) {
    let top = point(candidate.quad, 0.5, 0.);
    let bottom = point(candidate.quad, 0.5, 1.);
    let height = (bottom[0] - top[0]).hypot(bottom[1] - top[1]);
    // Rows of one symbol far apart in the box become separate observations of its payload;
    // they count together.
    let payload_rows: Vec<(String, u64)> = candidate
        .observations
        .iter()
        .filter(|observation| observation.read.format == "UPCE")
        .map(|observation| (observation.read.text.clone(), observation.original_rows))
        .collect();
    candidate.observations.retain(|observation| {
        if observation.read.format != "UPCE" {
            return false;
        }
        let rows = payload_rows
            .iter()
            .filter(|(text, _)| *text == observation.read.text)
            .fold(0, |all, (_, rows)| all | rows);
        let mut positions: Vec<_> = candidate
            .row_positions
            .iter()
            .enumerate()
            .filter(|(index, _)| rows & (1_u64 << index) != 0)
            .map(|(_, v)| v * height)
            .collect();
        positions.sort_by(f64::total_cmp);
        let mut last = None;
        let mut separated = 0;
        for position in positions {
            if last.is_none_or(|previous| position - previous >= observation.min_span) {
                last = Some(position);
                separated += 1;
            }
        }
        separated >= 3
    });
}

#[expect(
    clippy::too_many_arguments,
    reason = "Keep recovery budgets and source-row admission explicit."
)]
fn recover_variant(
    image: Image<'_>,
    proposals: &[crate::Proposal],
    mask: u64,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
    profile: SourceProfile,
    budgets: super::Budgets,
    hinted: &mut Vec<Quad>,
    admission: RecoveryAdmission,
) -> Result<(Vec<Read>, Vec<Region>), Error> {
    let contrast = profile.contrast();
    let im = ImageView::new(
        image.data,
        image.width,
        image.height,
        image.channels,
        image.stride,
    )?;
    let mut reads = Vec::new();
    let mut refined = Vec::new();
    let mut unread = Vec::new();
    let mut continuity_budget = budgets.continuity;
    let mut refinement_budget = budgets.refinement;
    let mut refinement_lines = 0;
    let mut dense_budget = budgets.dense;
    let mut dense_lines = 0;
    for proposal in proposals.iter().take(32) {
        let mut candidate = Candidate::new(
            image,
            im,
            proposal.polygon,
            profile,
            mask,
            continuity_budget,
        );
        #[cfg(not(feature = "low"))]
        if matches!(profile, SourceProfile::BandEan(_))
            && !band_has_evidence(&mut candidate, sampler)
        {
            unread.push(Region::unknown(proposal.polygon));
            continue;
        }
        for (row, &v) in ROWS.iter().enumerate() {
            sample_line(&mut candidate, sampler, row, v);
        }
        continuity_budget = candidate.remaining;
        let refined_count = candidate.refine(
            sampler,
            &mut refinement_budget,
            &mut refinement_lines,
            &mut dense_budget,
            &mut dense_lines,
        );
        let before = reads.len() + refined.len();
        let observed = !candidate.observations.is_empty();
        match admission {
            RecoveryAdmission::Standard => {}
            RecoveryAdmission::SeparatedRawUpce => retain_separated_raw_upce(&mut candidate),
        }
        candidate.append_confirmed(refined_count > 0, &mut reads, &mut refined);
        if reads.len() + refined.len() == before {
            if observed {
                hinted.push(proposal.polygon);
            }
            unread.push(Region::unknown(proposal.polygon));
        }
    }
    reads.extend(refined);
    let reads = if contrast > 0. {
        join_recovered_bands(reads, image, sampler, contrast)
    } else {
        reads
    };
    Ok((reads, unread))
}

/// Additional physical proof for recovered bands: every intervening half-pixel
/// source line must decode the same complete symbol at the same endpoints.
/// A matching value or overlapping display footprint alone never joins bands.
pub(crate) fn join_recovered_bands(
    reads: Vec<Read>,
    image: Image<'_>,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
    strength: f32,
) -> Vec<Read> {
    reconcile_recovered(reads, usize::MAX, image, sampler, strength).0
}

/// Additional physical instances need evidence beyond an overlapping equal
/// value. Established reads survive; unresolved new claims remain pending.
pub(crate) fn append_recovered(
    mut reads: Vec<Read>,
    additions: Vec<Read>,
    image: Image<'_>,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
    strength: f32,
) -> (Vec<Read>, Vec<Region>) {
    let established = reads.len();
    reads.extend(additions);
    reconcile_recovered(reads, established, image, sampler, strength)
}

fn reconcile_recovered(
    reads: Vec<Read>,
    established: usize,
    image: Image<'_>,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
    strength: f32,
) -> (Vec<Read>, Vec<Region>) {
    let Ok(im) = ImageView::new(
        image.data,
        image.width,
        image.height,
        image.channels,
        image.stride,
    ) else {
        return (reads, Vec::new());
    };
    let mut deferred = Vec::new();
    let mut remaining = 262_144usize;
    let mut rows = 256usize;
    let mut merged: Vec<Read> = Vec::new();
    for (index, read) in reads.into_iter().enumerate() {
        let mut used = false;
        let mut ambiguous = false;
        for previous in &mut merged {
            if previous.format != read.format
                || previous.text != read.text
                || previous.payload_bytes != read.payload_bytes
                || previous.addon != read.addon
                || previous.gs1.unwrap_or(false) != read.gs1.unwrap_or(false)
                || previous.reader_initialization.unwrap_or(false)
                    != read.reader_initialization.unwrap_or(false)
                || previous.structured_append != read.structured_append
                || !matches!(
                    read.format.as_str(),
                    "Code128" | "Code39" | "ITF" | "Code93"
                )
            {
                continue;
            }
            ambiguous |= index >= established
                && crate::geometry::overlap_quads(&previous.polygon, &read.polygon).0 > 0.;
            if let Some(quad) = decode_bridge(
                previous,
                &read,
                im,
                sampler,
                strength,
                &mut remaining,
                &mut rows,
            ) {
                previous.polygon = quad;
                previous.support = previous.support.max(read.support);
                used = true;
                break;
            }
        }
        if !used {
            if ambiguous {
                deferred.push(Region {
                    format: read.format,
                    text: read.text,
                    polygon: read.polygon,
                    support: read.support,
                    localization_score: None,
                });
            } else {
                merged.push(read);
            }
        }
    }
    (merged, deferred)
}
fn decode_bridge(
    a: &Read,
    b: &Read,
    im: ImageView<'_>,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
    strength: f32,
    remaining: &mut usize,
    rows: &mut usize,
) -> Option<Quad> {
    decode_bridge_path(a, b, im, sampler, strength, remaining, rows, false)
        .or_else(|| decode_bridge_path(a, b, im, sampler, strength, remaining, rows, true))
}
#[expect(
    clippy::too_many_arguments,
    reason = "Source geometry, sampling and shared budgets define one bounded physical proof."
)]
fn decode_bridge_path(
    a: &Read,
    b: &Read,
    im: ImageView<'_>,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
    strength: f32,
    remaining: &mut usize,
    rows: &mut usize,
    facing_edges: bool,
) -> Option<Quad> {
    let aq = a.polygon;
    let mut bq = b.polygon;
    let mut am = [point(aq, 0., 0.5), point(aq, 1., 0.5)];
    let mut bm = [point(bq, 0., 0.5), point(bq, 1., 0.5)];
    let av = [am[1][0] - am[0][0], am[1][1] - am[0][1]];
    let mut bv = [bm[1][0] - bm[0][0], bm[1][1] - bm[0][1]];
    let aw = av[0].hypot(av[1]);
    let bw = bv[0].hypot(bv[1]);
    if aw < 24. || !(0.85..=1.15).contains(&(bw / aw)) {
        return None;
    }
    if av[0] * bv[0] + av[1] * bv[1] < 0. {
        bq = [bq[2], bq[3], bq[0], bq[1]];
        bm = [bm[1], bm[0]];
        bv = [-bv[0], -bv[1]];
    }
    if (av[0] * bv[0] + av[1] * bv[1]) / (aw * bw) < 0.98 {
        return None;
    }
    let ac = point(aq, 0.5, 0.5);
    let bc = point(bq, 0.5, 0.5);
    if ((bc[0] - ac[0]) * av[0] + (bc[1] - ac[1]) * av[1]).abs() / aw > aw * 0.05 {
        return None;
    }
    // These edges are actual confirmed first/last decode rows. Existing band
    // continuity already owns their interiors; the extra proof covers the gap.
    if facing_edges {
        if (bc[1] - ac[1]) * av[0] - (bc[0] - ac[0]) * av[1] >= 0. {
            am = [aq[3], aq[2]];
            bm = [bq[0], bq[1]];
        } else {
            am = [aq[0], aq[1]];
            bm = [bq[3], bq[2]];
        }
    }
    let distance = (am[0][0] - bm[0][0])
        .hypot(am[0][1] - bm[0][1])
        .max((am[1][0] - bm[1][0]).hypot(am[1][1] - bm[1][1]));
    if !(0.0..=96.).contains(&distance) {
        return None;
    }
    let steps = barcode_research_core::numeric::f64_usize((distance * 2.).ceil()).max(1);
    for step in 0..=steps {
        if *rows == 0 || *remaining < 1536 {
            return None;
        }
        *rows -= 1;
        let f = usize_f64(step) / usize_f64(steps);
        let left = lerp(am[0], bm[0], f);
        let right = lerp(am[1], bm[1], f);
        if !bridge_line(im, left, right, a, sampler, strength, remaining) {
            return None;
        }
    }
    let cross = |p: [f64; 2]| (-av[1] * p[0] + av[0] * p[1]) / aw;
    let top = if cross(point(aq, 0.5, 0.)) < cross(point(bq, 0.5, 0.)) {
        aq
    } else {
        bq
    };
    let bottom = if cross(point(aq, 0.5, 1.)) > cross(point(bq, 0.5, 1.)) {
        aq
    } else {
        bq
    };
    Some([top[0], top[1], bottom[2], bottom[3]])
}

fn bridge_line(
    im: ImageView<'_>,
    left: [f64; 2],
    right: [f64; 2],
    expected: &Read,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
    strength: f32,
    remaining: &mut usize,
) -> bool {
    let mask = match expected.format.as_str() {
        "Code128" => 16,
        "Code39" => 32,
        "ITF" => 64,
        "Code93" => 256,
        _ => return false,
    };
    // Source-position phases alias differently across bounded oversampling grids.
    // Each hypothesis must validate the same complete payload and endpoints.
    for density in [DENSITY, 3., 2., 4., 6.] {
        if *remaining < 1536 {
            return false;
        }
        sampler.sample_limited(
            im,
            lerp(left, right, -0.15),
            lerp(left, right, 1.15),
            density,
            1536,
        );
        *remaining = remaining.saturating_sub(sampler.samples);
        if !sampler.has_contrast() {
            return false;
        }
        for method in 0..if mask == linear::CODE39 { 3 } else { 6 } {
            if method == 3 {
                sampler.restore_contrast(strength);
            }
            if method % 3 == 1 {
                sampler.adaptive_threshold();
            } else {
                sampler.threshold(method % 3 == 0);
            }
            for reverse in [false, true] {
                if reverse {
                    sampler.runs.reverse();
                }
                let first = if reverse {
                    sampler.first_black ^ (sampler.runs.len().is_multiple_of(2))
                } else {
                    sampler.first_black
                };
                let found = linear::decode(&sampler.runs, first, mask);
                if reverse {
                    sampler.runs.reverse();
                }
                for read in found {
                    if read.text != expected.text || read.format != expected.format {
                        continue;
                    }
                    let (start, end) = if reverse {
                        (
                            sampler.runs.len() - read.end,
                            sampler.runs.len() - read.start,
                        )
                    } else {
                        (read.start, read.end)
                    };
                    let left = -0.15
                        + 1.3 * f64::from(sampler.edges[start]) / usize_f64(sampler.samples - 1);
                    let right = -0.15
                        + 1.3 * f64::from(sampler.edges[end]) / usize_f64(sampler.samples - 1);
                    if left.abs() <= 0.035 && (right - 1.).abs() <= 0.035 {
                        return true;
                    }
                }
            }
        }
    }
    false
}

#[cfg(all(test, feature = "medium"))]
mod band_probe_tests;
#[cfg(test)]
mod bridge_tests;

#[cfg(test)]
mod upce_proof_tests;
