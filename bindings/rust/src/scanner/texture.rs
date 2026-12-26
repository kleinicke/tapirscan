//! Periodic-texture evidence from original pixels.
//!
//! Stripes, rings, checkerboards and similar repeating patterns contain many parallel
//! edges, so the localizers box them and the retail decoders search them for symbols.
//! Every linear symbology mixes element widths and needs quiet zones, which such textures
//! lack. These tests sample source luminance along a box's scan axis and recognize two
//! cases: a box whose bar and space widths repeat or whose rows show different bars (no
//! symbol can be read there), and a read whose pattern continues through both quiet zones
//! without staying constant along its bars. Both follow the bars in the direction their
//! own pixels show, so perspective and shear keep printed symbols.
use crate::Format;
use crate::multiformat::numeric::{f64_isize, f64_usize, isize_f64, usize_f64};
use crate::scanner::{Gray, Quad};

mod boxes;
pub(crate) use boxes::texture_proposal;

/// Distance between profile samples along the scan axis, in pixels.
const STEP: f64 = 0.5;
/// Longest sampled profile; longer axes are sampled more coarsely.
const MAX_SAMPLES: usize = 8192;
/// Longest box side, in image diagonals, that the tests examine. Larger or non-finite boxes
/// come from no localizer; they are kept untested rather than sampled without bound.
const MAX_EXTENT: f64 = 4.;

/// Length of `(x, y)`. A square root is exact in IEEE arithmetic, while `hypot` comes from
/// the platform's math library: native and WASM builds then measure identical lengths and
/// take identical sample counts.
fn norm(x: f64, y: f64) -> f64 {
    (x * x + y * y).sqrt()
}

/// Whether every corner of `q` is finite and every side at most `MAX_EXTENT` image diagonals.
fn measurable(image: Gray<'_>, q: &Quad) -> bool {
    let (width, height) = (usize_f64(image.width), usize_f64(image.height));
    let limit = MAX_EXTENT * (width * width + height * height).sqrt();
    q.iter().flatten().all(|v| v.is_finite())
        && (0..4).all(|i| {
            let (a, b) = (q[i], q[(i + 1) % 4]);
            norm(b[0] - a[0], b[1] - a[1]) <= limit
        })
}

/// Center line of a box whose first edge runs across the bars.
struct Axis {
    origin: [f64; 2],
    /// Unit vector along the scan axis.
    across: [f64; 2],
    /// Unit vector along the bars.
    along: [f64; 2],
    length: f64,
}

impl Axis {
    fn of(q: &Quad) -> Self {
        let mid = |p: [f64; 2], r: [f64; 2]| [f64::midpoint(p[0], r[0]), f64::midpoint(p[1], r[1])];
        let (origin, end) = (mid(q[0], q[3]), mid(q[1], q[2]));
        let length = norm(end[0] - origin[0], end[1] - origin[1]);
        let across = if length > 0. {
            [(end[0] - origin[0]) / length, (end[1] - origin[1]) / length]
        } else {
            [1., 0.]
        };
        let side = [
            (q[3][0] - q[0][0] + q[2][0] - q[1][0]) / 2.,
            (q[3][1] - q[0][1] + q[2][1] - q[1][1]) / 2.,
        ];
        let height = norm(side[0], side[1]);
        let along = if height >= 1. {
            [side[0] / height, side[1] / height]
        } else {
            [-across[1], across[0]]
        };
        Self {
            origin,
            across,
            along,
            length,
        }
    }

    /// Luminance every `step` pixels from `from` to `to` (fractions of the length) on the
    /// line `offset` pixels along the bars; positions outside the image are `None`.
    fn sample(
        &self,
        image: Gray<'_>,
        offset: f64,
        (from, to): (f64, f64),
        step: f64,
        out: &mut Vec<Option<f64>>,
    ) {
        out.clear();
        let count = f64_usize(((to - from) * self.length / step).ceil().max(0.));
        for i in 0..count {
            let d = from * self.length + usize_f64(i) * step;
            let x = self.origin[0] + self.across[0] * d + self.along[0] * offset;
            let y = self.origin[1] + self.across[1] * d + self.along[1] * offset;
            out.push(image.level_inside(x, y));
        }
    }

    /// The whole axis like [`Self::sample`], on the line `offset` pixels along bars whose
    /// direction follows `fan` (see [`Fan`]).
    fn sample_fan(
        &self,
        image: Gray<'_>,
        offset: f64,
        fan: &[[f64; 2]],
        step: f64,
        out: &mut Vec<Option<f64>>,
    ) {
        out.clear();
        let count = f64_usize((self.length / step).ceil().max(0.));
        for i in 0..count {
            let d = usize_f64(i) * step;
            let t = fan_tangent(fan, d / self.length);
            // The bars direction turned by the angle whose tangent is `t`.
            let norm = (1. + t * t).sqrt();
            let bar = [
                (self.along[0] - self.along[1] * t) / norm,
                (self.along[1] + self.along[0] * t) / norm,
            ];
            let x = self.origin[0] + self.across[0] * d + bar[0] * offset;
            let y = self.origin[1] + self.across[1] * d + bar[1] * offset;
            out.push(image.level_inside(x, y));
        }
    }

    /// Tangent of the angle of `v` against the bars direction of the box (infinite for a
    /// perpendicular `v`). Bar directions have no sign, and the tangent has none either.
    /// Directions are kept as tangents, without trigonometric functions, so that native and
    /// WASM builds sample identical positions.
    fn tangent_to_along(&self, v: [f64; 2]) -> f64 {
        let cross = self.along[0] * v[1] - self.along[1] * v[0];
        let dot = self.along[0] * v[0] + self.along[1] * v[1];
        if dot == 0. {
            f64::INFINITY
        } else {
            cross / dot
        }
    }
}

/// The bar direction along a read: knots of (position along the axis as a fraction of its
/// length, tangent of the bar angle against the read's sides), with the tangent linear
/// between knots and constant beyond the first and the last. Converging bars of a
/// perspective fan change the tangent linearly along the axis.
type Fan = Vec<[f64; 2]>;

/// The tangent of `fan` at the fraction `t` of the axis.
fn fan_tangent(fan: &[[f64; 2]], t: f64) -> f64 {
    let Some(next) = fan.iter().position(|knot| knot[0] > t) else {
        return fan.last().map_or(0., |knot| knot[1]);
    };
    if next == 0 {
        return fan[0][1];
    }
    let ([t0, a0], [t1, a1]) = (fan[next - 1], fan[next]);
    a0 + (a1 - a0) * (t - t0) / (t1 - t0)
}

/// Run lengths, in samples, of a profile split at a moving mean of `2 * window + 1`
/// samples with hysteresis. Run boundaries are the interpolated crossings of the mean;
/// the first and last partial runs are dropped. Returns whether the first run is dark
/// and the spread between the profile's 5th and 95th percentiles.
fn runs(profile: &[f64], window: usize, out: &mut Vec<f64>) -> (bool, f64) {
    out.clear();
    let n = profile.len();
    if n < 3 {
        return (false, 0.);
    }
    let mut sorted = profile.to_vec();
    let high = *sorted.select_nth_unstable_by(n * 19 / 20, f64::total_cmp).1;
    let low = *sorted.select_nth_unstable_by(n / 20, f64::total_cmp).1;
    let contrast = high - low;
    let hysteresis = 0.08 * contrast;
    let mut prefix = Vec::with_capacity(n + 1);
    prefix.push(0.);
    for v in profile {
        prefix.push(prefix[prefix.len() - 1] + v);
    }
    let mut state: Option<bool> = None;
    let mut first_dark = false;
    let mut start: Option<f64> = None;
    let mut previous = 0.;
    let mut crossing = 0.;
    for (i, v) in profile.iter().enumerate() {
        let lo = i.saturating_sub(window);
        let hi = (i + window + 1).min(n);
        let delta = v - (prefix[hi] - prefix[lo]) / usize_f64(hi - lo);
        if i > 0 && (delta > 0.) != (previous > 0.) {
            crossing = usize_f64(i) - delta / (delta - previous);
        }
        previous = delta;
        let next = if delta > hysteresis {
            Some(true)
        } else if delta < -hysteresis {
            Some(false)
        } else {
            None
        };
        if let Some(light) = next
            && state != Some(light)
        {
            if state.is_some() {
                if let Some(start) = start {
                    out.push(crossing - start);
                } else {
                    first_dark = !light;
                }
                start = Some(crossing);
            }
            state = Some(light);
        }
    }
    (first_dark, contrast)
}

/// Mean absolute luminance step between adjacent samples; `None` when fewer than half
/// of the positions lie inside the image.
fn activity(samples: &[Option<f64>]) -> Option<f64> {
    let mut total = 0.;
    let mut steps = 0;
    for pair in samples.windows(2) {
        if let [Some(a), Some(b)] = pair {
            total += (a - b).abs();
            steps += 1;
        }
    }
    (steps > 0 && steps * 2 >= samples.len()).then(|| total / usize_f64(steps))
}

/// Pearson correlation of `a`, which starts at sample `offset` of `b`, and `b` displaced by
/// `lag` samples, over positions present in both.
fn correlation(a: &[Option<f64>], b: &[Option<f64>], offset: usize, lag: isize) -> Option<f64> {
    let (mut sa, mut sb, mut saa, mut sbb, mut sab, mut n) = (0., 0., 0., 0., 0., 0_usize);
    for (i, x) in a.iter().enumerate() {
        let Some(j) = (i + offset).checked_add_signed(lag) else {
            continue;
        };
        if let (Some(x), Some(Some(y))) = (x, b.get(j)) {
            sa += x;
            sb += y;
            saa += x * x;
            sbb += y * y;
            sab += x * y;
            n += 1;
        }
    }
    if n < 8 {
        return None;
    }
    let n = usize_f64(n);
    let va = saa - sa * sa / n;
    let vb = sbb - sb * sb / n;
    (va > 0. && vb > 0.).then(|| (sab - sa * sb / n) / (va * vb).sqrt())
}

/// Margin activity, relative to the symbol interior, at which a read lacks quiet zones.
const BUSY_MARGINS: f64 = 0.6;
/// Narrow element width, in samples: the fifth-smallest share of a profile's run widths
/// (zero without runs).
fn narrow_width(widths: &[f64]) -> f64 {
    if widths.is_empty() {
        return 0.;
    }
    let mut sorted = widths.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[sorted.len() / 5]
}

/// Correlation along the bars below which the pattern is two-dimensional.
const INCONSISTENT_BARS: f64 = 0.35;
/// Largest bar slant against the read's sides that the shifted lines may be aligned for
/// (the tangent, about 20 degrees), and the spacing of the slants tried.
const SLANT: f64 = 0.36;
const SLANT_STEP: f64 = 0.04;
/// Share of adjacent runs with similar widths at which the profile is a smooth
/// periodic or chirped texture.
const REGULAR_RUNS: f64 = 0.85;

/// Bar slant (tangent against the read's sides) below which a fan adds nothing to the
/// slants that [`consistent_shifts`] tries.
const FAN_MIN: f64 = 0.06;
/// Remaining slant (tangent) tried around a followed bar direction.
const FAN_SLANT: f64 = 0.08;
/// Windows along the read in which [`bar_windows`] measures the bar direction.
const FAN_WINDOWS: usize = 8;
/// Gradient coherence (0 for no preferred direction, 1 for parallel edges) a window needs to
/// show a bar direction.
const FAN_COHERENCE: f64 = 0.4;
/// Largest bar slant against the read's sides that [`bar_fan`] reports (the tangent of 50
/// degrees).
const FAN_LIMIT: f64 = 1.19;

/// Whether each pair of lines shifted along the bars (`shifted`, two per distance) holds the
/// center line's pattern at one shared slant up to `slant` (tangent): the lines shift sideways
/// in proportion to their distance, within `lag` samples.
fn consistent_shifts(
    center: &[Option<f64>],
    shifted: &[(f64, Vec<Option<f64>>)],
    slant: f64,
    lag: isize,
    step: f64,
) -> bool {
    let steps = f64_isize((slant / SLANT_STEP).round());
    let slants = || (0..=steps).flat_map(|k| if k == 0 { vec![0] } else { vec![-k, k] });
    slants().any(|k| {
        let slant = isize_f64(k) * SLANT_STEP;
        shifted.chunks(2).all(|pair| {
            let mut best: Option<f64> = None;
            for (offset, line) in pair {
                let middle = f64_isize((slant * offset / step).round());
                for l in middle - lag..=middle + lag {
                    if let Some(c) = correlation(center, line, 0, l) {
                        best = Some(best.map_or(c, |b| b.max(c)));
                    }
                }
            }
            // Lines outside the image or on flat surroundings give no evidence.
            best.is_none_or(|b| b >= INCONSISTENT_BARS)
        })
    })
}

/// The dominant bar direction of `FAN_WINDOWS` windows along a read, on three lines (its
/// center and a quarter of its height to either side): (position along the read as a
/// fraction of its length, tangent against the read's sides, weight) of each window whose
/// gradients have a dominant direction.
fn bar_windows(image: Gray<'_>, axis: &Axis, height: f64) -> Vec<(f64, f64, f64)> {
    let (right, bottom) = (usize_f64(image.width - 1), usize_f64(image.height - 1));
    let lum = |x: f64, y: f64| {
        (x >= 1. && y >= 1. && x <= right - 1. && y <= bottom - 1.)
            .then(|| image.bilinear_level(x, y))
    };
    let mut windows = Vec::new();
    let per_window = 0.9 / usize_f64(FAN_WINDOWS);
    let points = f64_usize((per_window * axis.length).max(1.)).min(MAX_SAMPLES / FAN_WINDOWS);
    for w in 0..FAN_WINDOWS {
        let (mut xx, mut xy, mut yy) = (0., 0., 0.);
        let from = 0.05 + usize_f64(w) * per_window;
        for i in 0..points {
            let d = (from + per_window * usize_f64(i) / usize_f64(points)) * axis.length;
            for offset in [-0.25, 0., 0.25] {
                let x = axis.origin[0] + axis.across[0] * d + axis.along[0] * offset * height;
                let y = axis.origin[1] + axis.across[1] * d + axis.along[1] * offset * height;
                if let (Some(l), Some(r), Some(u), Some(b)) = (
                    lum(x - 1., y),
                    lum(x + 1., y),
                    lum(x, y - 1.),
                    lum(x, y + 1.),
                ) {
                    let (gx, gy) = (r - l, b - u);
                    xx += gx * gx;
                    xy += gx * gy;
                    yy += gy * gy;
                }
            }
        }
        let energy = xx + yy;
        let spread = ((xx - yy) * (xx - yy) + 4. * xy * xy).sqrt();
        if energy <= 0. || spread < FAN_COHERENCE * energy {
            continue;
        }
        // The dominant gradient (cos, sin) at half the angle of (xx - yy, 2 xy); bars run
        // perpendicular to it.
        let cos2 = (xx - yy) / spread;
        let gradient = [
            f64::midpoint(1., cos2).sqrt(),
            ((1. - cos2) / 2.).max(0.).sqrt().copysign(xy),
        ];
        windows.push((
            from + per_window / 2.,
            axis.tangent_to_along([-gradient[1], gradient[0]]),
            spread,
        ));
    }
    windows
}

/// The bar direction a read's pixels show (see [`bar_windows`]), as a line fitted to the
/// windows' tangents along the read. `None` when the edges have no dominant direction in a
/// quarter of the windows (a two-dimensional pattern) or turn beyond `FAN_LIMIT`.
fn bar_fan(windows: &[(f64, f64, f64)]) -> Option<Fan> {
    // Slants near 90 degrees would wrap; such a read crosses no bars.
    if windows.len() * 4 < FAN_WINDOWS * 3 || windows.iter().any(|f| f.1.abs() > FAN_LIMIT) {
        return None;
    }
    let total: f64 = windows.iter().map(|f| f.2).sum();
    let mean_t = windows.iter().map(|f| f.0 * f.2).sum::<f64>() / total;
    let mean_a = windows.iter().map(|f| f.1 * f.2).sum::<f64>() / total;
    let (mut st, mut sta) = (0., 0.);
    for (t, a, w) in windows {
        st += w * (t - mean_t) * (t - mean_t);
        sta += w * (t - mean_t) * (a - mean_a);
    }
    let slope = if st > 0. { sta / st } else { 0. };
    let fan = [mean_a - slope * mean_t, mean_a + slope * (1. - mean_t)];
    (fan[0].abs().max(fan[1].abs()) <= FAN_LIMIT).then(|| vec![[0., fan[0]], [1., fan[1]]])
}

/// The bar direction of each window (see [`bar_windows`]) when a read crosses differently
/// oriented bars along its length (a symbol crossed obliquely between stripes of another
/// direction), which no fitted line follows: a knot per window. `None` when the fitted
/// `fan` follows every window within `2 * FAN_SLANT`, or without a fitted fan.
fn bar_steps(windows: &[(f64, f64, f64)], fan: Option<&Fan>) -> Option<Fan> {
    let fan = fan?;
    windows
        .iter()
        .any(|w| (w.1 - fan_tangent(fan, w.0)).abs() > 2. * FAN_SLANT)
        .then(|| windows.iter().map(|w| [w.0, w.1]).collect())
}

/// Whether a read's pattern is constant along its bars: lines shifted along them on both
/// sides hold the center line's pattern (see [`consistent_shifts`]); `module` is the
/// narrow element width in pixels.
fn constant_along_bars(
    image: Gray<'_>,
    axis: &Axis,
    q: &Quad,
    center: &[Option<f64>],
    module: f64,
    step: f64,
) -> bool {
    let length = axis.length;
    let span = |offset: f64, out: &mut Vec<Option<f64>>| {
        axis.sample(image, offset, (0., 1.), step, out);
    };
    let lag = f64_isize(((length / 250.).max(0.5) / step).ceil());
    // Two shifts in an irrational ratio (a periodic texture can repeat at one of them), and
    // a tenth of the length: printed bars are taller than that on at least one side. Rows
    // of stacked symbols and DataBar Expanded are only a few dozen modules tall, so shifts
    // of one to two and a half narrow elements are also tried: a two-dimensional texture
    // changes within its own cells.
    let shift = (length / 40.).max(2.5);
    let sets = [
        [shift, shift * 1.618, (length / 10.).max(shift * 2.6)],
        [module, module * 1.618, module * 2.5],
    ];
    let height =
        norm(q[3][0] - q[0][0], q[3][1] - q[0][1]).min(norm(q[2][0] - q[1][0], q[2][1] - q[1][1]));
    let sides = [
        axis.tangent_to_along([q[3][0] - q[0][0], q[3][1] - q[0][1]]),
        axis.tangent_to_along([q[2][0] - q[1][0], q[2][1] - q[1][1]]),
    ];
    let windows = bar_windows(image, axis, height);
    let fan = bar_fan(&windows);
    let steps = bar_steps(&windows, fan.as_ref());
    let fans = [
        sides
            .iter()
            .all(|t| t.is_finite())
            .then(|| vec![[0., sides[0]], [1., sides[1]]]),
        fan,
        steps,
    ];
    let consistent = sets.iter().any(|distances| {
        if distances[0] < 1. {
            return false;
        }
        let mut shifted: Vec<(f64, Vec<Option<f64>>)> = Vec::new();
        for distance in distances {
            for direction in [-1., 1.] {
                let mut line = Vec::new();
                span(direction * distance, &mut line);
                shifted.push((direction * distance, line));
            }
        }
        // The decoder's box may not follow slanted bars, which then shift sideways in
        // proportion to the distance. A texture matches at no slant up to `SLANT` on all
        // distances at once.
        consistent_shifts(center, &shifted, SLANT, lag, step)
            // Perspective turns the bars along the symbol, and a sheared symbol's read band
            // can cross its bars obliquely. Follow the bar direction that the read's sides
            // give at both ends, and the one its own pixels show (a texture without one
            // direction, such as a checkerboard, shows none).
            || fans
                .iter()
                .flatten()
                .filter(|fan| fan.iter().any(|knot| knot[1].abs() >= FAN_MIN))
                .any(|fan| {
                    for (offset, line) in &mut shifted {
                        axis.sample_fan(image, *offset, fan, step, line);
                    }
                    consistent_shifts(center, &shifted, FAN_SLANT, lag, step)
                })
    });
    // The read line of a stacked symbol can run along the separator between two rows; the
    // bars of either row are then constant along themselves beside the line.
    consistent
        || (module >= 1.
            && [-1., 1.].into_iter().any(|side| {
                let mut lines: Vec<(f64, Vec<Option<f64>>)> = Vec::new();
                for factor in [1.618, 2.5, 4.] {
                    let mut line = Vec::new();
                    span(side * factor * module, &mut line);
                    lines.push((side * factor * module, line));
                }
                let reference = lines.remove(0);
                let shifted: Vec<(f64, Vec<Option<f64>>)> = lines
                    .into_iter()
                    .flat_map(|(offset, line)| {
                        let relative = offset - reference.0;
                        [(relative, line.clone()), (relative, line)]
                    })
                    .collect();
                consistent_shifts(&reference.1, &shifted, SLANT, lag, step)
            }))
}

/// True when a linear read is a texture: its pattern continues through both quiet zones
/// at the interior's activity, and either changes along the bars (a two-dimensional
/// pattern such as a checkerboard; see [`constant_along_bars`]) or repeats similar widths
/// run after run on the read line and beside it (stripes, rings and zone plates). Every
/// printed linear symbol is constant along its bars and mixes narrow and wide elements.
pub(crate) fn texture_read(image: Gray<'_>, q: &Quad) -> bool {
    if !measurable(image, q) {
        return false;
    }
    let axis = Axis::of(q);
    let length = axis.length;
    if length < 16. {
        return false;
    }
    let step = STEP.max(length / usize_f64(MAX_SAMPLES));
    let mut samples = Vec::new();
    let span = |from: f64, to: f64, offset: f64, out: &mut Vec<Option<f64>>| {
        axis.sample(image, offset, (from, to), step, out);
    };
    span(0.05, 0.95, 0., &mut samples);
    let Some(interior) = activity(&samples).filter(|a| *a > 0.) else {
        return false;
    };
    span(-0.12, -0.02, 0., &mut samples);
    let left = activity(&samples);
    span(1.02, 1.12, 0., &mut samples);
    let right = activity(&samples);
    let (Some(left), Some(right)) = (left, right) else {
        return false;
    };
    if left.min(right) < BUSY_MARGINS * interior {
        return false;
    }
    let mut center = Vec::new();
    span(0., 1., 0., &mut center);
    let profile: Vec<f64> = center.iter().flatten().copied().collect();
    let mut widths = Vec::new();
    let window = f64_usize((length / 30. / step).max(4.));
    runs(&profile, window, &mut widths);
    let module = narrow_width(&widths) * step;
    if !constant_along_bars(image, &axis, q, &center, module, step) {
        return true;
    }
    let regular = |widths: &[f64]| {
        widths.len() >= 8
            && usize_f64(
                widths
                    .windows(2)
                    .filter(|p| p[0].max(p[1]) <= 1.35 * p[0].min(p[1]))
                    .count(),
            ) >= REGULAR_RUNS * usize_f64(widths.len() - 1)
    };
    if !regular(&widths) {
        return false;
    }
    // The separator of a stacked symbol alternates single modules; the rows beside it do not.
    module < 1.
        || [-1., 1.].into_iter().all(|side| {
            span(0., 1., side * 2.5 * module, &mut samples);
            let profile: Vec<f64> = samples.iter().flatten().copied().collect();
            let mut beside = Vec::new();
            runs(&profile, window, &mut beside);
            beside.len() < 8 || regular(&beside)
        })
}

/// Module width, in pixels, up to which [`uneven_bars`] tests a short retail read: wider
/// ones leave the decoder no room to read a symbol into other bars.
const UNEVEN_MODULE: f64 = 1.75;
/// Modules of an ITF symbol of one digit pair.
const ITF_PAIR_MODULES: f64 = 25.;
/// Slant (tangent) of the bars of such a short symbol against its box, up to which its lines
/// are aligned: a scan line can cross them at 45 degrees and more.
const ITF_SLANT: f64 = 1.3;
/// Least activity in each third of a line beside it, relative to its own.
const ITF_BUSY: f64 = 0.25;
/// Height of a box against its length up to which [`uneven_bars`] tests it. The tall bars
/// of a postal symbol are at most a quarter as tall as the read is long.
const UNEVEN_HEIGHT: f64 = 0.27;
/// Height of a box against its length below which it counts as flat.
const FLAT: f64 = 0.1;
/// Correlation below which two lines show different bars.
const DIFFERENT_BARS: f64 = 0.6;

/// Whether a short read lies on bars that change along themselves. A line
/// through the upper half of a height-modulated postal symbol (POSTNET, PLANET) sees only
/// its tall bars, whose irregular gaps can pass for a UPC-E or EAN-8 of about a pixel per
/// module. Such a read is small and low for its length, and either the
/// lines a quarter of its height to either side of its center show different bars, or the
/// lines just beyond a long side are as busy as the read line with different bars. Printed
/// retail bars are taller and keep their pattern over their height, and what lies beyond
/// them (digits, quiet paper) is not as busy as the bars.
///
/// One or two rows of modules in a 2D code can look like an ITF symbol of one digit pair at
/// any size. The rows beyond them show other bars, too.
pub(crate) fn uneven_bars(image: Gray<'_>, q: &Quad, format: Format) -> bool {
    // The longest symbol to test and the distances beyond the long sides of the box at which
    // to look for other bars, in pixels, and the slant of the bars against the box.
    let (longest, beyond, slant) = match format {
        Format::Upce => (UNEVEN_MODULE * 51., [2., 4.], SLANT),
        Format::Ean8 => (UNEVEN_MODULE * 67., [2., 4.], SLANT),
        Format::Itf => {
            let module = Axis::of(q).length / ITF_PAIR_MODULES;
            (f64::INFINITY, [module, 2.5 * module], ITF_SLANT)
        }
        _ => return false,
    };
    if !measurable(image, q) {
        return false;
    }
    let axis = Axis::of(q);
    let length = axis.length;
    let height =
        norm(q[3][0] - q[0][0], q[3][1] - q[0][1]).min(norm(q[2][0] - q[1][0], q[2][1] - q[1][1]));
    if length < 16. || length > longest || height > UNEVEN_HEIGHT * length {
        return false;
    }
    let step = STEP.max(length / usize_f64(MAX_SAMPLES));
    let line = |offset: f64| {
        let mut samples = Vec::new();
        axis.sample(image, offset, (0., 1.), step, &mut samples);
        samples
    };
    // Bars slanted against the box shift sideways in proportion to the distance.
    let agreement = |a: &[Option<f64>], b: &[Option<f64>], distance: f64| {
        let lag = f64_isize((slant * distance / step).ceil()) + 1;
        (-lag..=lag)
            .filter_map(|l| correlation(a, b, 0, l))
            .reduce(f64::max)
    };
    let center = line(0.);
    let Some(busy) = activity(&center).filter(|a| *a > 0.) else {
        return false;
    };
    // An ITF digit pair is read from rows that agree, so they say nothing about it.
    if format != Format::Itf
        && agreement(&line(-height / 4.), &line(height / 4.), height / 2.)
            .is_some_and(|c| c < DIFFERENT_BARS)
    {
        return true;
    }
    let other_bars = |side: f64, beyond: f64| {
        let distance = height / 2. + beyond;
        let outside = line(side * distance);
        // The box of a slanted label ends beside its bars, where a 2D code goes on.
        let goes_on = |part: &[Option<f64>]| activity(part).is_some_and(|a| a >= ITF_BUSY * busy);
        let is_full = || outside.chunks(outside.len().div_ceil(3)).all(goes_on);
        activity(&outside).is_some_and(|a| a >= BUSY_MARGINS * busy)
            && (format != Format::Itf || is_full())
            && agreement(&center, &outside, distance).is_some_and(|c| c < DIFFERENT_BARS)
    };
    // A flat box may lie in the band of tall bars alone: either distance then shows them.
    let flat = height < FLAT * length;
    [-1., 1.].into_iter().any(|side| {
        if flat {
            beyond.into_iter().any(|beyond| other_bars(side, beyond))
        } else {
            beyond.into_iter().all(|beyond| other_bars(side, beyond))
        }
    })
}

/// Modules searched beside a Pharmacode for another bar: two bars lost to glare or a
/// scratch leave a gap of about ten, the next bar is up to three wide, and light follows.
const BESIDE: f64 = 14.;

/// How often `levels` get darker by `ripple` and lighter by as much again.
fn bars_seen(levels: &[f64], ripple: f64) -> usize {
    let (mut inside, mut extreme, mut count) = (false, f64::NEG_INFINITY, 0);
    for &level in levels {
        if inside {
            extreme = extreme.min(level);
            if level > extreme + ripple {
                (inside, extreme) = (false, level);
                count += 1;
            }
        } else {
            extreme = extreme.max(level);
            if level < extreme - ripple {
                (inside, extreme) = (true, level);
            }
        }
    }
    count
}

/// Whether the Pharmacode of `bars` in `q` is only a part of one, which goes on after a gap:
/// it has no start or stop to tell. An edge of the paper is no bar, as no light follows.
pub(crate) fn goes_on(image: Gray<'_>, q: &Quad, bars: &[bool]) -> bool {
    /// Lines averaged, and samples per module.
    const LINES: usize = 9;
    const SAMPLES: usize = 2;
    /// The greatest and least share of the contrast by which bars are taken to differ from
    /// the spaces; blur leaves little of narrow ones.
    const RIPPLE: [f64; 2] = [0.36, 0.02];
    if !measurable(image, q) {
        return false;
    }
    let axis = Axis::of(q);
    let modules = bars
        .iter()
        .map(|&wide| if wide { 5. } else { 3. })
        .sum::<f64>()
        - 2.;
    let height = norm(q[3][0] - q[0][0], q[3][1] - q[0][1]);
    let reach = BESIDE / modules;
    // Half pixels, or finer where a module has less than four.
    let fine = f64_usize((axis.length / modules / (STEP * usize_f64(SAMPLES))).ceil()).max(1);
    let step = axis.length / modules / usize_f64(SAMPLES * fine);
    let mut line = Vec::new();
    let mut sum: Vec<Option<f64>> = Vec::new();
    for i in 0..LINES {
        let offset = height * (usize_f64(i) / usize_f64(LINES - 1) - 0.5) / 2.;
        axis.sample(image, offset, (-reach, 1. + reach), step, &mut line);
        sum.resize(line.len(), Some(0.));
        for (sum, level) in sum.iter_mut().zip(&line) {
            *sum = sum.zip(*level).map(|(a, b)| a + b);
        }
    }
    let scale = 1. / usize_f64(LINES * fine);
    let levels: Vec<Option<f64>> = sum
        .chunks_exact(fine)
        .map(|levels| {
            levels
                .iter()
                .copied()
                .sum::<Option<f64>>()
                .map(|sum| sum * scale)
        })
        .collect();
    let part = |beside: f64| -> Vec<f64> {
        let from = f64_usize((BESIDE - beside) * usize_f64(SAMPLES)).min(levels.len() / 2);
        let part = levels[from..levels.len() - from].iter();
        part.flatten().copied().collect()
    };
    let (symbol, around) = (part(1.), part(BESIDE));
    // The ground beside a label can be much darker than its bars.
    let darkest = symbol.iter().copied().fold(f64::INFINITY, f64::min);
    let contrast = symbol.iter().copied().fold(0., f64::max) - darkest;
    // Bars beside are as clear as those of the symbol, or a little less.
    std::iter::successors(Some(RIPPLE[0]), |ripple| Some(ripple * 0.85))
        .take_while(|&ripple| ripple > RIPPLE[1])
        .map(|ripple| ripple * contrast)
        .find(|&ripple| bars_seen(&symbol, ripple) >= bars.len())
        .is_some_and(|ripple| bars_seen(&around, ripple * 2. / 3.) > bars.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::gray_ean;
    use crate::multiformat::numeric::f64_u8;

    pub(super) fn render(width: usize, height: usize, pixel: impl Fn(f64, f64) -> f64) -> Vec<u8> {
        (0..width * height)
            .map(|i| f64_u8(pixel(usize_f64(i % width), usize_f64(i / width)).clamp(0., 255.)))
            .collect()
    }

    pub(super) fn view(data: &[u8], width: usize, height: usize) -> Gray<'_> {
        Gray {
            data,
            width,
            height,
        }
    }

    pub(super) fn checkerboard(cell: usize) -> impl Fn(f64, f64) -> f64 {
        move |x, y| {
            if (f64_usize(x) / cell + f64_usize(y) / cell).is_multiple_of(2) {
                0.
            } else {
                255.
            }
        }
    }

    /// An EAN-13 symbol (`4006381333931`) with 3-pixel modules and full quiet zones; returns
    /// the pixels and the symbol's polygon.
    pub(super) fn ean13() -> (Vec<u8>, usize, usize, Quad) {
        let bits = gray_ean::encode(&[4, 0, 0, 6, 3, 8, 1, 3, 3, 3, 9, 3, 1]);
        let (width, height, left, top) = (400, 200, 50., 40.);
        let data = render(width, height, |x, y| {
            let module = ((x - left) / 3.).floor();
            if (top..top + 120.).contains(&y)
                && (0. ..95.).contains(&module)
                && bits[f64_usize(module)] > 0.5
            {
                20.
            } else {
                235.
            }
        });
        let quad = [
            [left, top],
            [left + 285., top],
            [left + 285., top + 120.],
            [left, top + 120.],
        ];
        (data, width, height, quad)
    }

    #[test]
    fn tall_bars_of_a_postal_symbol_are_uneven_and_retail_bars_are_not() {
        // Bars every 2.5 pixels from y = 40 to 52; every bar outside `tall` ends at y = 48,
        // as the short bars of a PLANET symbol do.
        let bars = |tall: fn(usize) -> bool| {
            render(160, 100, move |x, y| {
                let at = (x - 40.) / 2.5;
                let bar = f64_usize(at.floor().max(0.));
                let inked = (0. ..60.).contains(&(x - 40.))
                    && at.fract() < 0.5
                    && (40. ..if tall(bar) { 52. } else { 48. }).contains(&y);
                if inked { 20. } else { 235. }
            })
        };
        let quad = |top: f64, bottom: f64| [[40., top], [100., top], [100., bottom], [40., bottom]];
        let postal = bars(|bar| bar % 5 < 2 || bar % 7 == 3);
        let image = view(&postal, 160, 100);
        // The whole symbol, and a line in the band of the tall bars alone.
        assert!(uneven_bars(image, &quad(40., 52.), Format::Upce));
        assert!(uneven_bars(image, &quad(49.5, 51.5), Format::Upce));
        // Too large for a symbol to be a misread of small bars.
        let wide = [[10., 40.], [150., 40.], [150., 52.], [10., 52.]];
        assert!(!uneven_bars(image, &wide, Format::Upce));
        let retail = bars(|_| true);
        let image = view(&retail, 160, 100);
        assert!(!uneven_bars(image, &quad(40., 52.), Format::Upce));
        assert!(!uneven_bars(image, &quad(43., 50.), Format::Upce));
        // Taller than the tall bars of a postal symbol of that length.
        assert!(!uneven_bars(
            view(&postal, 160, 100),
            &quad(36., 56.),
            Format::Upce
        ));
    }

    #[test]
    fn bars_of_two_rows_of_modules_are_uneven_and_those_of_a_label_are_not() {
        // The bars of an ITF "50" from y = 40 on, with other modules above and below.
        let bars = [1, 1, 1, 1, 2, 1, 1, 1, 2, 2, 1, 2, 1, 1, 2, 1, 1];
        let is_dark = |x: usize| {
            let mut end = 0;
            let bar = bars.iter().position(|width| {
                end += width;
                x < end
            });
            bar.is_some_and(|bar| bar % 2 == 0)
        };
        let code = |bottom: f64| {
            render(200, 120, move |x, y| {
                let (column, row) = ((x - 40.) / 4., y / 4.);
                let inside = (0. ..25.).contains(&column) && (20. ..100.).contains(&y);
                let (column, row) = (f64_usize(column.max(0.)), f64_usize(row));
                let inked = if (40. ..bottom).contains(&y) {
                    is_dark(column)
                } else {
                    (column + row) % 2 == 0
                };
                if inside && inked { 20. } else { 235. }
            })
        };
        let quad = [[40., 41.], [136., 41.], [136., 47.], [40., 47.]];
        let rows = code(48.);
        assert!(uneven_bars(view(&rows, 200, 120), &quad, Format::Itf));
        let label = code(80.);
        let middle = quad.map(|[x, y]| [x, y + 14.]);
        assert!(!uneven_bars(view(&label, 200, 120), &middle, Format::Itf));
        // A low label alone on its paper, crossed at a slant.
        let low = render(200, 120, |x, y| {
            let column = (x - 40.) / 4.;
            let is_bar = (40. ..56.).contains(&y) && column >= 0. && is_dark(f64_usize(column));
            if is_bar { 20. } else { 235. }
        });
        let across = [[45., 68.], [128., 28.], [130., 32.], [47., 72.]];
        assert!(!uneven_bars(view(&low, 200, 120), &across, Format::Itf));
    }

    #[test]
    fn a_pharmacode_goes_on_if_another_bar_follows_a_gap() {
        // Four pixels per module; the bars are blurred by `blur` modules.
        let picture = |bars: &[(f64, f64)], blur: f64| {
            render(320, 60, |x, _| {
                let dark = |&(from, to): &(f64, f64)| {
                    let left_of = |edge: f64| 1. / (1. + ((edge - x / 4.) * 1.7 / blur).exp());
                    left_of(from) - left_of(to)
                };
                220. - 180. * bars.iter().map(dark).sum::<f64>()
            })
        };
        // Narrow, wide, narrow and narrow bars from the module 30 on.
        let symbol = [(30., 31.), (33., 36.), (38., 39.), (41., 42.)];
        let read = [false, true, false, false];
        let quad = [[120., 5.], [168., 5.], [168., 55.], [120., 55.]];
        for blur in [0.2, 0.6, 0.9] {
            for (beside, more) in [
                // One and two bars lost to glare in front of the next.
                (vec![(47., 48.)], true),
                (vec![(20., 21.)], true),
                (vec![(52., 55.)], true),
                // Paper, its edge on a dark ground on both sides, and print farther away.
                (vec![], false),
                (vec![(-9., 25.), (46., 99.)], false),
                (vec![(58., 59.), (7., 8.)], false),
            ] {
                let bars = [&symbol[..], &beside].concat();
                let image = picture(&bars, blur);
                let found = goes_on(view(&image, 320, 60), &quad, &read);
                assert_eq!(found, more, "{blur} {beside:?}");
            }
        }
        // Another bar in weak print on a label, whose ground is much darker than the bars.
        let ground = [(-9., 18.), (54., 99.)];
        let image = picture(&[&symbol[..], &[(47., 48.)]].concat(), 0.6);
        let dark = picture(&ground, 0.2);
        let weak = image.iter().zip(&dark).map(|(&bars, &ground)| {
            let print = 150 + bars / 4;
            print.min(ground)
        });
        let weak: Vec<u8> = weak.collect();
        assert!(goes_on(view(&weak, 320, 60), &quad, &read));
        // The image ends at the symbol.
        let image = picture(&symbol, 0.6);
        let cut: Vec<u8> = image
            .chunks(320)
            .flat_map(|line| &line[116..172])
            .copied()
            .collect();
        let quad = quad.map(|[x, y]| [x - 116., y]);
        assert!(!goes_on(view(&cut, 56, 60), &quad, &read));
    }

    #[test]
    fn huge_and_non_finite_boxes_are_kept_untested() {
        // Such boxes once sampled up to usize::MAX points (1e9-pixel boxes took seconds).
        let data = render(640, 480, checkerboard(5));
        let image = view(&data, 640, 480);
        let start = std::time::Instant::now();
        for size in [1e5, 1e9, 1e300, f64::INFINITY, f64::NAN] {
            let quads = [
                [[0., 0.], [size, 0.], [size, 100.], [0., 100.]],
                [[0., 0.], [100., 0.], [100., size], [0., size]],
                [[-size, -size], [size, -size], [size, size], [-size, size]],
            ];
            for quad in quads {
                assert!(!texture_read(image, &quad), "{quad:?}");
            }
        }
        // A box of four image diagonals is still tested, with bounded work.
        let long = [[-1000., 200.], [2200., 200.], [2200., 280.], [-1000., 280.]];
        let _ = texture_read(image, &long);
        assert!(start.elapsed().as_secs_f64() < 2., "{:?}", start.elapsed());
    }

    #[test]
    fn checkerboard_false_reads_are_textures() {
        // A reader once read EAN-13 and EAN-8 along these slanted lines of 5- and 2-pixel
        // checkerboards (shifted by whole periods).
        let data = render(640, 480, checkerboard(5));
        let quad = [[134., 137.], [490., 320.], [490., 327.], [134., 143.]];
        assert!(texture_read(view(&data, 640, 480), &quad));
        let data = render(300, 200, checkerboard(2));
        let quad = [[68., 42.], [146., 78.], [123., 97.], [50., 63.]];
        assert!(texture_read(view(&data, 300, 200), &quad));
    }

    #[test]
    fn zone_plate_false_read_is_a_texture() {
        // A reader once read DataBar along this vertical line of a 1080p zone plate.
        let data = render(1920, 1080, |x, y| {
            127.5 + 127.5 * (((x - 960.).powi(2) + (y - 540.).powi(2)) / 2000.).cos()
        });
        let quad = [[1481., 246.], [1481., 824.], [1475., 824.], [1475., 246.]];
        assert!(texture_read(view(&data, 1920, 1080), &quad));
    }

    #[test]
    fn printed_symbols_are_not_textures() {
        let (data, width, height, quad) = ean13();
        let image = view(&data, width, height);
        assert!(!texture_read(image, &quad));
        // A thin read band is no texture either.
        let band = [[50., 98.], [335., 98.], [335., 102.], [50., 102.]];
        assert!(!texture_read(image, &band));
    }

    /// Modules of the EAN-13 symbol `4006381333931` (1 for a bar).
    pub(super) fn ean_bits() -> [f32; 95] {
        gray_ean::encode(&[4, 0, 0, 6, 3, 8, 1, 3, 3, 3, 9, 3, 1])
    }

    /// Luminance of a symbol module.
    pub(super) fn module(bits: &[f32], index: f64) -> Option<f64> {
        (0. ..95.).contains(&index).then(|| {
            if bits[f64_usize(index)] > 0.5 {
                20.
            } else {
                235.
            }
        })
    }

    /// Deterministic per-pixel noise, for surroundings without quiet zones.
    fn noise(x: f64, y: f64) -> f64 {
        let k = f64_usize(x)
            .wrapping_mul(7919)
            .wrapping_add(f64_usize(y).wrapping_mul(104_729))
            .wrapping_mul(2_654_435_761)
            % 1_000_003;
        usize_f64(k % 256)
    }

    #[test]
    fn fanned_and_sheared_reads_are_not_textures() {
        let bits = ean_bits();
        // Bars converging to a point 350 pixels above the read band (22 degrees at both
        // ends), in noise without quiet zones (a Smart Engines crop lost its EAN-13 so).
        let data = render(600, 300, |x, y| {
            let u = 300. + (x - 300.) * 350. / (y + 200.);
            (40. ..260.)
                .contains(&y)
                .then(|| module(&bits, ((u - 157.) / 3.).floor()))
                .flatten()
                .unwrap_or_else(|| noise(x, y))
        });
        let band = [[157., 147.], [442., 147.], [442., 153.], [157., 153.]];
        let image = view(&data, 600, 300);
        let fan = bar_fan(&bar_windows(image, &Axis::of(&band), 6.)).unwrap();
        let (start, end) = (fan[0][1], fan[1][1]);
        assert!(
            start * end < 0. && start.abs().min(end.abs()) > 0.3,
            "{fan:?}"
        );
        assert!(!texture_read(image, &band));
        // Vertical bars of a symbol sheared along a 45-degree read band (a DataBar Expanded
        // atlas image).
        let data = render(400, 400, |x, y| {
            ((y - (400. - x)).abs() < 40.)
                .then(|| module(&bits, ((x - 60.) / 3.).floor()))
                .flatten()
                .unwrap_or_else(|| noise(x, y))
        });
        let band = [[60., 340.], [345., 55.], [347.8, 57.8], [62.8, 342.8]];
        assert!(!texture_read(view(&data, 400, 400), &band));
    }

    #[test]
    fn oblique_read_between_stripes_is_not_a_texture() {
        // A reader once read a DataBar Expanded symbol with horizontal bars on vertical stripes along a
        // 45-degree band that leaves the symbol into the stripes at both ends: the band
        // crosses bars of two directions, which no fitted fan follows.
        let bits = ean_bits();
        let stripes = elements(300, 5);
        let data = render(600, 600, |x, y| {
            (220. ..380.)
                .contains(&x)
                .then(|| module(&bits, ((y - 100.) / 4.).floor()))
                .flatten()
                .unwrap_or(if dark(&stripes, 0., 2., x) == Some(true) {
                    20.
                } else {
                    235.
                })
        });
        let band = [[120., 160.], [480., 520.], [476., 524.], [116., 164.]];
        let image = view(&data, 600, 600);
        let windows = bar_windows(image, &Axis::of(&band), 5.66);
        assert!(bar_steps(&windows, bar_fan(&windows).as_ref()).is_some());
        assert!(!texture_read(image, &band));
    }

    /// Element widths, in modules, of a deterministic symbol-like sequence.
    pub(super) fn elements(count: usize, seed: usize) -> Vec<usize> {
        (0..count)
            .map(|i| 1 + (i * 7919 + seed * 104_729) * 2_654_435_761 % 1_000_003 % 4)
            .collect()
    }

    /// Whether the column `x` lies in a dark element of `elements` drawn from `left` with
    /// `module`-pixel modules (`None` outside them).
    pub(super) fn dark(elements: &[usize], left: f64, module: f64, x: f64) -> Option<bool> {
        let mut edge = left;
        for (i, &e) in elements.iter().enumerate() {
            let next = edge + usize_f64(e) * module;
            if (edge..next).contains(&x) {
                return Some(i % 2 == 0);
            }
            edge = next;
        }
        None
    }

    #[test]
    fn short_and_stacked_reads_are_not_textures() {
        // DataBar Expanded is 34 modules tall over hundreds of modules, without quiet zones:
        // lines a tenth of its length from the read line leave the symbol.
        let row = elements(120, 1);
        let shade = |d: Option<bool>| d.map(|d| if d { 20. } else { 235. });
        let data = render(600, 200, |x, y| {
            (66. ..134.)
                .contains(&y)
                .then(|| shade(dark(&row, 60., 2., x)))
                .flatten()
                .unwrap_or_else(|| noise(x, y))
        });
        let band = [[60., 98.], [540., 98.], [540., 102.], [60., 102.]];
        assert!(!texture_read(view(&data, 600, 200), &band));
        // A stacked symbol read along the separator of single modules between its rows.
        let below = elements(120, 2);
        let data = render(600, 200, |x, y| {
            let symbol = if (40. ..96.).contains(&y) {
                dark(&row, 60., 4., x)
            } else if (96. ..100.).contains(&y) {
                ((60. ..540.).contains(&x)).then(|| f64_usize(x / 4.).is_multiple_of(2))
            } else if (100. ..156.).contains(&y) {
                dark(&below, 60., 4., x)
            } else {
                None
            };
            shade(symbol).unwrap_or_else(|| noise(x, y))
        });
        let band = [[60., 95.], [540., 95.], [540., 101.], [60., 101.]];
        assert!(!texture_read(view(&data, 600, 200), &band));
    }
}

#[cfg(test)]
mod percentile_reuse_tests {
    use super::{runs, usize_f64};

    #[test]
    fn returned_contrast_matches_profile_percentiles() {
        for len in [0, 1, 2, 3, 19, 20, 21, 40] {
            let profile: Vec<_> = (0..len).map(|i| usize_f64(i % 7) / 4.).collect();
            let mut sorted = profile.clone();
            sorted.sort_by(f64::total_cmp);
            let expected = if len < 3 {
                0.
            } else {
                sorted[len * 19 / 20] - sorted[len / 20]
            };
            let mut widths = vec![99.];
            let (first_dark, contrast) = runs(&profile, 6, &mut widths);
            assert_eq!(contrast.to_bits(), expected.to_bits());
            if len < 3 {
                assert!(!first_dark);
                assert_eq!(widths, [] as [f64; 0]);
            }
        }
    }
}
