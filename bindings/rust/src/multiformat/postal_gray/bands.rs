//! Where postal symbols may lie: long dark bands of the gray levels, whether their bars
//! show apart or not.
use crate::multiformat::blur::interpolate;
use crate::multiformat::four_state::{Piece, long_pieces};
use crate::multiformat::numeric::{
    f32_i32, f32_isize, f32_usize, f64_f32, f64_usize, i32_f32, i32_usize, isize_f32, usize_f32,
};
use std::array::from_fn;
use std::borrow::Cow;
use std::iter::successors;

/// A straight dark band: its middle, unit direction, length and height.
#[derive(Clone, Copy, Debug)]
pub(super) struct Band {
    pub centre: [f32; 2],
    pub axis: [f32; 2],
    pub length: f32,
    pub height: f32,
    /// How far fewer bars reach on both sides of the middle.
    pub reach: [f32; 2],
    /// Whether it goes on to the border of the frame.
    pub open: bool,
    /// How much lower it is at its end than in the middle, as a share: 0 if it is seen from
    /// straight ahead.
    pub slant: f32,
}

impl Band {
    /// The same band seen upside down.
    pub(super) fn turned(&self) -> Self {
        let ([from, to], axis) = (self.reach, self.axis.map(|a| -a));
        Self {
            axis,
            reach: [-to, -from],
            slant: -self.slant,
            ..*self
        }
    }

    /// Where a place on the symbol lies along the band, both in pixels from the middle and
    /// alike at the ends.
    pub(super) fn place(&self, u: f32) -> f32 {
        let half = self.length / 2.;
        half * (u + half * self.slant) / (half + self.slant * u)
    }

    /// The band as a piece.
    pub(super) fn piece(&self) -> Piece {
        Piece {
            centre: self.centre.map(f64::from),
            axis: self.axis.map(f64::from),
            length: f64::from(self.length),
            width: f64::from(self.height),
        }
    }

    /// The band with the parts that fewer bars reach.
    pub(super) fn whole(&self) -> Self {
        let [from, to] = self.reach;
        Self {
            centre: point(self.centre, self.axis, 0., f32::midpoint(from, to)),
            height: to - from,
            ..*self
        }
    }
}

/// Least height of a band in pixels, and its least contrast in gray levels.
const MIN_HEIGHT: f32 = 5.;
const MIN_CONTRAST: f32 = 6.;
/// Least length of a band, in heights and in pixels.
const MIN_ASPECT: f32 = 4.;
const MIN_LENGTH: f32 = 44.;

/// Gray levels of an image.
pub(super) struct Frame<'a> {
    pub light: Cow<'a, [u8]>,
    pub width: usize,
    pub height: usize,
}

impl<'a> Frame<'a> {
    /// The image and copies of it, each half the size of the one before.
    pub(super) fn copies(light: Cow<'a, [u8]>, [width, height]: [usize; 2]) -> Vec<Self> {
        /// Copies, and the least side of one.
        const COPIES: usize = 3;
        const MIN_SIDE: usize = 16;
        let mut frames = vec![Self {
            light,
            width,
            height,
        }];
        for k in 0..COPIES {
            let small = frames[k].half();
            if small.width.min(small.height) < MIN_SIDE {
                break;
            }
            frames.push(small);
        }
        frames
    }

    /// A copy of half the size.
    pub(super) fn half(&self) -> Self {
        let mut light = Vec::with_capacity(self.light.len() / 4);
        for pair in self.light.chunks_exact(2 * self.width) {
            let (upper, lower) = pair.split_at(self.width);
            let columns = upper
                .as_chunks::<2>()
                .0
                .iter()
                .zip(lower.as_chunks::<2>().0);
            let sum = |a: &[u8; 2]| u16::from(a[0]) + u16::from(a[1]);
            // A mean of bytes is one.
            light.extend(columns.map(|(a, b)| ((sum(a) + sum(b) + 2) / 4).to_le_bytes()[0]));
        }
        Self {
            light: Cow::Owned(light),
            width: self.width / 2,
            height: self.height / 2,
        }
    }

    /// A copy with light and dark exchanged.
    pub(super) fn inverted(&self) -> Self {
        let light: Vec<u8> = self.light.iter().map(|light| !light).collect();
        Self {
            light: Cow::Owned(light),
            ..*self
        }
    }

    /// The darkness at `count` points from `start` on, each a `step` further, into `out`: bilinear
    /// between pixel centres and clamped to the frame.
    fn line(&self, start: [f32; 2], step: [f32; 2], count: usize, out: &mut Vec<f32>) {
        const LANES: usize = 4;
        const STEPS: [f32; LANES] = [0., 1., 2., 3.];
        let ends = [self.width, self.height].map(|size| usize_f32(size - 2));
        out.clear();
        let light = &*self.light;
        // A few points at a time.
        for first in (0..count).step_by(LANES) {
            let first = [0, 1].map(|i| start[i] - 0.5 + usize_f32(first) * step[i]);
            let x: [f32; LANES] = from_fn(|k| (first[0] + STEPS[k] * step[0]).clamp(0., ends[0]));
            let y: [f32; LANES] = from_fn(|k| (first[1] + STEPS[k] * step[1]).clamp(0., ends[1]));
            let left: [i32; LANES] = from_fn(|k| f32_i32(x[k]));
            let top: [i32; LANES] = from_fn(|k| f32_i32(y[k]));
            let cells: [[u8; 4]; LANES] = from_fn(|k| {
                let at = i32_usize(top[k]) * self.width + i32_usize(left[k]);
                let (upper, lower) = (&light[at..at + 2], &light[at + self.width..]);
                [upper[0], upper[1], lower[0], lower[1]]
            });
            let dark: [f32; LANES] = from_fn(|k| {
                let [fx, fy] = [x[k] - i32_f32(left[k]), y[k] - i32_f32(top[k])];
                let cell = cells[k].map(f32::from);
                let upper = cell[0] + (cell[1] - cell[0]) * fx;
                let lower = cell[2] + (cell[3] - cell[2]) * fx;
                255. - upper - (lower - upper) * fy
            });
            out.extend(dark);
        }
        out.truncate(count);
    }

    /// Mean darkness over places `across` a band, at `n` places along it from `from` on, each
    /// a `step` further.
    pub(super) fn strip(
        &self,
        (centre, axis): ([f32; 2], [f32; 2]),
        across: impl ExactSizeIterator<Item = f32>,
        (from, step): (f32, f32),
        n: usize,
    ) -> Vec<f32> {
        let count = usize_f32(across.len());
        let (mut sums, mut line) = (vec![0.; n], Vec::new());
        for v in across {
            let start = point(centre, axis, from, v);
            self.line(start, axis.map(|a| step * a), n, &mut line);
            for (sum, dark) in sums.iter_mut().zip(&line) {
                *sum += dark;
            }
        }
        for sum in &mut sums {
            *sum /= count;
        }
        sums
    }

    /// The [`strip`](Self::strip) of a band over the shares `across` of its height, `n` places
    /// from `from` to as far beyond the middle, as seen from straight ahead.
    pub(super) fn strip_of(
        &self,
        band: &Band,
        across: impl ExactSizeIterator<Item = f32>,
        (from, step): (f32, f32),
        n: usize,
    ) -> Vec<f32> {
        let over = across.map(|share| (share - 0.5) * band.height);
        if band.slant == 0. {
            return self.strip((band.centre, band.axis), over, (from, step), n);
        }
        // Along lines that draw together towards the end where the bars are lower.
        let count = usize_f32(over.len());
        let [start, end] = [from, -from].map(|u| band.place(u));
        let places = f32_usize((end - start) / step) + 2;
        let (mut sums, mut line) = (vec![0.; places], Vec::new());
        for v in over {
            let at = |u: f32| {
                let v = v * (1. - 2. * band.slant * u / band.length);
                point(band.centre, band.axis, u, v)
            };
            let (a, b) = (at(start), at(start + step));
            self.line(a, [b[0] - a[0], b[1] - a[1]], places, &mut line);
            for (sum, dark) in sums.iter_mut().zip(&line) {
                *sum += dark / count;
            }
        }
        let place = |i: usize| (band.place(from + usize_f32(i) * step) - start) / step;
        (0..n).map(|i| interpolate(&sums, place(i))).collect()
    }

    /// Whether `p` lies in the frame, and at least `margin` pixels from its border.
    pub(super) fn shows(&self, p: [f32; 2], margin: f32) -> bool {
        let inside = |p: f32, size: usize| p > margin && p < usize_f32(size) - margin;
        inside(p[0], self.width) && inside(p[1], self.height)
    }
}

/// The point `u` along and `v` across from `centre`.
pub(super) fn point(centre: [f32; 2], axis: [f32; 2], u: f32, v: f32) -> [f32; 2] {
    [
        centre[0] + u * axis[0] - v * axis[1],
        centre[1] + u * axis[1] + v * axis[0],
    ]
}

/// The strongest pieces of dark bands in the copies of a frame, at `most` so many, and of light
/// ones, so many of each copy, all with the number of their copy.
pub(super) fn pieces(frames: &[Frame<'_>], most: [usize; 2]) -> [Vec<(usize, Piece)>; 2] {
    let strongest = |pieces: &mut Vec<(f32, (usize, Piece))>, most: usize| {
        pieces.sort_by(|a, b| b.0.total_cmp(&a.0));
        pieces.truncate(most);
    };
    let [mut dark, mut light] = [Vec::new(), Vec::new()];
    for (k, frame) in frames.iter().enumerate().skip(1) {
        let numbered = |(piece, strength)| (strength, (k, piece));
        let [darker, lighter] = ridges(frame).map(|ridges| ridges.into_iter().map(numbered));
        dark.extend(darker);
        // The bars of a large symbol are stronger stripes in one copy than all of it in the next.
        let mut lighter = lighter.collect();
        strongest(&mut lighter, most[1]);
        light.extend(lighter);
    }
    strongest(&mut dark, most[0]);
    [dark, light].map(|pieces| pieces.into_iter().map(|(_, piece)| piece).collect())
}

/// The dark bands of a frame that `pieces` of its copies belong to and that could hold a symbol,
/// up to the `highest`.
pub(super) fn bands(frames: &[Frame<'_>], pieces: &[(usize, Piece)], highest: f32) -> Vec<Band> {
    let mut bands: Vec<Band> = Vec::new();
    for &(k, ref piece) in pieces {
        let scale = usize_f32(1 << k);
        let centre = piece.centre.map(|c| scale * f64_f32(c));
        let known = bands.iter().any(|b| {
            let [x, y] = [centre[0] - b.centre[0], centre[1] - b.centre[1]];
            (x * b.axis[0] + y * b.axis[1]).abs() < b.length / 2.
                && (y * b.axis[0] - x * b.axis[1]).abs() < b.height / 2.
        });
        if !known {
            bands.extend(follow(&frames[0], &frames[k], scale, piece, highest));
        }
    }
    bands
}

/// Pieces of dark and of light ridges about as wide as small symbols are high, and how much
/// each stands out.
fn ridges(frame: &Frame<'_>) -> [Vec<(Piece, f32)>; 2] {
    /// Least curvature across a ridge, and the most along it as a share.
    const LEAST: f32 = 2.;
    const ALONG: f32 = 0.9;
    /// Length from which a piece stands out no more, in pixels.
    const LONG: f64 = 75.;
    let Frame { width, height, .. } = *frame;
    let smooth = soften(&frame.light, width);
    let mut ridge = vec![0.; width * height];
    for y in 1..height - 1 {
        let row = |y: usize| &smooth[y * width..(y + 1) * width];
        let rows = row(y - 1)
            .windows(3)
            .zip(row(y).windows(3))
            .zip(row(y + 1).windows(3));
        let out = &mut ridge[y * width + 1..(y + 1) * width - 1];
        for (out, ((above, own), below)) in out.iter_mut().zip(rows) {
            // Half the curvatures along the axes.
            let xx = 0.5 * (own[0] + own[2] - 2. * own[1]);
            let yy = 0.5 * (above[1] + below[1] - 2. * own[1]);
            let xy = (above[0] + below[2] - above[2] - below[0]) / 4.;
            let mean = xx + yy;
            let spread = ((xx - yy) * (xx - yy) + xy * xy).sqrt();
            let across = mean.abs() + spread;
            let clear = across > LEAST / VARIANCE && (mean.abs() - spread).abs() < ALONG * across;
            *out = if clear { across.copysign(mean) } else { 0. };
        }
    }
    let strength = |piece: &Piece| {
        let at = |k: i32, i: usize| {
            f64_usize(piece.centre[i] + f64::from(k) / 18. * piece.length * piece.axis[i])
        };
        let ridge = |k| ridge[at(k, 1).min(height - 1) * width + at(k, 0).min(width - 1)];
        (-8..=8).map(ridge).sum::<f32>().abs() * f64_f32(piece.length.min(LONG))
    };
    let pieces = |bits: Vec<bool>| {
        let pieces = long_pieces(&bits, width, height).into_iter();
        pieces.map(|piece| (piece, strength(&piece))).collect()
    };
    let dark = ridge.iter().map(|&r| r > 0.).collect();
    let light = ridge.iter().map(|&r| r < 0.).collect();
    [dark, light].map(pieces)
}

/// Variance of the bell curve that [`soften`] spreads each pixel by.
const VARIANCE: f32 = 2.;

/// Spread every pixel over its neighbours, clamped to the image.
fn soften(image: &[u8], width: usize) -> Vec<f32> {
    /// Binomial weights, out of 256.
    const TAPS: [u8; 5] = [70, 56, 28, 8, 1];
    let height = image.len() / width;
    let mut out = vec![0.; image.len()];
    let line = |y: usize| &image[y * width..(y + 1) * width];
    let (mut sums, mut row) = (vec![0_u16; width], vec![0.; width + 8]);
    let taps = TAPS.map(|tap| f32::from(tap) / 65536.);
    for (y, out) in out.chunks_exact_mut(width).enumerate() {
        for (sum, own) in sums.iter_mut().zip(line(y)) {
            *sum = u16::from(TAPS[0]) * u16::from(*own);
        }
        for (k, tap) in TAPS.iter().enumerate().skip(1) {
            let sides = line(y.saturating_sub(k))
                .iter()
                .zip(line((y + k).min(height - 1)));
            for (sum, (a, b)) in sums.iter_mut().zip(sides) {
                *sum += u16::from(*tap) * (u16::from(*a) + u16::from(*b));
            }
        }
        for (v, sum) in row[4..].iter_mut().zip(&sums) {
            *v = f32::from(*sum);
        }
        let (first, last) = (row[4], row[width + 3]);
        row[..4].fill(first);
        row[width + 4..].fill(last);
        for (v, r) in out.iter_mut().zip(row.windows(9)) {
            *v = taps[0] * r[4]
                + taps[1] * (r[3] + r[5])
                + taps[2] * (r[2] + r[6])
                + taps[3] * (r[1] + r[7])
                + taps[4] * (r[0] + r[8]);
        }
    }
    out
}

/// The dark span across a band: from, to, and its contrast.
type Span = (f32, f32, f32);

/// The shares of the contrast at which the dark span ends: where most bars end, and where
/// all do.
const EDGE: f32 = 0.4;
const FAINT: f32 = 0.18;

/// The mean darkness across the band at `centre` over `window` along it, for every pixel out to
/// `reach` on both sides.
fn profile(
    frame: &Frame<'_>,
    centre: [f32; 2],
    axis: [f32; 2],
    reach: f32,
    window: f32,
) -> Vec<f32> {
    let half = f32_isize(reach.ceil());
    let steps = f32_usize((window / 2.).ceil()).clamp(1, 48);
    let count = 2 * steps + 1;
    let step = axis.map(|a| a * window / 2. / usize_f32(steps));
    let mut line = Vec::new();
    let lines = (-half..=half).map(|v| {
        let start = point(centre, axis, -window / 2., isize_f32(v));
        frame.line(start, step, count, &mut line);
        line.iter().sum::<f32>() / usize_f32(count)
    });
    lines.collect()
}

/// The dark span of a [`profile`] whose darkest place lies within `limit` of the middle, up to
/// where a `share` of its contrast is left.
fn span(profile: &[f32], limit: f32, share: f32) -> Span {
    let half = profile.len() / 2;
    let place = |i: usize| usize_f32(i) - usize_f32(half);
    let darkest = (0..profile.len())
        .filter(|&i| place(i).abs() <= limit)
        .max_by(|&i, &j| profile[i].total_cmp(&profile[j]));
    let Some(darkest) = darkest else {
        return (0., 0., 0.);
    };
    let least = |side: &[f32]| side.iter().copied().fold(f32::MAX, f32::min);
    let near = &profile[darkest.saturating_sub(1)..(darkest + 2).min(profile.len())];
    let top = near.iter().sum::<f32>() / usize_f32(near.len());
    let paper = least(&profile[..=darkest]).max(least(&profile[darkest..]));
    let edge = paper + share * (top - paper);
    // The span ends between the first place that is no darker and the one before it.
    let fall = |outer: usize, inner: usize| {
        let share = (edge - profile[outer]) / (profile[inner] - profile[outer]);
        place(outer) + share.min(1.) * (place(inner) - place(outer))
    };
    let from = (0..darkest).rev().find(|&i| profile[i] <= edge);
    let from = from.map_or(place(0), |i| fall(i, i + 1));
    let to = (darkest + 1..profile.len()).find(|&i| profile[i] <= edge);
    let to = to.map_or(place(profile.len() - 1), |i| fall(i, i - 1));
    (from, to, top - paper)
}

/// Follow a piece of a band both ways to its ends in the copy that shows it, and measure
/// the band in the whole frame, which is `scale` times as large, if it is no higher than the
/// `highest`.
fn follow(
    frame: &Frame<'_>,
    copy: &Frame<'_>,
    scale: f32,
    piece: &Piece,
    highest: f32,
) -> Option<Band> {
    let [length, width] = [piece.length, piece.width].map(f64_f32);
    let [centre, axis] = [piece.centre, piece.axis].map(|p| p.map(f64_f32));
    let limit = width / 2. + 1.;
    let window = 0.9 * length;
    let there = profile(copy, centre, axis, 1.6 * width + 4., window);
    let (from, to, contrast) = span(&there, limit, EDGE);
    let height = to - from;
    if !(MIN_HEIGHT - 1. ..=highest).contains(&(scale * height)) || contrast < MIN_CONTRAST {
        return None;
    }
    let centre = point(centre, axis, 0., f32::midpoint(from, to));
    let (middles, ends, open) = trace(copy, centre, axis, length, height, contrast);
    let [off, slope] = line(&middles, 3. * height);
    let centre = point(centre, axis, 0., off).map(|c| scale * c);
    let ends = ends.map(|u| scale * u);
    let height = scale * height;
    let size = slope.hypot(1.);
    let axis = [
        (axis[0] - slope * axis[1]) / size,
        (axis[1] + slope * axis[0]) / size,
    ];
    let ends = edges(frame, centre, axis, ends, height);
    let length = ends[1] - ends[0];
    let centre = point(centre, axis, f32::midpoint(ends[0], ends[1]), 0.);
    let wide = profile(frame, centre, axis, 1.6 * height, 0.92 * length);
    let (first, last, _) = span(&wide, height / 2., FAINT);
    // Print nearby is darker than the ends of the bars.
    let near = &wide[f32_usize(0.4 * height)..];
    let near = &near[..near.len() - f32_usize(0.4 * height)];
    let (from, to, _) = span(near, height / 2., EDGE);
    let height = to - from;
    let middle = f32::midpoint(from, to);
    (length >= MIN_LENGTH && length >= MIN_ASPECT * height && height >= MIN_HEIGHT).then(|| Band {
        centre: point(centre, axis, 0., middle),
        axis,
        length,
        height,
        reach: [first - middle, last - middle],
        open,
        slant: 0.,
    })
}

/// Places along a band with how far off its axis its middle lies there, and the ends of the
/// band: from a piece of `length` around `centre` as far as the band goes on, and whether
/// that is to the border of the frame.
fn trace(
    frame: &Frame<'_>,
    centre: [f32; 2],
    axis: [f32; 2],
    length: f32,
    height: f32,
    contrast: f32,
) -> (Vec<[f32; 2]>, [f32; 2], bool) {
    // The middle of the band at a place, if it is about as high and dark there.
    let middle = |at: [f32; 2], limit: f32, off: f32| {
        let window = 1.3 * height;
        let there = profile(frame, at, axis, window, window);
        let (from, to, dark) = span(&there, limit * height, EDGE);
        let middle = f32::midpoint(from, to);
        let fits = dark > 0.35 * contrast
            && (0.4 * height..1.7 * height).contains(&(to - from))
            && middle.abs() < off * height;
        fits.then_some(middle)
    };
    let count = f32_usize(length / height).max(3);
    let mut middles: Vec<[f32; 2]> = (0..count)
        .filter_map(|i| {
            let share = (usize_f32(i) - usize_f32(count - 1) / 2.) / usize_f32(count);
            let u = 0.9 * length * share;
            middle(point(centre, axis, u, 0.), 0.7, 0.7).map(|v| [u, v])
        })
        .collect();
    if middles.is_empty() {
        middles.push([0., 0.]);
    }
    let longest = usize_f32(frame.width.max(frame.height));
    let (mut ends, mut open) = ([0.; 2], false);
    for (side, end) in [-1_f32, 1.].into_iter().zip(&mut ends) {
        *end = side * middles.iter().map(|m| side * m[0]).fold(f32::MIN, f32::max);
        let mut goes_on = |u: f32| {
            middles.sort_by(|a, b| (a[0] - u).abs().total_cmp(&(b[0] - u).abs()));
            let [off, slope] = line(&middles[..middles.len().min(10)], 3. * height);
            let v = off + slope * u;
            let at = point(centre, axis, u, v);
            let shows = frame.shows(at, 2.);
            open |= !shows;
            let more = if shows { middle(at, 0.6, 0.45) } else { None };
            middles.extend(more.map(|more| [u, v + more]));
            more.is_some()
        };
        // Two steps at a time, or one at the end. Gaps shorter than two don't matter.
        let step = 0.6 * side * height;
        while end.abs() < longest
            && let Some(next) = [2., 1.]
                .map(|k| *end + k * step)
                .into_iter()
                .find(|&u| goes_on(u))
        {
            *end = next;
        }
    }
    (middles, ends, open)
}

/// The straight line through `middles`, level where they are close together.
fn line(middles: &[[f32; 2]], stiff: f32) -> [f32; 2] {
    let (mut n, mut u, mut v, mut uu, mut uv) = (0., 0., 0., stiff * stiff, 0.);
    for [x, y] in middles {
        n += 1.;
        u += x;
        v += y;
        uu += x * x;
        uv += x * y;
    }
    let slope = (n * uv - u * v) / (n * uu - u * u);
    [(v - slope * u) / n, slope]
}

/// Where the darkness of a band falls to the paper near `ends`.
fn edges(
    frame: &Frame<'_>,
    centre: [f32; 2],
    axis: [f32; 2],
    ends: [f32; 2],
    height: f32,
) -> [f32; 2] {
    /// Share of the darkness of bars below which there are none.
    const BLANK: f32 = 0.12;
    let from = ends[0] - 2. * height;
    let count = f32_usize(2. * (ends[1] - ends[0] + 4. * height)) + 1;
    let half = f32_usize(0.9 * height).clamp(1, 8);
    let lines = 2 * half + 1;
    let over =
        (0..lines).map(|v| (usize_f32(v) - usize_f32(half)) * 0.45 * height / usize_f32(half));
    let dark = frame.strip((centre, axis), over, (from, 0.5), count);
    // Over about the spacing of the bars.
    let around = f32_usize(0.2 * height).max(2);
    let smooth = |i: usize| {
        let near = &dark[i.saturating_sub(around)..(i + around + 1).min(count)];
        near.iter().sum::<f32>() / usize_f32(near.len())
    };
    let index = |u: f32| f32_usize(2. * (u - from)).min(count - 1);
    let [first, last] = ends.map(index);
    let mut inside = dark[first..=last].to_vec();
    let middle = inside.len() / 2;
    let ink = *inside.select_nth_unstable_by(middle, f32::total_cmp).1;
    let edge = |end: usize, outwards: isize| {
        let along = |step| {
            let next = move |i: &usize| i.checked_add_signed(step).filter(|&i| i < count);
            successors(Some(end), next)
        };
        let paper = along(outwards).map(smooth).fold(f32::MAX, f32::min);
        let level = |share: f32| paper + share * (ink - paper);
        // From an end on blank paper back to the bars, half the height of the band at most.
        let edge = if smooth(end) < level(BLANK) {
            let near = f32_usize(height);
            along(-outwards)
                .take(near)
                .find(|&i| smooth(i) >= level(EDGE))
        } else {
            along(outwards).find(|&i| smooth(i) < level(EDGE))
        };
        from + usize_f32(edge.unwrap_or(end)) / 2.
    };
    [edge(first, -1), edge(last, 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_bilinear_and_end_with_the_frame() {
        let (width, height) = (9, 7);
        // Light that rises by 3 a column and 5 a row, so that any place is exact.
        let light = (0..width * height).map(|i| u8::try_from(3 * (i % width) + 5 * (i / width)));
        let frame = Frame {
            light: Cow::Owned(light.collect::<Result<_, _>>().unwrap()),
            width,
            height,
        };
        let (start, step) = ([1.25, 0.75], [0.9, 0.4]);
        let mut line = Vec::new();
        for n in [0, 1, 4, 11] {
            frame.line(start, step, n, &mut line);
            assert_eq!(line.len(), n);
            for (i, dark) in line.iter().enumerate() {
                let [x, y] = [0, 1].map(|k| start[k] - 0.5 + usize_f32(i) * step[k]);
                let expected = 255. - 3. * x.clamp(0., 7.) - 5. * y.clamp(0., 5.);
                assert!((dark - expected).abs() < 1e-3);
            }
        }
    }
}
