//! Rows of height-modulated bars, as used by four-state postal codes.
//!
//! The bars of such a symbol share one width and one pitch; each bar carries its
//! data in whether it extends above and below the central tracker band. Linear
//! readers measure widths along a scanline and cannot see this, so this reader
//! works on the connected components of a threshold image. It chains evenly
//! spaced bar-like components into rows at any orientation, fits the tracker
//! line through their centroids and classifies each bar by its extent on both
//! sides. The postal format decoders interpret the bar states.
use crate::multiformat::binarization::RowOffsets;
use crate::multiformat::blur::System;
use crate::multiformat::numeric::{f64_f32, f64_usize, usize_f64, usize_u32};
use crate::multiformat::transition_offsets_into;
use std::array::from_fn;
use std::collections::VecDeque;
use std::ops::RangeInclusive;

/// One bar's state: which sides of the tracker band it extends to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bar {
    /// Tracker only.
    Tracker,
    /// Tracker and ascender.
    Ascender,
    /// Tracker and descender.
    Descender,
    /// Ascender, tracker and descender.
    Full,
}

impl Bar {
    pub const fn new(up: bool, down: bool) -> Self {
        match (up, down) {
            (false, false) => Self::Tracker,
            (true, false) => Self::Ascender,
            (false, true) => Self::Descender,
            (true, true) => Self::Full,
        }
    }
    pub const fn up(self) -> bool {
        matches!(self, Self::Ascender | Self::Full)
    }
    pub const fn down(self) -> bool {
        matches!(self, Self::Descender | Self::Full)
    }
    /// The state seen when the symbol is turned upside down.
    pub const fn flipped(self) -> Self {
        Self::new(self.down(), self.up())
    }
}

/// A row of bars in one reading direction, with "up" to the left of it.
#[derive(Clone, Debug)]
pub struct Row {
    pub bars: Vec<Bar>,
    /// Start-up, end-up, end-down and start-down corners in image coordinates.
    pub polygon: [[f32; 2]; 4],
    /// Ink or the image border lies where the next bar beyond the start and the end would
    /// be: the row may be a part of a longer one.
    pub open: [bool; 2],
    /// The bars have two heights aligned on one side (POSTNET, PLANET): tall
    /// bars are [`Bar::Full`] and short ones extend to the aligned side only.
    pub two_state: bool,
}

impl Row {
    /// The same row read upside down: reversed, with ascenders and descenders swapped.
    pub fn rotated(&self) -> Self {
        let [a, b, c, d] = self.polygon;
        Self {
            bars: self.bars.iter().rev().map(|bar| bar.flipped()).collect(),
            polygon: [c, d, a, b],
            open: [self.open[1], self.open[0]],
            two_state: self.two_state,
        }
    }
}

/// Fewest bars a row may have; RM4SCC's shortest symbol (one character and the
/// check character) has ten.
pub const MIN_BARS: usize = 10;
/// Least share of its moment extents that a bar fills.
const SOLID: f64 = 0.6;
/// Components a frame may yield before the reader stops early.
const MAX_BLOBS: usize = 1 << 16;
/// Rows a frame may yield before the reader stops early.
const MAX_ROWS: usize = 256;

#[derive(Clone, Copy, Default)]
struct Moments {
    n: f64,
    sx: f64,
    sy: f64,
    sxx: f64,
    syy: f64,
    sxy: f64,
}

impl Moments {
    /// Add pixels `x0..x1` of row `y`.
    fn add_run(&mut self, y: usize, x0: usize, x1: usize) {
        let (n, y) = (usize_f64(x1 - x0), usize_f64(y));
        let middle = usize_f64(x0 + x1 - 1) / 2.;
        let (sx, sy) = (middle * n, y * n);
        self.n += n;
        self.sx += sx;
        self.sy += sy;
        self.sxx += middle * sx + n * (n * n - 1.) / 12.;
        self.syy += y * sy;
        self.sxy += y * sx;
    }
    fn merge(&mut self, other: &Self) {
        self.n += other.n;
        self.sx += other.sx;
        self.sy += other.sy;
        self.sxx += other.sxx;
        self.syy += other.syy;
        self.sxy += other.sxy;
    }
}

/// A bar-shaped component: pixel-centre centroid and covariance.
#[derive(Clone, Copy, Debug)]
struct Blob {
    c: [f64; 2],
    /// Covariance `xx`, `yy`, `xy`.
    cov: [f64; 3],
    /// Unit long axis.
    axis: [f64; 2],
    length: f64,
    width: f64,
}

impl Blob {
    fn from_moments(m: &Moments, least_fill: f64) -> Option<Self> {
        let (mx, my) = (m.sx / m.n, m.sy / m.n);
        // A solid one-pixel column has variance 1/12 across it.
        let xx = m.sxx / m.n - mx * mx + 1. / 12.;
        let yy = m.syy / m.n - my * my + 1. / 12.;
        let xy = m.sxy / m.n - mx * my;
        let mean = f64::midpoint(xx, yy);
        let half = (xx - yy) / 2.;
        let spread = (half * half + xy * xy).sqrt();
        let (major, minor) = (mean + spread, (mean - spread).max(1. / 12.));
        let (length, width) = ((12. * major).sqrt(), (12. * minor).sqrt());
        // Bars are solid rectangles: their area matches their moment extents.
        let fill = m.n / (length * width);
        if !(least_fill..=1.5).contains(&fill) {
            return None;
        }
        // Half of the angle whose cosine and sine are the shares of `half` and `xy`.
        let axis = if spread > 0. {
            let more = f64::midpoint(1., half.abs() / spread).sqrt();
            let less = xy.abs() / (2. * spread * more);
            let [x, y] = if half >= 0. {
                [more, less]
            } else {
                [less, more]
            };
            [x, y.copysign(xy)]
        } else {
            [1., 0.]
        };
        Some(Self {
            c: [mx + 0.5, my + 0.5],
            cov: [xx, yy, xy],
            axis,
            length,
            width,
        })
    }
    /// Half the extent along unit direction `d`, for a solid rectangle.
    fn half_along(&self, d: [f64; 2]) -> f64 {
        let [xx, yy, xy] = self.cov;
        (3. * (d[0] * d[0] * xx + d[1] * d[1] * yy + 2. * d[0] * d[1] * xy)).sqrt()
    }
}

#[derive(Clone, Copy)]
struct Node {
    parent: u32,
    moments: Moments,
    /// Last row with a run of this component.
    row: usize,
    bounds: [usize; 4],
}

/// Ink between two places of an image row, and its component.
#[derive(Clone, Copy)]
struct Run {
    from: usize,
    to: usize,
    label: u32,
}

fn find(nodes: &mut [Node], mut i: u32) -> u32 {
    while nodes[i as usize].parent != i {
        let parent = nodes[i as usize].parent;
        nodes[i as usize].parent = nodes[parent as usize].parent;
        i = parent;
    }
    i
}

/// Merge the component rooted at `root` into the one rooted at `own`.
fn union(nodes: &mut [Node], own: u32, root: u32) {
    let other = nodes[root as usize];
    let node = &mut nodes[own as usize];
    node.moments.merge(&other.moments);
    node.bounds = [
        node.bounds[0].min(other.bounds[0]),
        node.bounds[1].min(other.bounds[1]),
        node.bounds[2].max(other.bounds[2]),
        node.bounds[3].max(other.bounds[3]),
    ];
    nodes[root as usize].parent = own;
}

/// Components of `bits`, those of pixels that share a side or, with `diagonal`, a corner,
/// streamed row by row so that memory follows the image width, and the row at which the blob
/// cap stopped the pass. `changes` holds the places where the rows change, if known.
fn blobs(
    bits: &[bool],
    [width, height]: [usize; 2],
    changes: Option<&RowOffsets>,
    (extents, least_fill): (RangeInclusive<usize>, f64),
    diagonal: bool,
) -> (Vec<Blob>, Option<usize>) {
    let reach = usize::from(diagonal);
    let mut out = Vec::new();
    let mut nodes: Vec<Node> = Vec::new();
    // Labels that no run has, and those that this row merged or completed.
    let mut free: Vec<u32> = Vec::new();
    let mut ended: Vec<u32> = Vec::new();
    let mut previous: Vec<Run> = Vec::new();
    let mut current: Vec<Run> = Vec::new();
    let mut offsets: Vec<usize> = Vec::new();
    for y in 0..=height {
        current.clear();
        if y < height {
            let row = &bits[y * width..(y + 1) * width];
            if let Some(changes) = changes {
                changes.copy_or_extract(y, row, &mut offsets);
            } else {
                transition_offsets_into(row, &mut offsets);
            }
            // Runs alternate from the first pixel; the ink ones start here.
            let first = usize::from(!row.first().is_some_and(|&ink| ink));
            let mut j = 0;
            for &[from, to] in offsets[first..].as_chunks::<2>().0 {
                while j < previous.len() && previous[j].to + reach <= from {
                    j += 1;
                }
                let mut label: Option<u32> = None;
                for run in previous[j..].iter().take_while(|run| run.from < to + reach) {
                    let root = find(&mut nodes, run.label);
                    match label {
                        None => label = Some(root),
                        Some(own) if own != root => {
                            union(&mut nodes, own, root);
                            ended.push(root);
                        }
                        Some(_) => {}
                    }
                }
                let label = label.unwrap_or_else(|| {
                    let id = free.pop().unwrap_or_else(|| usize_u32(nodes.len()));
                    let node = Node {
                        parent: id,
                        moments: Moments::default(),
                        row: y,
                        bounds: [from, y, to, y + 1],
                    };
                    if let Some(old) = nodes.get_mut(id as usize) {
                        *old = node;
                    } else {
                        nodes.push(node);
                    }
                    id
                });
                let node = &mut nodes[label as usize];
                node.moments.add_run(y, from, to);
                node.bounds[0] = node.bounds[0].min(from);
                node.bounds[2] = node.bounds[2].max(to);
                node.bounds[3] = y + 1;
                node.row = y;
                current.push(Run { from, to, label });
            }
        }
        for run in &mut current {
            run.label = find(&mut nodes, run.label);
            nodes[run.label as usize].row = y;
        }
        // Components of the row before without a run in this one are complete.
        for run in &previous {
            let label = find(&mut nodes, run.label);
            let row = &mut nodes[label as usize].row;
            if *row != y {
                *row = y;
                ended.push(label);
            }
        }
        ended.sort_unstable();
        for label in ended.drain(..) {
            free.push(label);
            let node = &nodes[label as usize];
            let [x0, y0, x1, y1] = node.bounds;
            let extent = (x1 - x0).max(y1 - y0);
            if node.parent == label && node.moments.n >= 2. && extents.contains(&extent) {
                out.extend(Blob::from_moments(&node.moments, least_fill));
                if out.len() >= MAX_BLOBS {
                    return (out, Some(y));
                }
            }
        }
        std::mem::swap(&mut previous, &mut current);
    }
    (out, None)
}

/// Uniform grid over blob centroids.
struct Grid {
    cell: f64,
    columns: usize,
    rows: usize,
    starts: Vec<usize>,
    items: Vec<usize>,
}

impl Grid {
    fn new(blobs: &[Blob], width: usize, height: usize, cell: f64) -> Self {
        let columns = f64_usize(usize_f64(width) / cell) + 1;
        let rows = f64_usize(usize_f64(height) / cell) + 1;
        let index = |b: &Blob| {
            let x = f64_usize(b.c[0] / cell).min(columns - 1);
            let y = f64_usize(b.c[1] / cell).min(rows - 1);
            y * columns + x
        };
        let mut starts = vec![0; columns * rows + 1];
        for b in blobs {
            starts[index(b) + 1] += 1;
        }
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut fill = starts.clone();
        let mut items = vec![0; blobs.len()];
        for (i, b) in blobs.iter().enumerate() {
            let cell = index(b);
            items[fill[cell]] = i;
            fill[cell] += 1;
        }
        Self {
            cell,
            columns,
            rows,
            starts,
            items,
        }
    }
    /// Visit the blobs of the cells that the box from `low` to `high` touches.
    fn within(&self, low: [f64; 2], high: [f64; 2], mut visit: impl FnMut(usize)) {
        let range = |k: usize, n: usize| {
            let lo = f64_usize((low[k] / self.cell).max(0.));
            let hi = f64_usize((high[k] / self.cell).max(0.)).min(n - 1);
            lo..=hi
        };
        for y in range(1, self.rows) {
            for x in range(0, self.columns) {
                let cell = y * self.columns + x;
                for &i in &self.items[self.starts[cell]..self.starts[cell + 1]] {
                    visit(i);
                }
            }
        }
    }
}

fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

/// The "up" direction for reading direction `u` (image y points down).
const fn up_of(u: [f64; 2]) -> [f64; 2] {
    [u[1], -u[0]]
}

fn median(values: &mut [f64]) -> f64 {
    let middle = values.len() / 2;
    *values.select_nth_unstable_by(middle, f64::total_cmp).1
}

/// A straight line: a point on it and its unit direction.
type Line = ([f64; 2], [f64; 2]);

/// The line through the member centroids, oriented like `previous`.
fn fit_line(blobs: &[Blob], members: &[usize], previous: [f64; 2]) -> Line {
    let n = usize_f64(members.len());
    let (mx, my) = members.iter().fold((0., 0.), |(x, y), &i| {
        (x + blobs[i].c[0] / n, y + blobs[i].c[1] / n)
    });
    let (mut xx, mut yy, mut xy) = (0., 0., 0.);
    for &i in members {
        let (dx, dy) = (blobs[i].c[0] - mx, blobs[i].c[1] - my);
        xx += dx * dx;
        yy += dy * dy;
        xy += dx * dy;
    }
    let angle = 0.5 * (2. * xy).atan2(xx - yy);
    let u = [angle.cos(), angle.sin()];
    let sign = if dot(u, previous) < 0. { -1. } else { 1. };
    ([mx, my], u.map(|a| sign * a))
}

/// Reading direction across the members' long axes, oriented like `previous`.
/// Unlike a fit through centroids it does not tilt with the bar states.
fn axis_direction(blobs: &[Blob], members: &[usize], previous: [f64; 2]) -> [f64; 2] {
    let d = up_of(previous);
    let (x, y) = members.iter().fold((0., 0.), |(x, y), &i| {
        let b = &blobs[i];
        let sign = dot(b.axis, d).signum();
        let weight = b.length - b.width;
        (x + sign * weight * b.axis[0], y + sign * weight * b.axis[1])
    });
    let norm = f64::hypot(x, y);
    if norm < 1e-9 {
        return previous;
    }
    // `up_of` turns `u` by -90 degrees; turn the axis back by +90 degrees.
    [-y / norm, x / norm]
}

/// Length along `d` that two bars share.
fn shared(a: &Blob, b: &Blob, d: [f64; 2]) -> f64 {
    let (ac, ah) = (dot(a.c, d), a.half_along(d));
    let (bc, bh) = (dot(b.c, d), b.half_along(d));
    (ac + ah).min(bc + bh) - (ac - ah).max(bc - bh)
}

/// Grow a row of evenly spaced bars from `seed` in both directions. Members are
/// returned in reading order along the returned direction. The next bar is compared with
/// the last few, as spacing and width change along a row seen at an angle.
fn chain(blobs: &[Blob], grid: &Grid, seed: usize) -> (Vec<usize>, [f64; 2]) {
    let s = &blobs[seed];
    let mut u = [-s.axis[1], s.axis[0]];
    let mut members = VecDeque::from([seed]);
    // Neighbours share at least the tracker part. The smallest shared length
    // so far estimates it; comparing neighbours only tolerates shear and bends.
    let mut tracker = f64::INFINITY;
    let mut direction = 0;
    while direction < 2 {
        let sign = if direction == 0 { 1. } else { -1. };
        let d = up_of(u);
        // The last bars, the outermost first.
        let recent = members.len().min(RECENT);
        let last: [&Blob; RECENT] = from_fn(|k| {
            let k = k.min(recent - 1);
            let k = if direction == 0 {
                members.len() - 1 - k
            } else {
                k
            };
            &blobs[members[k]]
        });
        let current = last[0];
        let mut widths = last.map(|b| b.width);
        let width = median(&mut widths[..recent]).max(1.);
        let (lo, hi) = if recent == 1 {
            (1.2 * width, 6. * width)
        } else {
            let places = last.map(|b| dot(b.c, u));
            let mut gaps: [f64; RECENT - 1] = from_fn(|k| (places[k] - places[k + 1]).abs());
            let pitch = median(&mut gaps[..recent - 1]);
            (0.6 * pitch, 1.45 * pitch)
        };
        let overlap = if recent == 1 { 0. } else { 0.6 * tracker }.max(0.4 * width);
        let next = |low: [f64; 2], high: [f64; 2], wide: bool| {
            let mut best: Option<(f64, usize)> = None;
            grid.within(low, high, |i| {
                let q = &blobs[i];
                let offset = [q.c[0] - current.c[0], q.c[1] - current.c[1]];
                let du = sign * dot(offset, u);
                if du < lo || du > hi || best.is_some_and(|(b, _)| b <= du) {
                    return;
                }
                // Two bars that share the tracker have their centres apart by
                // less than three quarters of the longer one.
                if wide && dot(offset, d).abs() > 0.75 * current.length.max(q.length) {
                    return;
                }
                if q.width > 2.2 * width || q.width < 0.45 * width {
                    return;
                }
                // An elongated part must run along the bars.
                if q.length > 2. * q.width && dot(q.axis, d).abs() < 0.9 {
                    return;
                }
                if shared(current, q, d) >= overlap {
                    best = Some((du, i));
                }
            });
            best
        };
        // The next centre lies ahead by the pitch. With an ascender beside a
        // descender it is also apart along the bars by up to the length of one
        // of them, which the second search covers where the first finds none
        // and the row has enough bars to give its direction.
        let near = hi + width;
        let (mut low, mut high) = (current.c.map(|c| c - near), current.c.map(|c| c + near));
        for k in 0..2 {
            // Where the square around the bar lies ahead of it by `lo` or more.
            let ahead = sign * u[k];
            let first = current.c[k] + (lo - near * u[1 - k].abs()) / ahead;
            if ahead > 0.1 {
                low[k] = low[k].max(first);
            } else if ahead < -0.1 {
                high[k] = high[k].min(first);
            }
        }
        let found = next(low, high, false).or_else(|| {
            if members.len() < WIDE_SEARCH_BARS {
                return None;
            }
            let reach = current.length.min(6. * width).max(near);
            let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            for (ahead, aside) in [(lo, -reach), (lo, reach), (hi, -reach), (hi, reach)] {
                for k in 0..2 {
                    let at = current.c[k] + sign * ahead * u[k] + aside * d[k];
                    low[k] = low[k].min(at);
                    high[k] = high[k].max(at);
                }
            }
            next(low, high, true)
        });
        let Some((_, i)) = found else {
            direction += 1;
            continue;
        };
        tracker = tracker.min(shared(current, &blobs[i], d));
        if direction == 0 {
            members.push_back(i);
        } else {
            members.push_front(i);
        }
        u = axis_direction(blobs, members.make_contiguous(), u);
        if members.len() > 4 * MAX_ROW_BARS {
            break;
        }
    }
    (members.into(), u)
}

/// Bars of a row that the next one is compared with.
const RECENT: usize = 8;

/// Bars a row needs before the next one is also sought further along the bars.
const WIDE_SEARCH_BARS: usize = 4;

/// Longest row accepted; RM4SCC symbols in practice have under 100 bars.
const MAX_ROW_BARS: usize = 256;

/// Split sorted values at their widest gap: the threshold between the two groups
/// and whether the groups are clearly separated relative to `pitch`.
fn split(values: &[f64], pitch: f64) -> Option<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_unstable_by(f64::total_cmp);
    let (gap, at) = sorted
        .windows(2)
        .enumerate()
        .map(|(i, w)| (w[1] - w[0], i))
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    let (low, high) = sorted.split_at(at + 1);
    let spread = (low[low.len() - 1] - low[0]).max(high[high.len() - 1] - high[0]);
    (gap >= 0.35 * pitch && gap >= spread).then(|| f64::midpoint(sorted[at], sorted[at + 1]))
}

/// Classify a chained row, or `None` when its spacing or heights are irregular.
/// Heights are measured along the bars from the row's centre line, whose
/// direction differs from the bars' normal under shear. Symbols have as many
/// ascender-only as descender-only bars, so a line through all centroids
/// estimates it; one through the tracker and full bars, which lie on the
/// centre line, refines it.
///
/// With `two_state`, a row that is no four-state row may still be a two-state
/// one; four-state rows come out exactly as without it.
fn classify(
    blobs: &[Blob],
    members: &[usize],
    u: [f64; 2],
    ink: &Ink<'_>,
    two_state: bool,
) -> Option<Row> {
    if members.len() < MIN_BARS || members.len() > MAX_ROW_BARS {
        return None;
    }
    let row = classify_as(blobs, members, u, ink, false);
    if row.is_some() || !two_state {
        return row;
    }
    classify_as(blobs, members, u, ink, true)
}

/// [`classify`] as a four-state or a two-state row.
fn classify_as(
    blobs: &[Blob],
    members: &[usize],
    u: [f64; 2],
    ink: &Ink<'_>,
    two_state: bool,
) -> Option<Row> {
    let along = |line| classify_along(blobs, members, line, ink, two_state);
    let line = fit_line(blobs, members, u);
    let first = along(line).or_else(|| along((line.0, u)))?;
    let centred: Vec<usize> = members
        .iter()
        .zip(&first.bars)
        .filter(|(_, bar)| bar.up() == bar.down())
        .map(|(&i, _)| i)
        .collect();
    if centred.len() < 4 {
        return Some(first);
    }
    along(fit_line(blobs, &centred, u)).or(Some(first))
}

/// Cuts between short and tall bar ends for a two-state row: one side splits
/// in two heights and the other is level, so every bar reaches it.
///
/// The level side may vary by a quarter of the step between short and tall
/// ends, so that perspective, which scales the bars along the row, still passes;
/// four-state rows step about as much on both sides.
fn two_state_cuts(tops: &[f64], bottoms: &[f64], pitch: f64) -> Option<(f64, f64)> {
    let range = |values: &[f64]| {
        values
            .iter()
            .fold((f64::MAX, f64::MIN), |(l, h), &v| (l.min(v), h.max(v)))
    };
    let step = |values: &[f64], cut: f64| {
        let below = values
            .iter()
            .copied()
            .filter(|&v| v < cut)
            .fold(f64::MIN, f64::max);
        let above = values
            .iter()
            .copied()
            .filter(|&v| v > cut)
            .fold(f64::MAX, f64::min);
        above - below
    };
    let level = |values: &[f64], step: f64| {
        let (low, high) = range(values);
        high - low < (0.35 * pitch).max(0.25 * step)
    };
    match (split(tops, pitch), split(bottoms, pitch)) {
        (Some(top), None) if level(bottoms, step(tops, top)) => Some((top, f64::NEG_INFINITY)),
        (None, Some(bottom)) if level(tops, step(bottoms, bottom)) => {
            Some((f64::NEG_INFINITY, bottom))
        }
        _ => None,
    }
}

/// The threshold image a row was found in.
struct Ink<'a> {
    bits: &'a [bool],
    width: usize,
    height: usize,
}

impl Ink<'_> {
    fn inside(&self, p: [f64; 2]) -> bool {
        p[0] >= 0. && p[1] >= 0. && p[0] < usize_f64(self.width) && p[1] < usize_f64(self.height)
    }
    /// Whether `p` is ink. Points outside the image count as ink: a row that
    /// reaches the border may continue beyond it.
    fn at(&self, p: [f64; 2]) -> bool {
        if p[0] < 0. || p[1] < 0. {
            return true;
        }
        let (x, y) = (f64_usize(p[0]), f64_usize(p[1]));
        x >= self.width || y >= self.height || self.bits[y * self.width + x]
    }
}

/// How evenly spaced bars seen at an angle lie along their centre line: pixels from a point on
/// it by the number of the bar, which goes from -1 to 1.
struct Course {
    /// Numerator and the change of the divisor.
    rise: f64,
    middle: f64,
    /// How the bars of a bent label draw together towards both ends.
    cube: f64,
    turn: f64,
    /// From one bar to the next.
    step: f64,
}

impl Course {
    /// Most change of the divisor from the middle to an end: one end twice as near as the other.
    const MOST_TURN: f64 = 0.4;

    /// Most of the cube as a share of the rise: about 65 degrees of a cylinder to each side.
    const MOST_BEND: f64 = 0.21;

    /// The course of bars on a flat label, or on a `bent` one.
    fn fit(places: &[f64], bent: bool) -> Option<Self> {
        let step = 2. / usize_f64(places.len() - 1);
        let half = (places[places.len() - 1] - places[0]) / 2.;
        let mut system = System::<4>::EMPTY;
        for (i, place) in places.iter().enumerate() {
            let (bar, place) = (usize_f64(i) * step - 1., place / half);
            let cubed = if bent { bar * bar * bar } else { 0. };
            system.add(&[bar, 1., -bar * place, cubed].map(f64_f32), f64_f32(place));
        }
        let [rise, middle, turn, cube] = system.solve(0., 1e-6)?.map(f64::from);
        let fits =
            turn.abs() < Self::MOST_TURN && (0. ..=Self::MOST_BEND).contains(&(-cube / rise));
        fits.then_some(Self {
            rise: rise * half,
            middle: middle * half,
            cube: cube * half,
            turn,
            step,
        })
    }

    /// Whether every gap between `places` is about as wide as this has it.
    fn fits(&self, places: &[f64]) -> bool {
        let even = |(i, gap): (usize, &[f64])| {
            let i = usize_f64(i);
            (0.7..1.3).contains(&((gap[1] - gap[0]) / (self.place(i + 1.) - self.place(i))))
        };
        self.pitch() > 0. && places.windows(2).enumerate().all(even)
    }

    /// Size of what lies at bar `i` beside its size in the middle.
    fn scale(&self, i: f64) -> f64 {
        1. / (1. + self.turn * (i * self.step - 1.))
    }
    fn place(&self, i: f64) -> f64 {
        let bar = i * self.step - 1.;
        ((self.rise + self.cube * bar * bar) * bar + self.middle) * self.scale(i)
    }
    /// Spacing in the middle.
    fn pitch(&self) -> f64 {
        (self.rise - self.middle * self.turn) * self.step
    }
}

/// How far the bars lean from upright to `row`, per height: at a `place` of 0 and how much
/// more at one of 1, as the lean changes along a row seen at an angle.
fn leans(
    blobs: &[Blob],
    members: &[usize],
    place: impl Fn(&Blob) -> f64,
    row: [f64; 2],
) -> Option<[f64; 2]> {
    let mut system = System::<2>::EMPTY;
    for b in members.iter().map(|&i| &blobs[i]) {
        let (along, over) = (dot(b.axis, row), dot(b.axis, up_of(row)));
        if over.abs() > 0.4 {
            let weight = b.length - b.width;
            system.add(
                &[weight, weight * place(b)].map(f64_f32),
                f64_f32(weight * along / over),
            );
        }
    }
    Some(system.solve(0., 1e-3)?.map(f64::from))
}

/// [`classify`] for the centre line of the row.
fn classify_along(
    blobs: &[Blob],
    members: &[usize],
    (origin, row): Line,
    ink: &Ink<'_>,
    two_state: bool,
) -> Option<Row> {
    let normal = up_of(row);
    let from_origin =
        |b: &Blob, axis: [f64; 2]| dot([b.c[0] - origin[0], b.c[1] - origin[1]], axis);
    let half = from_origin(&blobs[members[members.len() - 1]], row).max(1.);
    let [lean, change] = leans(blobs, members, |b| from_origin(b, row) / half, row)?;
    // Bars far from upright to the row are not a four-state row.
    if lean.abs() + change.abs() > 1.7 {
        return None;
    }
    let up = |along: f64| {
        let lean = lean + change * along / half;
        [normal[0] + lean * row[0], normal[1] + lean * row[1]].map(|v| v / lean.hypot(1.))
    };
    // Oblique coordinates: centroid = origin + along * row + across * up.
    let mut places = Vec::with_capacity(members.len());
    let mut ends = Vec::with_capacity(members.len());
    for b in members.iter().map(|&i| &blobs[i]) {
        let up = up(from_origin(b, row));
        let across = from_origin(b, normal) / dot(up, normal);
        places.push(from_origin(b, row) - across * dot(up, row));
        ends.push((across, b.half_along(up)));
    }
    let course = [false, true]
        .into_iter()
        .filter_map(|bent| Course::fit(&places, bent))
        .find(|course| course.fits(&places))?;
    let pitch = course.pitch();
    // As large as the bars would be in the middle of the row.
    let (tops, bottoms): (Vec<f64>, Vec<f64>) = ends
        .iter()
        .enumerate()
        .map(|(i, (across, half))| {
            let scale = course.scale(usize_f64(i));
            ((half + across) / scale, (half - across) / scale)
        })
        .unzip();
    let (top_cut, bottom_cut) = if two_state {
        two_state_cuts(&tops, &bottoms, pitch)?
    } else {
        (split(&tops, pitch)?, split(&bottoms, pitch)?)
    };
    let top = tops.iter().copied().fold(0., f64::max);
    let bottom = bottoms.iter().copied().fold(0., f64::max);
    // Full bars are a few pitches tall.
    if !(1.5 * pitch..=14. * pitch).contains(&(top + bottom)) {
        return None;
    }
    let bars = tops
        .iter()
        .zip(&bottoms)
        .map(|(&t, &b)| Bar::new(t > top_cut, b > bottom_cut))
        .collect();
    // The point at a bar's number and a height, as high as it would be in the middle.
    let point = |bar: f64, height: f64| {
        let (along, across) = (course.place(bar), height * course.scale(bar));
        let up = up(along);
        [0, 1].map(|k| origin[k] + row[k] * along + up[k] * across)
    };
    // The next bar beyond an end would cross the centre line one pitch on, or
    // two where a bar is missing. Two of three lines through the tracker must
    // agree, so that a speck in the quiet zone does not count.
    let continues = |end: f64, sign: f64| {
        let lines = [-0.2, 0., 0.2].map(|across| {
            (0..=12).any(|step| {
                let bar = end + sign * (0.75 + 0.125 * f64::from(step));
                let next = point(bar, across * pitch);
                if !ink.at(next) {
                    return false;
                }
                // Ink that also lies far beyond both bar ends is a line such as a
                // label edge, not a further bar. The image border always continues.
                let beyond = |across: f64| {
                    [-0.25, 0., 0.25]
                        .iter()
                        .any(|&shift| ink.at(point(bar + shift, across)))
                };
                !(ink.inside(next) && beyond(1.3 * top) && beyond(-1.3 * bottom))
            })
        });
        lines.iter().filter(|&&hit| hit).count() >= 2
    };
    let last = usize_f64(members.len() - 1);
    Some(Row {
        bars,
        open: [continues(0., -1.), continues(last, 1.)],
        two_state,
        polygon: [
            point(-0.5, top),
            point(last + 0.5, top),
            point(last + 0.5, -bottom),
            point(-0.5, -bottom),
        ]
        .map(|p| p.map(f64_f32)),
    })
}

/// Rows of evenly spaced bars in a threshold image (`true` is ink), with two-state rows
/// when `two_state` is set. `changes` holds the places where the image rows change, if known.
/// A work cap that stopped the search gives the row of the image that the component scan had
/// reached.
pub fn rows(
    bits: &[bool],
    [width, height]: [usize; 2],
    changes: Option<&RowOffsets>,
    two_state: bool,
) -> (Vec<Row>, Option<usize>) {
    let limits = (0..=width.max(height) / 4 + 8, SOLID);
    let (blobs, mut stopped) = blobs(bits, [width, height], changes, limits, false);
    if blobs.len() < MIN_BARS {
        return (Vec::new(), stopped);
    }
    let mut widths: Vec<f64> = blobs.iter().map(|b| b.width).collect();
    let cell = (4. * median(&mut widths)).clamp(4., 64.);
    let grid = Grid::new(&blobs, width, height, cell);
    let mut visited = vec![false; blobs.len()];
    let mut rows = Vec::new();
    let ink = Ink {
        bits,
        width,
        height,
    };
    for seed in 0..blobs.len() {
        let s = &blobs[seed];
        if visited[seed] || s.length < 2.2 * s.width || s.length < 4. {
            continue;
        }
        let (members, u) = chain(&blobs, &grid, seed);
        for &i in &members {
            visited[i] = true;
        }
        if let Some(row) = classify(&blobs, &members, u, &ink, two_state) {
            rows.push(row);
            if rows.len() >= MAX_ROWS {
                stopped.get_or_insert(height);
                break;
            }
        }
    }
    (rows, stopped)
}

/// A long component of a threshold image.
#[derive(Clone, Copy, Debug)]
pub struct Piece {
    pub centre: [f64; 2],
    /// Unit long axis.
    pub axis: [f64; 2],
    pub length: f64,
    pub width: f64,
}

impl Piece {
    /// The piece in an image `scale` times as large.
    pub fn scaled(self, scale: f64) -> Self {
        Self {
            centre: self.centre.map(|c| scale * c),
            axis: self.axis,
            length: scale * self.length,
            width: scale * self.width,
        }
    }
}

/// The components of `bits` twenty pixels long or more and at least four times as long as wide.
pub fn long_pieces(bits: &[bool], width: usize, height: usize) -> Vec<Piece> {
    // A slanted one that long spans fourteen rows and columns.
    let extents = 14..=usize::MAX;
    let (found, _) = blobs(bits, [width, height], None, (extents, 0.), true);
    let long = found
        .into_iter()
        .filter(|b| b.length >= 20. && b.length >= 4. * b.width);
    long.map(|b| Piece {
        centre: b.c,
        axis: b.axis,
        length: b.length,
        width: b.width,
    })
    .collect()
}

/// Symbol rendering shared by the postal decoders' tests.
#[cfg(test)]
pub mod testing {
    use super::Bar;

    /// Bars from Zint codes: 0 full, 1 ascender, 2 descender, 3 tracker.
    pub fn from_codes(codes: &[u8]) -> Vec<Bar> {
        codes
            .iter()
            .map(|&c| Bar::new(c < 2, c % 2 == 0 && c < 3))
            .collect()
    }

    /// Bars of a Zint 2.16 `--dump` of a four-state symbol: ascender, tracker and descender rows.
    pub fn zint_bars(dump: [&str; 3]) -> Vec<Bar> {
        let bits = dump.map(|row| {
            row.chars()
                .filter_map(|c| c.to_digit(16))
                .flat_map(|v| (0..4).rev().map(move |b| v >> b & 1 == 1))
                .collect::<Vec<_>>()
        });
        (0..bits[1].len())
            .step_by(2)
            .filter(|&i| bits[1][i])
            .map(|i| Bar::new(bits[0][i], bits[2][i]))
            .collect()
    }

    /// A square of `size` pixels, dark on light where `is_dark` says so for a place right of
    /// and below the centre in units of `module` pixels, rotated by `degrees`, 4x4
    /// supersampled, then box-blurred `blur` times.
    // A test rasterizer over small images: its float/index casts stay in range.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    #[allow(clippy::cast_sign_loss)]
    pub fn draw(
        size: usize,
        module: f32,
        degrees: f32,
        blur: usize,
        is_dark: impl Fn(f32, f32) -> bool,
    ) -> (Vec<u8>, usize, usize) {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let centre = size as f32 / 2.;
        let mut gray = vec![0u8; size * size];
        for y in 0..size {
            for x in 0..size {
                let mut dark = 0;
                for s in 0..16 {
                    let px = x as f32 + (s % 4) as f32 / 4. + 0.125 - centre;
                    let py = y as f32 + (s / 4) as f32 / 4. + 0.125 - centre;
                    let place = [cos * px + sin * py, -sin * px + cos * py];
                    dark += i32::from(is_dark(place[0] / module, place[1] / module));
                }
                gray[y * size + x] = (230 - dark * 190 / 16) as u8;
            }
        }
        for _ in 0..blur {
            let previous = gray.clone();
            for y in 1..size - 1 {
                for x in 1..size - 1 {
                    let sum: u32 = (0..9)
                        .map(|k| u32::from(previous[(y + k / 3 - 1) * size + x + k % 3 - 1]))
                        .sum();
                    gray[y * size + x] = (sum / 9) as u8;
                }
            }
        }
        (gray, size, size)
    }

    /// `bars` [drawn](draw) with bar width `module` pixels, pitch two modules and full
    /// height ten modules.
    // A test rasterizer over small images: its float/index casts stay in range.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    #[allow(clippy::cast_sign_loss)]
    pub fn render(bars: &[Bar], module: f32, degrees: f32, blur: usize) -> (Vec<u8>, usize, usize) {
        let length = module * (2. * bars.len() as f32 + 8.);
        draw((length * 1.2) as usize, module, degrees, blur, |u, v| {
            let (u, v) = (u + bars.len() as f32, v + 5.);
            let i = (u / 2.).floor();
            if i < 0. || u - 2. * i >= 1. || i as usize >= bars.len() {
                return false;
            }
            let bar = bars[i as usize];
            let top = if bar.up() { 0. } else { 3.75 };
            let bottom = if bar.down() { 10. } else { 6.25 };
            (top..bottom).contains(&v)
        })
    }

    /// [`render`] in the middle of twice the area of paper, as on a mail piece.
    pub fn render_on_paper(
        bars: &[Bar],
        module: f32,
        degrees: f32,
        blur: usize,
    ) -> (Vec<u8>, usize, usize) {
        let (symbol, side, _) = render(bars, module, degrees, blur);
        let frame = 2 * side;
        let mut gray = vec![230; frame * frame];
        for y in 0..side {
            gray[(y + side / 2) * frame + side / 2..][..side]
                .copy_from_slice(&symbol[y * side..][..side]);
        }
        (gray, frame, frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::numeric::{f32_usize, usize_f32};

    /// Draw upright bars: pitch 4, width 2, tracker rows 6..10, full rows 0..16.
    fn draw(bars: &[Bar]) -> (Vec<bool>, usize, usize) {
        let (width, height) = (bars.len() * 4 + 16, 32);
        let mut bits = vec![false; width * height];
        for (i, bar) in bars.iter().enumerate() {
            let top = if bar.up() { 8 } else { 14 };
            let bottom = if bar.down() { 24 } else { 18 };
            for y in top..bottom {
                for x in 8 + i * 4..10 + i * 4 {
                    bits[y * width + x] = true;
                }
            }
        }
        (bits, width, height)
    }

    #[test]
    fn reads_bar_states_in_some_direction() {
        use Bar::{Ascender as A, Descender as D, Full as F, Tracker as T};
        let bars = [A, T, F, D, A, F, T, D, A, T, D, F, F];
        let (bits, width, height) = draw(&bars[..]);
        let (rows, limited) = rows(&bits, [width, height], None, false);
        assert!(limited.is_none());
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert!(
            row.bars == bars || row.rotated().bars == bars,
            "{:?}",
            row.bars
        );
    }

    /// Check that `13 * repeats` bars of either kind are read as one whole row, where `place`
    /// tells which bar a point of the image shows and at which share of the height.
    fn check_row(
        [width, height]: [usize; 2],
        repeats: usize,
        place: impl Fn(f32, f32) -> [f32; 2],
    ) {
        use Bar::{Ascender as A, Descender as D, Full as F, Tracker as T};
        let four = [A, T, F, D, A, F, T, D, A, T, D, F, F].repeat(repeats);
        let two = [F, D, D, F, D, F, D, D, D, F, D, F, F].repeat(repeats);
        for (bars, two_state) in [(four, false), (two, true)] {
            let ink = |i: usize| {
                let [x, y] = [i % width, i / width].map(|v| usize_f32(v) + 0.5);
                let [bar, across] = place(x, y);
                let Some(state) = bars.get(f32_usize(bar)).filter(|_| bar >= 0.) else {
                    return false;
                };
                let up = (0. ..0.5).contains(&across) && (state.up() || across > 0.35);
                let down = (0.5..1.).contains(&across) && (state.down() || across < 0.65);
                bar.fract() < 0.5 && (up || down)
            };
            let bits: Vec<bool> = (0..width * height).map(ink).collect();
            let (rows, _) = rows(&bits, [width, height], None, two_state);
            assert_eq!(rows.len(), 1);
            let row = &rows[0];
            assert!(row.bars == bars || row.rotated().bars == bars);
            assert_eq!((row.two_state, row.open), (two_state, [false; 2]));
        }
    }

    #[test]
    fn reads_rows_on_bent_labels() {
        // Around a cylinder, 45 degrees to each side.
        let half = 45_f32.to_radians();
        check_row([600, 60], 4, |x, y| {
            let angle = ((x - 300.) / 240. * half.sin()).asin();
            [(angle / half + 1.) * 26., (y - 10.) / 40.]
        });
    }

    #[test]
    fn reads_rows_seen_at_an_angle() {
        use crate::multiformat::qr_detect::{homography, map};
        // The left end is twice as near as the right one.
        let seen = [[60., 20.], [460., 60.], [460., 100.], [60., 100.]];
        let to_bars = homography(seen, [[0., 0.], [39., 0.], [39., 1.], [0., 1.]]);
        let to_bars = to_bars.expect("a plain quadrilateral");
        check_row([520, 160], 3, |x, y| map(&to_bars, x, y));
    }

    #[test]
    fn equal_bars_have_no_states() {
        let (bits, width, height) = draw(&[Bar::Full; 20]);
        assert!(rows(&bits, [width, height], None, false).0.is_empty());
    }

    #[test]
    fn two_state_level_side_follows_perspective() {
        // Tall and short tops 20 apart; bottoms drift by 2.7 over the row (pitch 7),
        // as under slight perspective.
        let tops: Vec<f64> = (0..40).map(|i| if i % 3 == 0 { 27. } else { 6. }).collect();
        let bottoms: Vec<f64> = (0..40).map(|i| 13. + 2.7 * f64::from(i) / 39.).collect();
        assert!(two_state_cuts(&tops, &bottoms, 7.).is_some());
        // Ends that step on both sides are no two-state row.
        let stepped: Vec<f64> = (0..40).map(|i| if i % 2 == 0 { 9. } else { 15. }).collect();
        assert!(two_state_cuts(&tops, &stepped, 7.).is_none());
    }

    #[test]
    fn components_stream_by_row() {
        // A U shape joins two columns only at its bottom row.
        let (width, height) = (7, 8);
        let mut bits = vec![false; width * height];
        for y in 0..height {
            for x in [1, 2, 4, 5] {
                bits[y * width + x] = true;
            }
        }
        let (apart, stopped) = blobs(&bits, [width, height], None, (0..=100, SOLID), false);
        assert_eq!((apart.len(), stopped), (2, None));
        bits[(height - 1) * width + 3] = true;
        let (joined, stopped) = blobs(&bits, [width, height], None, (0..=100, SOLID), false);
        assert_eq!((joined.len(), stopped), (1, None));
        // One component of both columns, centred between them.
        assert!((joined[0].c[0] - apart[0].c[0].midpoint(apart[1].c[0])).abs() < 1e-9);
        // The same with the changes of the rows at hand.
        let changes = RowOffsets::new(&bits, width, height);
        let (known, _) = blobs(
            &bits,
            [width, height],
            Some(&changes),
            (0..=100, SOLID),
            false,
        );
        assert_eq!(format!("{known:?}"), format!("{joined:?}"));
    }
}
