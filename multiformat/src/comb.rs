//! Postal symbols read from gray levels where their bars merge. Bars a module or
//! so wide, or blurred, join into one long component in every threshold image
//! (a [`Comb`]), but the bands that only some bars cross still darken and
//! lighten with them: above the short bars of a two-state symbol, and above and
//! below the tracker of a four-state one.
use crate::formats::{PLANET, POSTNET};
use crate::four_state::{Bar, Comb, Row};
use crate::numeric::{f64_f32, f64_usize, usize_f64};
use crate::postnet::{decode_planet, decode_postnet};

/// Least gap between the lightest tall bar and the darkest short bar in a band
/// that only some bars cross, as a fraction of the ink contrast. Two-state
/// symbols read at a quarter or more; other long components that happened to
/// check stayed below a sixth.
const SEPARATION: f64 = 0.2;
/// Least ratio of ink in the band every bar crosses to ink in a band only some
/// bars cross, across the comb. Symbols show 1.6 or more.
const DENSITY: f64 = 1.4;
/// [`DENSITY`] for four-state symbols, whose ascender and descender bands each
/// carry about half the bars: they show 1.7 or more, while three in five other
/// long dark shapes that reach this test stay below.
const FOUR_STATE_DENSITY: f64 = 1.55;
/// Least spread of the darkness along the tracker, over its mean. Merged
/// four-state bars showed 0.03 or more; half the other long dark shapes that
/// reach this test, such as edges and rules, are more even.
const MIN_VARIATION: f64 = 0.02;
/// Sample spacing along a comb, in pixels.
const STEP: f64 = 0.5;

/// Darkness of `gray` at image point `p`, bilinear between pixel centres and
/// clamped to the frame.
fn darkness(gray: &[u8], [width, height]: [usize; 2], p: [f64; 2]) -> f64 {
    let x = (p[0] - 0.5).clamp(0., usize_f64(width - 1));
    let y = (p[1] - 0.5).clamp(0., usize_f64(height - 1));
    let (left, top) = (f64_usize(x), f64_usize(y));
    let (right, bottom) = ((left + 1).min(width - 1), (top + 1).min(height - 1));
    let (fx, fy) = (x - usize_f64(left), y - usize_f64(top));
    let value = |column: usize, row: usize| f64::from(gray[row * width + column]);
    let upper = value(left, top) * (1. - fx) + value(right, top) * fx;
    let lower = value(left, bottom) * (1. - fx) + value(right, bottom) * fx;
    255. - (upper * (1. - fy) + lower * fy)
}

/// `from`, `from + step`, ... up to `to`.
fn steps(from: f64, to: f64, step: f64) -> impl Iterator<Item = f64> + Clone {
    (0..)
        .map(move |i| from + step * f64::from(i))
        .take_while(move |&x| x <= to)
}

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = values.fold((0., 0.), |(sum, n), x| (sum + x, n + 1.));
    sum / f64::max(n, 1.)
}

/// The index range around `start` where `values` stay above `threshold`.
fn span(values: &[f64], start: usize, threshold: f64) -> (usize, usize) {
    let (mut lo, mut hi) = (start, start);
    while lo > 0 && values[lo - 1] > threshold {
        lo -= 1;
    }
    while hi + 1 < values.len() && values[hi + 1] > threshold {
        hi += 1;
    }
    (lo, hi)
}

/// The image around a comb in its own frame: `u` along the axis, `v` up from it.
struct Frame<'a> {
    gray: &'a [u8],
    size: [usize; 2],
    comb: &'a Comb,
}

/// A symbol's extent across its comb, `v0` to `v1`, and its ink in the upper
/// quarter, the middle fifth and the lower quarter of that, above the paper.
struct Across {
    v0: f64,
    v1: f64,
    upper: f64,
    middle: f64,
    lower: f64,
}

impl Frame<'_> {
    fn point(&self, u: f64, v: f64) -> [f64; 2] {
        let ([cx, cy], [ax, ay]) = (self.comb.centre, self.comb.axis);
        [cx + u * ax + v * ay, cy + u * ay - v * ax]
    }

    fn at(&self, u: f64, v: f64) -> f64 {
        darkness(self.gray, self.size, self.point(u, v))
    }

    /// The symbol is the dark span around the middle of the profile across the
    /// comb, bounded where it falls most of the way to the paper.
    fn across(&self) -> Option<Across> {
        let (half, width) = (self.comb.length / 2., self.comb.width);
        let vs: Vec<f64> = steps(-1.2 * width, 1.2 * width, (width / 16.).max(STEP)).collect();
        let along = steps(-0.8 * half, 0.8 * half, (half / 20.).max(1.));
        let profile: Vec<f64> = vs
            .iter()
            .map(|&v| mean(along.clone().map(|u| self.at(u, v))))
            .collect();
        let paper = profile.iter().copied().fold(f64::MAX, f64::min);
        let middle = (0..vs.len())
            .filter(|&i| vs[i].abs() <= width / 2.)
            .max_by(|&i, &j| profile[i].total_cmp(&profile[j]))?;
        let (lo, hi) = span(&profile, middle, paper + 0.3 * (profile[middle] - paper));
        let (v0, v1) = (vs[lo], vs[hi]);
        let tall = v1 - v0;
        if tall < 4. {
            return None;
        }
        let ink = |from: f64, to: f64| {
            mean(
                (lo..=hi)
                    .filter(|&i| (v0 + from * tall..=v0 + to * tall).contains(&vs[i]))
                    .map(|i| profile[i]),
            ) - paper
        };
        Some(Across {
            v0,
            v1,
            upper: ink(0.75, 1.),
            middle: ink(0.4, 0.6),
            lower: ink(0., 0.25),
        })
    }

    /// Darkness along the comb every [`STEP`] out to a little past its ends, in
    /// the bands from `bands` fractions of the symbol height below its top,
    /// where `below_top` maps such a fraction to `v`. Read along `sign * u`.
    fn bands<const N: usize>(
        &self,
        sign: f64,
        below_top: impl Fn(f64) -> f64,
        bands: [[f64; 2]; N],
    ) -> (f64, [Vec<f64>; N]) {
        let reach = 1.2 * self.comb.length / 2. + 3.;
        let rs: Vec<f64> = steps(-reach, reach, STEP).collect();
        let profiles = bands.map(|[from, to]| {
            rs.iter()
                .map(|&r| {
                    let step = if to > from { (to - from) / 2. } else { 1. };
                    mean(steps(from, to, step).map(|f| self.at(sign * r, below_top(f))))
                })
                .collect()
        });
        (rs[0], profiles)
    }
}

/// Darkness along a comb in reading order, every [`STEP`] from `start`: in a
/// band that only some bars cross (`top`) and in the band every bar crosses.
struct Bands<'a> {
    start: f64,
    top: &'a [f64],
    all: &'a [f64],
}

impl Bands<'_> {
    /// Linear interpolation of `profile` at `r`, scaled from `light` to `ink`.
    fn sample(&self, profile: &[f64], r: f64, [light, ink]: [f64; 2]) -> f64 {
        let x = ((r - self.start) / STEP).clamp(0., usize_f64(profile.len() - 1));
        let i = f64_usize(x).min(profile.len() - 2);
        let f = x - usize_f64(i);
        (profile[i] * (1. - f) + profile[i + 1] * f - light) / (ink - light)
    }

    fn position(&self, i: usize) -> f64 {
        self.start + STEP * usize_f64(i)
    }

    /// Candidate positions of the outer edges of the end bars of a comb `half` its
    /// length long, and the paper and ink levels. The band every bar crosses is
    /// dark between them: smoothed over about a pitch (`radius` pixels) when the
    /// bars stand apart, and as it is when blur joins them, since smoothing can
    /// join them to ink beyond.
    fn ends(&self, radius: f64, half: f64) -> Option<(Vec<[f64; 2]>, [f64; 2])> {
        let all = self.all;
        let radius = f64_usize(radius / STEP).max(1);
        let smooth: Vec<f64> = (0..all.len())
            .map(|i| {
                mean(
                    all[i.saturating_sub(radius)..(i + radius + 1).min(all.len())]
                        .iter()
                        .copied(),
                )
            })
            .collect();
        let centre = (0..all.len()).find(|&i| self.position(i) >= 0.)?;
        let mut inner: Vec<f64> = (0..all.len())
            .filter(|&i| self.position(i).abs() <= 0.8 * half)
            .map(|i| smooth[i])
            .collect();
        if inner.is_empty() {
            return None;
        }
        let middle = inner.len() / 2;
        let level = *inner.select_nth_unstable_by(middle, f64::total_cmp).1;
        let floor = smooth.iter().copied().fold(f64::MAX, f64::min);
        let (first, last) = span(&smooth, centre, floor + 0.5 * (level - floor));
        let mut dark = all[first..=last].to_vec();
        dark.sort_by(f64::total_cmp);
        let ink = dark[dark.len() * 9 / 10];
        let mut tops = self.top[first..=last].to_vec();
        tops.sort_by(f64::total_cmp);
        let light = tops[tops.len() / 20];
        if ink - light < 10. {
            return None;
        }
        let edge = floor + 0.5 * (ink - floor);
        let mut ends = Vec::new();
        if let (Some(start), Some(end)) = (
            (first.saturating_sub(radius)..=first + radius).find(|&i| all[i] > edge),
            (last.saturating_sub(radius)..=(last + radius).min(all.len() - 1))
                .rev()
                .find(|&i| all[i] > edge),
        ) {
            ends.push([self.position(start), self.position(end)]);
        }
        let floor = all.iter().copied().fold(f64::MAX, f64::min);
        let (start, end) = span(all, centre, floor + 0.5 * (level - floor));
        let joined = [self.position(start), self.position(end)];
        if start < end && !ends.contains(&joined) {
            ends.push(joined);
        }
        Some((ends, [light, ink]))
    }

    /// Bar centres of `bars` bars between ends near `[r0, r1]`: each end as found
    /// and half a pixel in or out. Centres where the band every bar crosses is
    /// not dark are skipped, as are pitches outside `pitch`.
    fn placements(
        &self,
        ends: &[[f64; 2]],
        bars: usize,
        pitch: std::ops::RangeInclusive<f64>,
        levels: [f64; 2],
    ) -> impl Iterator<Item = ([f64; 2], Vec<f64>)> {
        let offsets = [-0.5, 0., 0.5];
        let count = usize_f64(bars);
        ends.iter()
            .flat_map(move |&[r0, r1]| {
                offsets
                    .into_iter()
                    .flat_map(move |d0| offsets.map(|d1| [r0 + d0, r1 + d1]))
            })
            .filter_map(move |[e0, e1]| {
                let step = (e1 - e0) / (count - 0.5);
                if !pitch.contains(&step) {
                    return None;
                }
                let centres: Vec<f64> = (0..bars)
                    .map(|i| e0 + step * (0.25 + usize_f64(i)))
                    .collect();
                centres
                    .iter()
                    .all(|&r| self.sample(self.all, r, levels) >= 0.4)
                    .then_some(([e0, e1], centres))
            })
    }
}

/// Standard deviation of `profile`, sampled every [`STEP`] from `start`, over
/// its mean within `reach` of the middle.
fn variation(profile: &[f64], start: f64, reach: f64) -> f64 {
    let inner: Vec<f64> = (0..profile.len())
        .filter(|&i| (start + STEP * usize_f64(i)).abs() <= reach)
        .map(|i| profile[i])
        .collect();
    let m = mean(inner.iter().copied());
    mean(inner.iter().map(|x| (x - m) * (x - m))).sqrt() / m.max(1.)
}

/// Length of the span around the middle of `profile`, sampled every [`STEP`]
/// from `start`, where it stays darker than halfway from its lightest sample
/// to its median.
fn dark_length(profile: &[f64], start: f64) -> f64 {
    let Some(centre) = (0..profile.len()).find(|&i| start + STEP * usize_f64(i) >= 0.) else {
        return 0.;
    };
    let mut sorted = profile.to_vec();
    let middle = sorted.len() / 2;
    let level = *sorted.select_nth_unstable_by(middle, f64::total_cmp).1;
    let floor = profile.iter().copied().fold(f64::MAX, f64::min);
    let (first, last) = span(profile, centre, floor + 0.5 * (level - floor));
    STEP * usize_f64(last - first)
}

/// Tilts in degrees about a row's axis for the combs along it: a short row gives
/// the axis only roughly, and a degree off leaves a symbol's band over its length.
const TILTS: [f64; 5] = [0., -1., 1., -2., 2.];
/// Least span along a row, as a fraction of the longest of its tilts, for a comb.
/// Tilted off the symbol, the band leaves it before its end; such a short span read
/// a part of a KIX symbol, which has no check character.
const SPAN_KEEP: f64 = 0.9;

/// Combs along a row of `bars` evenly spaced bars (its `polygon`), out to where
/// the band every bar crosses turns light: the symbol of which the row is a part,
/// when its other bars broke up in the threshold image. One for each of the
/// [`TILTS`] whose span is long enough ([`SPAN_KEEP`]), longest first.
#[must_use]
pub fn along_row(gray: &[u8], size: [usize; 2], polygon: &[[f32; 2]; 4], bars: usize) -> Vec<Comb> {
    let p = polygon.map(|q| q.map(f64::from));
    let along = [p[1][0] - p[0][0], p[1][1] - p[0][1]];
    let length = along[0].hypot(along[1]);
    if length < 4. || bars < 2 {
        return Vec::new();
    }
    let axis = [along[0] / length, along[1] / length];
    let height = [p[3][0] - p[0][0], p[3][1] - p[0][1]];
    let width = (height[0] * axis[1] - height[1] * axis[0]).abs();
    let centre = [
        (p[0][0] + p[1][0] + p[2][0] + p[3][0]) / 4.,
        (p[0][1] + p[1][1] + p[2][1] + p[3][1]) / 4.,
    ];
    let pitch = length / usize_f64(bars);
    // The longest symbols have 78 bars, and the row may be at either end.
    let reach = 80. * pitch;
    let mut out = Vec::new();
    for tilt in TILTS {
        let (sin, cos) = f64::to_radians(tilt).sin_cos();
        let axis = [axis[0] * cos - axis[1] * sin, axis[0] * sin + axis[1] * cos];
        let probe = Comb {
            centre,
            axis,
            length,
            width,
        };
        let frame = Frame {
            gray,
            size,
            comb: &probe,
        };
        let Some(across) = frame.across() else {
            continue;
        };
        let tall = across.v1 - across.v0;
        let band = if across.middle >= across.upper.max(across.lower) {
            [0.4, 0.6]
        } else if across.lower > across.upper {
            [0.05, 0.25]
        } else {
            [0.75, 0.95]
        };
        let rs: Vec<f64> = steps(-reach, reach, STEP).collect();
        let profile: Vec<f64> = rs
            .iter()
            .map(|&r| mean(steps(band[0], band[1], 0.1).map(|f| frame.at(r, across.v0 + f * tall))))
            .collect();
        let radius = f64_usize(pitch / STEP).max(1);
        let smooth: Vec<f64> = (0..profile.len())
            .map(|i| {
                mean(
                    profile[i.saturating_sub(radius)..(i + radius + 1).min(profile.len())]
                        .iter()
                        .copied(),
                )
            })
            .collect();
        let Some(middle) = rs.iter().position(|&r| r >= 0.) else {
            continue;
        };
        let mut inner: Vec<f64> = (0..rs.len())
            .filter(|&i| rs[i].abs() <= length / 2.)
            .map(|i| smooth[i])
            .collect();
        if inner.is_empty() {
            continue;
        }
        let half = inner.len() / 2;
        let level = *inner.select_nth_unstable_by(half, f64::total_cmp).1;
        let floor = smooth.iter().copied().fold(f64::MAX, f64::min);
        let (lo, hi) = span(&smooth, middle, floor + 0.5 * (level - floor));
        let (r0, r1) = (rs[lo], rs[hi]);
        if r1 - r0 < length {
            continue;
        }
        let point = frame.point(f64::midpoint(r0, r1), f64::midpoint(across.v0, across.v1));
        out.push(Comb {
            centre: point,
            axis,
            length: r1 - r0,
            width: tall,
        });
    }
    let longest = out.iter().map(|c| c.length).fold(0., f64::max);
    out.retain(|c| c.length >= SPAN_KEEP * longest);
    out.sort_by(|a, b| b.length.total_cmp(&a.length));
    out
}

/// The postal row of `comb` read from gray levels: two-state if `mask` holds
/// POSTNET or PLANET, else four-state of one of `lengths` that `read` accepts.
#[must_use]
pub fn row(
    gray: &[u8],
    size: [usize; 2],
    comb: &Comb,
    mask: u64,
    lengths: &[Length],
    read: &mut dyn FnMut(&Row) -> bool,
) -> Option<Row> {
    let frame = Frame { gray, size, comb };
    let across = frame.across()?;
    two_state(&frame, &across, mask).or_else(|| {
        if lengths.is_empty() {
            None
        } else {
            four_state(&frame, &across, lengths, read)
        }
    })
}

/// The gap from the lightest dark bar down to the darkest light one, given
/// which bars are dark.
fn gap(values: &[f64], dark: &[bool]) -> f64 {
    let (mut lightest_dark, mut darkest_light) = (f64::MAX, f64::MIN);
    for (&value, &is_dark) in values.iter().zip(dark) {
        if is_dark {
            lightest_dark = lightest_dark.min(value);
        } else {
            darkest_light = darkest_light.max(value);
        }
    }
    lightest_dark - darkest_light
}

/// Which bars are dark, `per_group` of each `group` bars from `offset`, and
/// the rest by the midpoint between the dark and the light ones of the groups.
/// Also the [`gap`].
fn rank(values: &[f64], offset: usize, group: usize, per_group: usize) -> (Vec<bool>, f64) {
    let mut dark = vec![false; values.len()];
    let groups = (values.len() - offset) / group;
    let inside = offset..offset + groups * group;
    for (k, chunk) in values[inside.clone()].chunks(group).enumerate() {
        let mut order: Vec<usize> = (0..group).collect();
        order.sort_by(|&i, &j| chunk[j].total_cmp(&chunk[i]));
        for &i in &order[..per_group] {
            dark[offset + group * k + i] = true;
        }
    }
    let (mut lightest_dark, mut darkest_light) = (f64::MAX, f64::MIN);
    for i in inside.clone() {
        if dark[i] {
            lightest_dark = lightest_dark.min(values[i]);
        } else {
            darkest_light = darkest_light.max(values[i]);
        }
    }
    let threshold = f64::midpoint(lightest_dark, darkest_light);
    for (i, d) in dark.iter_mut().enumerate() {
        if !inside.contains(&i) {
            *d = values[i] > threshold;
        }
    }
    let separation = gap(values, &dark);
    (dark, separation)
}

/// Which bars are dark: those above the widest gap in `values` that leaves a
/// fifth of the bars on either side. Also that gap.
fn split(values: &[f64]) -> (Vec<bool>, f64) {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let least = sorted.len().div_ceil(5);
    let Some(k) = (least..=sorted.len() - least)
        .max_by(|&i, &j| (sorted[i] - sorted[i - 1]).total_cmp(&(sorted[j] - sorted[j - 1])))
    else {
        return (vec![false; values.len()], f64::MIN);
    };
    let threshold = f64::midpoint(sorted[k], sorted[k - 1]);
    let dark: Vec<bool> = values.iter().map(|&v| v > threshold).collect();
    (dark, sorted[k] - sorted[k - 1])
}

/// The POSTNET or PLANET row of `comb` read from gray levels, or `None`. For
/// each symbol length in `mask` and a few placements of the end bars, the
/// darkness above the short bars at each bar ranks the bars; the tall ones of
/// each digit, two in POSTNET and three in PLANET, must stand [`SEPARATION`]
/// above every short one and the digits must check.
fn two_state(frame: &Frame, across: &Across, mask: u64) -> Option<Row> {
    let comb = frame.comb;
    if mask & (POSTNET | PLANET) == 0 {
        return None;
    }
    // Zint draws bars a sixth of the tall height apart and USPS about a third:
    // symbols run 5 to 27 bar heights long, less when blur adds to the height.
    if !(4.5..=32.).contains(&(comb.length / (across.v1 - across.v0))) {
        return None;
    }
    // The short bars fill the side they align to; the other holds tall bars only.
    let short_up = across.upper > across.lower;
    if across.upper.max(across.lower) < DENSITY * across.upper.min(across.lower).max(1.) {
        return None;
    }
    let (v0, v1) = (across.v0, across.v1);
    let tall = v1 - v0;
    // Read along `-axis` when the short bars lie up, so that they hang down.
    let sign = if short_up { -1. } else { 1. };
    let below_top = |f: f64| {
        if short_up {
            v0 + f * tall
        } else {
            v1 - f * tall
        }
    };
    let (start, [top, all]) = frame.bands(sign, below_top, [[0.1, 0.4], [0.65, 0.95]]);
    let bands = Bands {
        start,
        top: &top,
        all: &all,
    };
    let (ends, levels) = bands.ends(0.2 * tall, comb.length / 2.)?;
    let mut best: Option<(f64, Vec<Bar>, [f64; 2])> = None;
    for (bars, planet) in [
        (32, false),
        (52, false),
        (62, false),
        (62, true),
        (72, true),
    ] {
        if mask & if planet { PLANET } else { POSTNET } == 0 {
            continue;
        }
        for ([e0, e1], centres) in bands.placements(&ends, bars, 1.6..=f64::MAX, levels) {
            let values: Vec<f64> = centres
                .iter()
                .map(|&r| bands.sample(&top, r, levels))
                .collect();
            // The frame bars are tall; each digit's five bars sit between them.
            let (mut is_tall, _) = rank(&values, 1, 5, if planet { 3 } else { 2 });
            is_tall[0] = true;
            is_tall[bars - 1] = true;
            let separation = gap(&values, &is_tall);
            if separation < SEPARATION || best.as_ref().is_some_and(|b| b.0 >= separation) {
                continue;
            }
            let row: Vec<Bar> = is_tall
                .iter()
                .map(|&t| if t { Bar::Full } else { Bar::Descender })
                .collect();
            let decode = if planet {
                decode_planet
            } else {
                decode_postnet
            };
            if decode(&row).is_some() {
                best = Some((separation, row, [e0, e1]));
            }
        }
    }
    let (_, bars, [e0, e1]) = best?;
    let corner = |r: f64, f: f64| frame.point(sign * r, below_top(f)).map(f64_f32);
    Some(Row {
        bars,
        polygon: [
            corner(e0, 0.),
            corner(e1, 0.),
            corner(e1, 1.),
            corner(e0, 1.),
        ],
        open: false,
        two_state: true,
    })
}

/// A four-state symbol length in bars, and for formats whose characters are
/// four bars with two ascenders and two descenders, where the first starts.
pub type Length = (usize, Option<usize>);

/// The four-state row of `comb` read from gray levels that `read` accepts, or
/// `None`. For each of `lengths` and a few placements of the end bars, the
/// darkness above and below the tracker at each bar sorts out ascenders and
/// descenders; both must stand [`SEPARATION`] apart from the bars without.
fn four_state(
    frame: &Frame,
    across: &Across,
    lengths: &[Length],
    read: &mut dyn FnMut(&Row) -> bool,
) -> Option<Row> {
    let comb = frame.comb;
    let (v0, v1) = (across.v0, across.v1);
    let tall = v1 - v0;
    // Royal Mail and KIX symbols run from 3 heights long (two characters) up;
    // Intelligent Mail is about 17. Every bar crosses the tracker and about
    // half of them each other band.
    if !(3.0..=40.).contains(&(comb.length / tall))
        || across.middle < FOUR_STATE_DENSITY * across.upper.max(across.lower).max(1.)
    {
        return None;
    }
    let below_top = |f: f64| v1 - f * tall;
    // The tracker is dark from end to end, and seen through the merged bars it
    // still varies a little: other long dark shapes are mostly even or broken.
    let (start, [line]) = frame.bands(1., below_top, [[0.5, 0.5]]);
    if variation(&line, start, 0.4 * comb.length) < MIN_VARIATION
        || dark_length(&line, start) < 0.7 * comb.length
    {
        return None;
    }
    let (_, [top, middle, bottom]) =
        frame.bands(1., below_top, [[0.08, 0.28], [0.42, 0.58], [0.72, 0.92]]);
    let bands = Bands {
        start,
        top: &top,
        all: &middle,
    };
    // Bars stand a quarter to a fifth of the symbol height apart, closer when
    // blur adds to the height.
    let (ends, levels) = bands.ends(0.1 * tall, comb.length / 2.)?;
    let pitch = (tall / 9.).max(1.6)..=tall / 2.5;
    let mut best: Option<(f64, Row)> = None;
    for &(bars, offset) in lengths {
        for ([e0, e1], centres) in bands.placements(&ends, bars, pitch.clone(), levels) {
            let classify = |profile: &[f64]| {
                let values: Vec<f64> = centres
                    .iter()
                    .map(|&r| bands.sample(profile, r, levels))
                    .collect();
                match offset {
                    Some(offset) => rank(&values, offset, 4, 2),
                    None => split(&values),
                }
            };
            let enough = |gap: f64| gap >= SEPARATION && best.as_ref().is_none_or(|b| b.0 < gap);
            let (up, up_gap) = classify(&top);
            if !enough(up_gap) {
                continue;
            }
            let (down, down_gap) = classify(&bottom);
            if !enough(down_gap) {
                continue;
            }
            let separation = up_gap.min(down_gap);
            let corner = |r: f64, f: f64| frame.point(r, below_top(f)).map(f64_f32);
            let row = Row {
                bars: up
                    .iter()
                    .zip(&down)
                    .map(|(&up, &down)| match (up, down) {
                        (true, true) => Bar::Full,
                        (true, false) => Bar::Ascender,
                        (false, true) => Bar::Descender,
                        (false, false) => Bar::Tracker,
                    })
                    .collect(),
                polygon: [
                    corner(e0, 0.),
                    corner(e1, 0.),
                    corner(e1, 1.),
                    corner(e0, 1.),
                ],
                open: false,
                two_state: false,
            };
            if read(&row) {
                best = Some((separation, row));
            }
        }
    }
    best.map(|(_, row)| row)
}
