//! Optional retail evidence, with an independent assembly budget and no primary feedback.
// Preserve validated arithmetic and observation layout. Coordinates are bounded
// by image/profile limits; digit and pixel casts follow explicit clamps.
#![allow(
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::struct_excessive_bools,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::type_complexity
)]
use crate::SHORT_RETAIL;
use crate::{
    candidate_scanner::{AssociationBudget, Observation, Work},
    multi_profile::{self, Reads, retail_short::ShortReads},
    sampling::ImageView,
    scan::Quad,
};
use barcode_multiformat::formats::EAN8;
#[path = "retail_anchors.rs"]
mod anchors;
#[path = "retail_peak_scratch.rs"]
mod peak_scratch;
#[path = "retail_protection.rs"]
mod protection;
#[path = "retail_roi.rs"]
mod roi;
/// Boxes searched for a symbol once more.
const ROI_LIMIT: usize = 3;
/// Profiles sampled across each recovery box per axis.
const ROI_ROWS: usize = 10;
#[derive(Default)]
pub struct Collector {
    group_calls: Vec<usize>,
    primary: Vec<Quad>,
    gray_calls: usize,
    recovery_samples: usize,
    scratch: peak_scratch::Scratch,
    peak_row: Vec<u8>,
    pub mask: u64,
    pub use_raw: bool,
    pub use_peaks: bool,
    pub peak_retry: bool,
    peak_counts: Vec<usize>,
    active: usize,
    groups: Vec<(Quad, Vec<Observation>)>,
    starts: Vec<usize>,
    capped: bool,
}
pub struct RetailResult {
    pub detections: Vec<crate::candidate_scanner::Detection>,
    pub unfinished: bool,
}

impl Collector {
    fn recovery_profile(
        &mut self,
        p: &[f32],
        primary: &Reads,
        axis: usize,
        f: f64,
        lo: f64,
        hi: f64,
    ) {
        if self.mask & EAN8 == 0 {
            return;
        }
        if self.gray_calls >= 64 {
            self.capped = true;
            return;
        }
        let row: Vec<u8> = p
            .iter()
            .map(|v| ((1. - v) * 255.).round().clamp(0., 255.) as u8)
            .collect();
        let (reads, calls) = barcode_multiformat::recovery_gray(&row, 64 - self.gray_calls);
        self.gray_calls += calls;
        self.capped |= self.gray_calls >= 64;
        let mut out = ShortReads::default();
        for (text, left, right, _error) in reads {
            if primary
                .symbols
                .iter()
                .any(|r| r.left < right && left < r.right)
                || primary
                    .rejected_intervals
                    .iter()
                    .any(|r| r.0 < right && left < r.1)
            {
                continue;
            }
            let mut digits = [0; 8];
            for (d, b) in digits.iter_mut().zip(text.bytes()) {
                *d = b - b'0';
            }
            multi_profile::retail_short::insert(
                &mut out,
                multi_profile::retail_short::ShortRead {
                    digits,
                    format: EAN8,
                    left,
                    right,
                    cost: 0.12,
                    gap: 0.,
                    recovery: true,
                },
                64,
            );
        }
        self.append(out, axis, f, lo, hi, p.len());
    }

    pub fn reset(&mut self) {
        self.groups.clear();
        self.primary.clear();
        self.gray_calls = 0;
        self.group_calls.clear();
        self.recovery_samples = 0;
        self.peak_counts.clear();
        self.capped = false;
    }
    pub fn coverage(&mut self, q: Quad) {
        if self.mask & SHORT_RETAIL == 0 {
            return;
        }
        if let Some(i) = self.groups.iter().position(|(a, _)| *a == q) {
            self.active = i;
        } else {
            self.active = self.groups.len();
            self.groups.push((q, Vec::new()));
            self.group_calls.push(0);
            self.peak_counts.push(0);
        }
    }
    pub fn peaks(&mut self, p: &[f32], primary: &Reads, axis: usize, f: f64, lo: f64, hi: f64) {
        if self.mask & SHORT_RETAIL == 0 || !self.use_peaks {
            return;
        }
        if self.groups.is_empty()
            || self.peak_counts[self.active] >= if self.peak_retry { 32 } else { 6 }
        {
            return;
        }
        self.peak_counts[self.active] += 1;
        self.peak_row.clear();
        self.peak_row.extend(
            p.iter()
                .map(|v| ((1. - v) * 255.).round().clamp(0., 255.) as u8),
        );
        let runs = self.scratch.runs(&self.peak_row);
        let mut out = ShortReads::default();
        multi_profile::retail_short::decode_runs(runs, self.mask, 64, primary, &mut out);
        if out.symbols.is_empty() {
            multi_profile::retail_short::linear_fallback_runs(
                runs,
                self.mask & SHORT_RETAIL,
                64,
                primary,
                &mut out,
            );
        }
        self.append(out, axis, f, lo, hi, p.len());
    }
    pub fn raw(
        &mut self,
        runs: &[(usize, usize, bool)],
        primary: &Reads,
        axis: usize,
        f: f64,
        lo: f64,
        hi: f64,
        n: usize,
    ) {
        if self.mask & SHORT_RETAIL == 0 || !self.use_raw {
            return;
        }
        let mut out = ShortReads::default();
        multi_profile::retail_short::decode_runs(runs, self.mask, 64, primary, &mut out);
        self.append(out, axis, f, lo, hi, n);
    }
    pub fn local(
        &mut self,
        s: &crate::local_signal::Scratch,
        primary: &Reads,
        axis: usize,
        f: f64,
        lo: f64,
        hi: f64,
        n: usize,
    ) {
        if self.mask & SHORT_RETAIL == 0 {
            return;
        }
        let mut out =
            multi_profile::short_from_existing(&s.runs, self.mask, 64, primary, &mut self.starts);
        multi_profile::short_from_extrema(&s.extrema, self.mask, 64, primary, &mut out);
        self.append(out, axis, f, lo, hi, n);
    }
    fn append(&mut self, out: ShortReads, axis: usize, f: f64, lo: f64, hi: f64, n: usize) {
        self.capped |= out.truncated;
        if self.groups.is_empty() {
            return;
        }
        self.group_calls[self.active] += out.digit_calls;
        let rows = &mut self.groups[self.active].1;
        for r in out.symbols {
            let mut digits = [0; 13];
            digits[0] = 10 + r.format as u8;
            digits[5..].copy_from_slice(&r.digits);
            let o = Observation {
                digits,
                axis,
                fraction: f,
                left: lo + (hi - lo) * (r.left + 0.5) / n as f64,
                right: lo + (hi - lo) * (r.right + 0.5) / n as f64,
                cost: r.cost,
                gap: r.gap,
                short_quiet: r.recovery,
                ambiguous: false,
            };
            if rows.iter().any(|a| {
                a.digits == o.digits
                    && a.axis == axis
                    && (a.fraction - f).abs() < 1e-9
                    && a.right.min(o.right) - a.left.max(o.left)
                        > 0.9 * (a.right - a.left).max(o.right - o.left)
            }) {
                continue;
            }
            if rows.len() >= 512 {
                self.capped = true;
                break;
            }
            rows.push(o);
        }
        for (l, r) in out.conflicts {
            if rows.len() >= 512 {
                self.capped = true;
                break;
            }
            rows.push(Observation {
                digits: [0; 13],
                axis,
                fraction: f,
                left: lo + (hi - lo) * (l + 0.5) / n as f64,
                right: lo + (hi - lo) * (r + 0.5) / n as f64,
                cost: 0.,
                gap: 0.,
                short_quiet: false,
                ambiguous: true,
            });
        }
    }
    /// Medium: EAN-8 and UPC-E reads the rows collected so far already assemble into, for
    /// effort selection only. A small probe budget per box, separate from the frame's and the
    /// final assembly's; a truncated box contributes nothing.
    #[cfg(not(feature = "mode-low"))]
    pub(crate) fn probe(&self, im: ImageView<'_>) -> Vec<crate::candidate_scanner::Detection> {
        let mut reads = Vec::new();
        for (q, obs) in &self.groups {
            if obs.len() < 2 {
                continue;
            }
            let Ok(m) = crate::scan::transform(*q) else {
                continue;
            };
            let mut budget = AssociationBudget {
                checks_left: 2_000,
                pixels_left: 32_768,
            };
            let mut work = Work::default();
            let found = crate::candidate_scanner::assemble_many_budget(
                im,
                m.0,
                obs,
                &mut work,
                true,
                &mut budget,
            );
            if work.association_truncated == 0 {
                reads.extend(found);
            }
        }
        reads
    }
    pub fn finish_typed(&mut self, im: ImageView<'_>) -> RetailResult {
        let mut budget = AssociationBudget {
            checks_left: 100_000,
            pixels_left: 1_000_000,
        };
        let mut work = Work::default();
        let mut detections = Vec::new();
        let mut done = Vec::new();
        for (q, obs) in &self.groups {
            let Ok(m) = crate::scan::transform(*q) else {
                done.push(false);
                continue;
            };
            let found = crate::candidate_scanner::assemble_many_budget(
                im,
                m.0,
                obs,
                &mut work,
                true,
                &mut budget,
            );
            done.push(!found.is_empty());
            for d in found {
                if detections
                    .iter()
                    .any(|a: &crate::candidate_scanner::Detection| {
                        a.digits == d.digits && crate::frame::same_space(a.polygon, d.polygon)
                    })
                {
                    continue;
                }
                detections.push(d);
            }
        }
        for d in self.recover_boxes(im, &done, &mut work, &mut budget) {
            if !detections
                .iter()
                .any(|a| a.digits == d.digits && crate::frame::same_space(a.polygon, d.polygon))
            {
                detections.push(d);
            }
        }
        let after_done: Vec<bool> = (0..self.groups.len())
            .map(|i| done.get(i).copied().unwrap_or(false))
            .collect();
        for d in self.recover_anchors(im, &after_done, &mut work, &mut budget) {
            if !detections
                .iter()
                .any(|a| a.digits == d.digits && crate::frame::same_space(a.polygon, d.polygon))
            {
                detections.push(d);
            }
        }
        detections.retain(|d| !self.protected_detection(d));
        RetailResult {
            detections,
            unfinished: self.capped || work.association_truncated > 0,
        }
    }
}
