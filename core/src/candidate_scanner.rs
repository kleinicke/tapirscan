//! Candidate scanning, reusable scratch and evidence collection.
//! One controlled signal path feeds either unchanged profile or run likelihood.
mod sampling;
#[cfg(test)]
use sampling::interior_bounds;
mod association;
mod decoding;
use crate::{
    profile, run_ean,
    sampling::{Error, ImageView, Path, Sampler},
    scan::{self, Quad},
};
pub(crate) use association::*;
#[derive(Clone, Copy, Debug)]
pub struct Observation {
    pub short_quiet: bool,
    pub ambiguous: bool,
    pub digits: [u8; 13],
    pub axis: usize,
    pub fraction: f64,
    pub left: f64,
    pub right: f64,
    pub cost: f32,
    pub gap: f32,
}
#[derive(Default, Debug, Clone)]
pub struct Work {
    /// Additional long-profile threshold attempts, capped at eight per candidate.
    pub medium_threshold_profiles: usize,
    pub selected_retry_limit: usize,
    pub invalid_visual_seen: usize,
    pub invalid_veto_intervals: usize,
    pub invalid_veto_reads: usize,
    pub invalid_soft_conflicts: usize,
    pub invalid_veto_capped: usize,

    pub extrema_calls: usize,
    pub extrema_examined: usize,
    pub extrema_capped: usize,
    pub extrema_ambiguous: usize,
    pub extrema_decoder_calls: usize,

    pub redundant_decode_calls_avoided: usize,
    #[cfg(feature = "mode-low")]
    pub max_run_count: usize,
    #[cfg(feature = "mode-low")]
    pub structural_retry_skipped: usize,
    #[cfg(feature = "mode-low")]
    pub(crate) structural_discovery_complete: bool,

    pub continuity_cache_hits: usize,

    pub forward_blur_calls: usize,

    pub forward_blur_windows: usize,

    pub forward_blur_model_attempts: usize,

    pub forward_blur_accepted_windows: usize,

    pub forward_blur_conflicts: usize,

    pub extension_cache_hits: usize,
    pub extension_samples: usize,
    pub extension_claims: usize,
    pub extension_capped: usize,
    pub reuse_claims: usize,

    pub reuse_claims_rejected: usize,

    pub reuse_checks: usize,

    pub reuse_checks_capped: usize,

    pub reuse_paths_changed: usize,

    pub reuse_paths_removed: usize,

    pub reuse_paths_split: usize,

    pub reuse_short_pieces: usize,
    pub paths: usize,
    pub samples: usize,
    pub low_contrast: usize,
    pub windows: usize,
    pub quiet_pass: usize,
    pub guard_pass: usize,
    pub decoder_calls: usize,
    pub accepted_paths: usize,
    pub conflicts: usize,
    pub continuity_samples: usize,
    pub continuity_rejects: usize,
    pub capped_paths: usize,
    pub profile_boundary_pairs: usize,
    pub profile_digit_hypotheses: usize,
    pub truncated_paths: usize,
    pub retry_paths: usize,
    pub retry_paths_pending: usize,
    pub sampling_plan_capped: usize,
    pub discovery_paths: usize,
    pub scale_hint_used: usize,
    pub unresolved_probe_paths: usize,
    pub sparse_normalizations: usize,
    pub association_checks: usize,
    pub association_truncated: usize,
    pub continuity_capped_links: usize,
    pub retained_initial_detections: usize,
    pub cleanup_paths: usize,
    pub cleanup_examined: usize,
    pub cleanup_removed_runs: usize,
    pub cleanup_pixels: usize,
    pub interior_paths: usize,
    pub interior_values: usize,
    pub bias_paths: usize,
    pub bias_model_pass: usize,
    pub bias_guard_pass: usize,
}
/// Shared frame budget covers preprocessing comparisons, track links and source
/// continuity pixels across initial and retry assembly. Zero is a valid budget.
#[derive(Clone, Copy, Debug)]
pub struct AssociationBudget {
    pub checks_left: usize,
    pub pixels_left: usize,
}
impl Default for AssociationBudget {
    fn default() -> Self {
        Self {
            checks_left: 200_000,
            pixels_left: 2_000_000,
        }
    }
}
impl AssociationBudget {
    pub(crate) fn check(&mut self, work: &mut Work) -> bool {
        if self.checks_left == 0 {
            work.association_truncated = 1;
            return false;
        }
        self.checks_left -= 1;
        work.association_checks += 1;
        true
    }
    pub(crate) fn pixels(&mut self, n: usize, work: &mut Work) -> bool {
        if self.pixels_left < n {
            work.association_truncated = 1;
            return false;
        }
        self.pixels_left -= n;
        true
    }
}
#[derive(Clone, Debug)]
pub struct Detection {
    pub digits: [u8; 13],
    pub polygon: Quad,
    pub support: usize,
    pub axis: usize,
}
#[derive(Debug)]
pub struct Candidate {
    pub index: usize,
    pub coverage: Quad,
    pub observations: Vec<Observation>,
    pub detections: Vec<Detection>,
    pub work: Work,
    pub ms: f64,
    pub error: bool,
}
/// Row fractions of the discovery pass.
const DISCOVERY_ROWS: [f64; 3] = [0.2, 0.5, 0.8];
// Map a path position (`u` along `axis`, `fraction` across it) to pixel-center
// coordinates. The expression and operation order match the inlined loop in
// `sample_segment`, so coverage endpoints land exactly on sampled positions.

pub(crate) fn point(
    matrix: [f64; 9],
    axis: usize,
    u: f64,
    fraction: f64,
) -> Result<[f64; 2], Error> {
    let (x, y) = if axis == 0 {
        (u, fraction)
    } else {
        (fraction, u)
    };
    let denominator = matrix[6] * x + matrix[7] * y + matrix[8];
    if !denominator.is_finite() || denominator.abs() < 1e-9 {
        return Err(Error::Geometry);
    }
    let p = [
        (matrix[0] * x + matrix[1] * y + matrix[2]) / denominator - 0.5,
        (matrix[3] * x + matrix[4] * y + matrix[5]) / denominator - 0.5,
    ];
    if p.iter().any(|v| !v.is_finite()) {
        return Err(Error::Geometry);
    }
    Ok(p)
}
pub(crate) use crate::geometry::distance;

#[cfg(not(feature = "mode-low"))]
struct CachedProfile {
    signal: Vec<f32>,
    result: Result<Option<profile::Read>, profile::Error>,
    trace: profile::BlurTrace,
}

#[derive(Default)]
pub struct CandidateScanner {
    #[cfg(not(feature = "mode-low"))]
    profile_cache: [Option<CachedProfile>; 2],
    pub(crate) retail: crate::retail_pipeline::Collector,

    blur_rejected_intervals: Vec<(f64, f64)>,
    fixed: Sampler,
    signal: Vec<f32>,
    raw_signal: Vec<f32>,
    sorted: Vec<f32>,
    runs: Vec<(usize, usize, bool)>,

    local_scratch: crate::local_signal::Scratch,
}
impl CandidateScanner {
    #[cfg(test)]
    pub(crate) fn scan(&mut self, im: ImageView<'_>, candidates: &[Quad]) -> Vec<Candidate> {
        self.scan_with_budget(im, candidates, &mut AssociationBudget::default(), false)
    }
    /// Read one fixed row of a candidate into `out`.
    fn scan_row(
        &mut self,
        im: ImageView<'_>,
        m: crate::sampling::Transform,
        axis: usize,
        fraction: f64,
        out: &mut Candidate,
    ) {
        out.work.paths += 1;
        out.work.samples += 512;
        let sampled = self.fixed.sample(
            im,
            m,
            Path {
                axis,
                fraction,
                curve: 0.,
                margin: 0.15,
            },
        );
        match sampled {
            Ok(Some(p)) => {
                self.signal.clear();
                self.signal.extend_from_slice(p);
            }
            Ok(None) => {
                out.work.low_contrast += 1;
                return;
            }
            Err(_) => {
                out.error = true;
                return;
            }
        }
        let before = out.observations.len();
        self.collect_many(
            axis,
            fraction,
            -0.15,
            1.15,
            &mut out.work,
            &mut out.observations,
        );
        if out.observations.len() == before {
            self.extend_partial(
                im,
                m.0,
                axis,
                fraction,
                -0.15,
                1.15,
                &mut out.work,
                &mut out.observations,
                false,
                false,
            );
        }
    }
    /// [`Self::scan`] with other row fractions, for association tests that need
    /// more rows than the fixed pass reads.
    #[cfg(test)]
    pub(crate) fn scan_rows(
        &mut self,
        im: ImageView<'_>,
        candidates: &[Quad],
        rows: &[f64],
    ) -> Vec<Candidate> {
        let mut outputs = self.scan(im, candidates);
        for out in &mut outputs {
            let Ok(m) = scan::transform(out.coverage) else {
                continue;
            };
            out.observations.clear();
            out.work = Work::default();
            for axis in 0..2 {
                for &fraction in rows {
                    self.scan_row(im, m, axis, fraction, out);
                }
            }
            out.detections = assemble_many_budget(
                im,
                m.0,
                &out.observations,
                &mut out.work,
                false,
                &mut AssociationBudget::default(),
            );
        }
        outputs
    }
    /// The fixed rows of every candidate. `module_axis` reads only the first axis of
    /// a candidate that is not the whole frame.
    pub(crate) fn scan_with_budget(
        &mut self,
        im: ImageView<'_>,
        candidates: &[Quad],
        budget: &mut AssociationBudget,
        module_axis: bool,
    ) -> Vec<Candidate> {
        candidates
            .iter()
            .enumerate()
            .map(|(index, &coverage)| {
                self.retail.coverage(coverage);
                let mut out = Candidate {
                    index,
                    coverage,
                    observations: vec![],
                    detections: vec![],
                    work: Work::default(),
                    ms: 0.,
                    error: false,
                };
                let Ok(m) = scan::transform(coverage) else {
                    out.error = true;
                    return out;
                };
                let full = !module_axis
                    || coverage
                        .iter()
                        .zip([
                            [0., 0.],
                            [crate::numeric::usize_f64(im.width - 1), 0.],
                            [
                                crate::numeric::usize_f64(im.width - 1),
                                crate::numeric::usize_f64(im.height - 1),
                            ],
                            [0., crate::numeric::usize_f64(im.height - 1)],
                        ])
                        .all(|(a, b)| (a[0] - b[0]).abs() <= 1. && (a[1] - b[1]).abs() <= 1.);
                for axis in 0..2 {
                    if module_axis && axis == 1 && !full {
                        continue;
                    }
                    for fraction in DISCOVERY_ROWS {
                        self.scan_row(im, m, axis, fraction, &mut out);
                    }
                }
                out.detections =
                    assemble_many_budget(im, m.0, &out.observations, &mut out.work, false, budget);
                out
            })
            .collect()
    }
}

#[cfg(test)]
mod dark_gap_replay_tests;
#[cfg(test)]
mod diagnostic_validation_tests;
#[cfg(test)]
mod evidence_span_tests;
#[cfg(test)]
mod forward_blur_region_tests;
#[cfg(test)]
mod interior_bounds_tests;
#[cfg(test)]
mod low_contrast_signal_tests;
#[cfg(test)]
mod lowres_threshold_tests;
#[cfg(test)]
mod nearest_lowres_tests;
#[cfg(test)]
fn dense_rows() -> [f64; 21] {
    std::array::from_fn(|i| 0.2 + 0.03 * f64::from(u32::try_from(i).unwrap()))
}
#[cfg(test)]
const FIVE_ROWS: [f64; 5] = [0.2, 0.35, 0.5, 0.65, 0.8];
#[cfg(test)]
mod tests;
#[cfg(all(test, feature = "mode-low"))]
mod structural_run_count_tests {
    use super::*;
    #[test]
    fn structural_max_uses_raw_runs_and_freezes_after_discovery() {
        let mut ex = CandidateScanner::default();
        let mut work = Work::default();
        let mut observations = vec![];
        for period in [16, 8, 32] {
            ex.signal = (0..512)
                .map(|i| if (i / period) % 2 == 0 { 0. } else { 1. })
                .collect();
            let mut raw = Vec::new();
            crate::multi_profile::sample_runs(&ex.signal, 64, &mut raw).unwrap();
            let expected = work.max_run_count.max(raw.len());
            ex.collect_policy(0, 0.5, 0., 1., &mut work, &mut observations, true, true);
            assert_eq!(work.max_run_count, expected);
        }
        let frozen = work.max_run_count;
        work.structural_discovery_complete = true;
        ex.signal = (0..512).map(|i| if i % 2 == 0 { 0. } else { 1. }).collect();
        ex.collect_policy(0, 0.5, 0., 1., &mut work, &mut observations, true, true);
        assert_eq!(work.max_run_count, frozen);
    }
}
#[cfg(test)]
mod folded_boundary_confirmation_tests;
#[cfg(test)]
mod redundant_collection_test;
