//! The light along a row of bars.
use crate::multiformat::blur::System;
use crate::multiformat::numeric::{f32_usize, usize_f32};
use std::array::from_fn;
use std::ops::Range;

const GAINS: usize = 7;
/// Most bases of a row, and those of one with little to tell wrong light by.
pub(crate) const FINE: usize = 10;
pub(crate) const COARSE: usize = 4;

/// Least gain, as a share of the greatest: less is no print.
const MIN_GAIN: f32 = 0.15;

/// `seen = gain * drawn + base`, where both change slowly along the row: values at even
/// distances and straight lines between them.
#[derive(Clone, Copy)]
pub(crate) struct Light {
    gain: [f32; GAINS],
    base: [f32; FINE],
    /// How many of them there are.
    bases: usize,
    /// Mean square of the row's variation, and the share of it left.
    variation: f32,
    pub(crate) residual: f32,
}

/// The values at even distances around `t`, from 0 to 1, and the share of the second.
fn between(t: f32, count: usize) -> (usize, f32) {
    let at = t.clamp(0., 1.) * usize_f32(count - 1);
    let first = f32_usize(at).min(count - 2);
    (first, at - usize_f32(first))
}

impl Light {
    /// Fits none.
    pub(crate) const NONE: Self = Self {
        gain: [1.; GAINS],
        base: [0.; FINE],
        bases: COARSE,
        variation: 1.,
        residual: 1.,
    };

    /// One gain, and a base that rises evenly from the first to the last sample.
    fn straight(gain: f32, [first, last]: [f32; 2], residual: f32) -> Self {
        let share = |i: usize| usize_f32(i) / usize_f32(COARSE - 1);
        Self {
            gain: [gain; GAINS],
            base: from_fn(|i| first + share(i) * (last - first)),
            residual,
            ..Self::NONE
        }
    }

    /// The best of those, and the share of the row's variation about its trend left.
    pub(crate) fn even(drawn: &[f32], seen: &[f32]) -> Self {
        let n = usize_f32(seen.len());
        let centre = (n - 1.) / 2.;
        let places = n * (n * n - 1.) / 12.;
        let mut sums = [0_f32; 7];
        for (i, (&d, &s)) in drawn.iter().zip(seen).enumerate() {
            let x = usize_f32(i) - centre;
            for (sum, term) in sums
                .iter_mut()
                .zip([d, s, d * d, s * s, d * s, d * x, s * x])
            {
                *sum += term;
            }
        }
        let [d, s, dd, ss, ds, dx, sx] = sums;
        // Both without their mean and trend.
        let cross = ds - d * s / n - dx * sx / places;
        let drawn = (dd - d * d / n - dx * dx / places).max(1e-3);
        let seen = (ss - s * s / n - sx * sx / places).max(1e-3);
        let gain = (cross / drawn).max(1e-3);
        let rise = (sx - gain * dx) / places * centre;
        let middle = (s - gain * d) / n;
        let residual = 1. - cross.max(0.) * cross / (drawn * seen);
        Self::straight(gain, [middle - rise, middle + rise], residual)
    }

    /// One gain and base, from the samples of `spans` alone.
    pub(crate) fn level(drawn: &[f32], seen: &[f32], spans: &[Range<usize>]) -> Self {
        let samples = || spans.iter().cloned().flatten();
        let sum = |term: &dyn Fn(usize) -> f32| samples().map(term).sum::<f32>();
        let n = usize_f32(samples().count());
        let (d, s) = (sum(&|i| drawn[i]), sum(&|i| seen[i]));
        let gain = (sum(&|i| drawn[i] * seen[i]) - d * s / n)
            / (sum(&|i| drawn[i] * drawn[i]) - d * d / n);
        let gain = gain.max(1.);
        Self::straight(gain, [(s - gain * d) / n; 2], 1.)
    }

    /// The light with so many `bases` that explains the `samples` of the row best. `ties` say
    /// how much neighbouring gains and bases are drawn together.
    pub(crate) fn new(
        drawn: &[f32],
        seen: &[f32],
        samples: impl Iterator<Item = usize>,
        ties: [f32; 2],
        bases: usize,
    ) -> Self {
        const N: usize = GAINS + FINE;
        let n = usize_f32(seen.len());
        let mut system = System::<N>::EMPTY;
        for i in samples {
            let (dark, seen) = (drawn[i], seen[i]);
            let t = usize_f32(i) / (n - 1.);
            let (g, second) = between(t, GAINS);
            let (b, other) = between(t, bases);
            let b = GAINS + b;
            let row = [
                (g, dark * (1. - second)),
                (g + 1, dark * second),
                (b, 1. - other),
                (b + 1, other),
            ];
            for (k, &(x, factor)) in row.iter().enumerate() {
                system.right[x] += factor * seen;
                for &(y, other) in &row[..=k] {
                    system.matrix[x][y] += factor * other;
                }
            }
        }
        for (range, tie) in [0..GAINS, GAINS..GAINS + bases].into_iter().zip(ties) {
            let strength = tie * n / usize_f32(range.len());
            for i in range.start..range.end - 1 {
                system.matrix[i][i] += strength;
                system.matrix[i + 1][i + 1] += strength;
                system.matrix[i + 1][i] -= strength;
            }
        }
        let Some(found) = system.solve(1e-5, 1e-6) else {
            return Self::NONE;
        };
        let mean = seen.iter().sum::<f32>() / n;
        let mut light = Self {
            gain: from_fn(|i| found[i]),
            base: from_fn(|i| found[GAINS + i]),
            bases,
            variation: seen.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n + 1e-6,
            residual: 1.,
        };
        let most = light.gain.into_iter().fold(0., f32::max);
        if light.gain.iter().any(|&g| g <= MIN_GAIN * most) {
            return Self::NONE;
        }
        light.residual = light.left(drawn, seen, 0..seen.len());
        light
    }

    /// Share of the row's variation left in the samples `range`.
    pub(crate) fn left(&self, drawn: &[f32], seen: &[f32], range: Range<usize>) -> f32 {
        let last = usize_f32(seen.len() - 1);
        let count = usize_f32(range.len());
        let left = range.map(|i| {
            let (gain, base) = self.at(usize_f32(i) / last);
            (seen[i] - gain * drawn[i] - base).powi(2)
        });
        left.sum::<f32>() / count / self.variation
    }

    /// How much the row changes with the drawing in the samples `range`, as a share of the gain.
    pub(crate) fn contrast(&self, drawn: &[f32], seen: &[f32], range: Range<usize>) -> f32 {
        let last = usize_f32(seen.len() - 1);
        let count = usize_f32(range.len());
        let mean = |row: &[f32]| row[range.clone()].iter().sum::<f32>() / count;
        let means = [mean(drawn), mean(seen)];
        let (mut change, mut expected) = (0., 1e-6);
        for i in range {
            let dark = drawn[i] - means[0];
            change += (seen[i] - means[1]) * dark;
            expected += self.at(usize_f32(i) / last).0 * dark * dark;
        }
        change / expected
    }

    /// Gain and base at a share `t` of the row.
    pub(crate) fn at(&self, t: f32) -> (f32, f32) {
        let (g, second) = between(t, GAINS);
        let (b, other) = between(t, self.bases);
        (
            self.gain[g] + second * (self.gain[g + 1] - self.gain[g]),
            self.base[b] + other * (self.base[b + 1] - self.base[b]),
        )
    }

    /// The darkness of the row in this light.
    pub(crate) fn normalized(&self, seen: &[f32]) -> Vec<f32> {
        let last = usize_f32(seen.len() - 1);
        let dark = |(i, seen): (usize, &f32)| {
            let (gain, base) = self.at(usize_f32(i) / last);
            (seen - base) / gain
        };
        seen.iter().enumerate().map(dark).collect()
    }
}
