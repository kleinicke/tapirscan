//! `DotCode` localization: dot-like connected components are grown into
//! checkerboard lattices.
//!
//! The nearest dots of a symbol are its diagonal neighbours, which give the
//! module basis around a seed. The lattice grows from dot to dot, the basis
//! following perspective and curvature, and its extent gives the symbol size.
//! A fitted homography predicts the unlit positions, the grayscale frame is
//! sampled at every position against the always-light cells beside it, and the
//! check words decide between the sizes and the two rotations that fit the
//! checkerboard.
use std::collections::{BinaryHeap, HashMap, HashSet};

use crate::numeric::{f32_isize, usize_f32};
use crate::qr_detect::{homography, map};
use crate::{Detection, binarization, dotcode, regions};

/// Dot-like components examined per binary image.
const MAX_DOTS: usize = 40_000;
/// Lattices sampled and decoded per binary image.
const MAX_PATCHES: usize = 48;
/// Fewest dots of a lattice worth decoding.
const MIN_DOTS: usize = 12;
/// Most check words of the smallest codes, see [`plausible`].
const SMALL_CODE: usize = 4;
/// Least percentage of positions with a dot in the smallest codes.
const SMALL_FILL: usize = 45;
/// Nearest similar dots remembered per dot.
const NEIGHBOURS: usize = 12;

type Point = [f32; 2];

#[derive(Clone, Copy, Debug)]
struct Dot {
    center: Point,
    /// Diameter of the disk of the same area.
    size: f32,
}

#[derive(Clone, Copy)]
struct Run {
    start: usize,
    end: usize,
    label: usize,
}

#[derive(Clone, Copy)]
struct Blob {
    parent: usize,
    area: usize,
    sum: [u64; 2],
    min: [usize; 2],
    max: [usize; 2],
}

fn root(blobs: &mut [Blob], mut at: usize) -> usize {
    while blobs[at].parent != at {
        blobs[at].parent = blobs[blobs[at].parent].parent;
        at = blobs[at].parent;
    }
    at
}

fn join(blobs: &mut [Blob], a: usize, b: usize) -> usize {
    let (a, b) = (root(blobs, a), root(blobs, b));
    if a == b {
        return a;
    }
    let (keep, gone) = (a.min(b), a.max(b));
    let other = blobs[gone];
    let blob = &mut blobs[keep];
    blob.area += other.area;
    for axis in 0..2 {
        blob.sum[axis] += other.sum[axis];
        blob.min[axis] = blob.min[axis].min(other.min[axis]);
        blob.max[axis] = blob.max[axis].max(other.max[axis]);
    }
    blobs[gone].parent = keep;
    keep
}

/// The compact four-connected components of the set pixels: diagonal neighbour
/// dots often touch at a corner.
fn dots(bits: &[bool], [width, height]: [usize; 2]) -> (Vec<Dot>, bool) {
    let limit = (width.min(height) / 6).max(4);
    let mut blobs: Vec<Blob> = Vec::new();
    let (mut above, mut here): (Vec<Run>, Vec<Run>) = (Vec::new(), Vec::new());
    let mut offsets = Vec::new();
    for (y, row) in bits.chunks_exact(width).take(height).enumerate() {
        crate::transition_offsets_into(row, &mut offsets);
        here.clear();
        let mut next = 0;
        for (k, pair) in offsets.windows(2).enumerate() {
            if row[0] != k.is_multiple_of(2) {
                continue;
            }
            let (start, end) = (pair[0], pair[1]);
            let length = end - start;
            let label = blobs.len();
            blobs.push(Blob {
                parent: label,
                area: length,
                sum: [(start + end - 1, length), (2 * y, length)]
                    .map(|(twice, n)| twice as u64 * n as u64 / 2),
                min: [start, y],
                max: [end - 1, y],
            });
            while next < above.len() && above[next].end <= start {
                next += 1;
            }
            let mut joined = label;
            for run in above[next..].iter().take_while(|run| run.start < end) {
                joined = join(&mut blobs, joined, run.label);
            }
            here.push(Run {
                start,
                end,
                label: joined,
            });
        }
        std::mem::swap(&mut above, &mut here);
    }
    let mut found = Vec::new();
    for (i, blob) in blobs.iter().enumerate() {
        if blob.parent != i || blob.area < 4 {
            continue;
        }
        let extent = [0, 1].map(|axis| blob.max[axis] - blob.min[axis] + 1);
        let (long, short) = (extent[0].max(extent[1]), extent[0].min(extent[1]));
        // Round or square dots, possibly foreshortened or turned.
        if long > limit || long > 2 * short + 1 || 100 * blob.area < 45 * long * short {
            continue;
        }
        if found.len() == MAX_DOTS {
            return (found, true);
        }
        let area = usize_f32(blob.area);
        found.push(Dot {
            center: blob.sum.map(|sum| {
                #[allow(clippy::cast_precision_loss, reason = "a centre within the image")]
                let sum = sum as f32;
                sum / area + 0.5
            }),
            size: (area * 4. / std::f32::consts::PI).sqrt(),
        });
    }
    (found, false)
}

/// How one pass finds its dots.
#[derive(Clone, Copy)]
enum Pass {
    Image(usize),
    /// See [`cores`]: the share of the local range, and light dots.
    Core(u32, bool),
}

impl Pass {
    /// Whether Low runs the pass: one threshold and one core share per polarity.
    const fn quick(self) -> bool {
        matches!(self, Self::Image(0 | 2) | Self::Core(40, _))
    }
}

const PASSES: [Pass; 8] = [
    Pass::Image(0),
    Pass::Image(1),
    Pass::Image(2),
    Pass::Image(3),
    Pass::Core(40, false),
    Pass::Core(40, true),
    Pass::Core(25, false),
    Pass::Core(25, true),
];

/// Side of the tiles whose extremes set the threshold of [`cores`].
const TILE: usize = 8;

/// The darkest and lightest pixel in and next to every tile.
fn ranges(gray: &[u8], [width, height]: [usize; 2]) -> Vec<(u8, u8)> {
    let (columns, rows) = (width.div_ceil(TILE), height.div_ceil(TILE));
    let mut tiles = vec![(u8::MAX, u8::MIN); columns * rows];
    for (y, row) in gray.chunks_exact(width).take(height).enumerate() {
        let line = &mut tiles[y / TILE * columns..][..columns];
        for ((low, high), pixels) in line.iter_mut().zip(row.chunks(TILE)) {
            for &v in pixels {
                *low = (*low).min(v);
                *high = (*high).max(v);
            }
        }
    }
    (0..columns * rows)
        .map(|i| {
            let (column, row) = (i % columns, i / columns);
            let (mut low, mut high) = (u8::MAX, u8::MIN);
            for y in row.saturating_sub(1)..(row + 2).min(rows) {
                for x in column.saturating_sub(1)..(column + 2).min(columns) {
                    low = low.min(tiles[y * columns + x].0);
                    high = high.max(tiles[y * columns + x].1);
                }
            }
            (low, high)
        })
        .collect()
}

/// The pixels in the darkest `share` percent of the range around them, or the
/// lightest if `inverted`: the centres of dots whose rims a threshold between
/// ink and paper would join. `ranges` are those of [`ranges`].
fn cores(
    gray: &[u8],
    [width, height]: [usize; 2],
    ranges: &[(u8, u8)],
    share: u32,
    inverted: bool,
) -> Vec<bool> {
    let columns = width.div_ceil(TILE);
    // The values set in each tile, both ends included.
    let bounds: Vec<(u8, u8)> = ranges
        .iter()
        .map(|&(low, high)| {
            if high - low < 40 {
                return (1, 0);
            }
            let depth = u8::try_from(u32::from(high - low) * share / 100).expect("below the range");
            if inverted {
                (high - depth + 1, u8::MAX)
            } else {
                (0, low + depth - 1)
            }
        })
        .collect();
    let mut bits = vec![false; width * height];
    for (y, (out, row)) in bits
        .chunks_exact_mut(width)
        .zip(gray.chunks_exact(width))
        .enumerate()
    {
        let line = &bounds[y / TILE * columns..][..columns];
        for ((out, pixels), &(from, to)) in out.chunks_mut(TILE).zip(row.chunks(TILE)).zip(line) {
            for (bit, &v) in out.iter_mut().zip(pixels) {
                *bit = (from..=to).contains(&v);
            }
        }
    }
    bits
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn along(origin: Point, u: Point, v: Point, across: f32, down: f32) -> Point {
    [0, 1].map(|k| origin[k] + across * u[k] + down * v[k])
}

fn length(a: Point) -> f32 {
    a[0].hypot(a[1])
}

/// Up to [`NEIGHBOURS`] nearest dots of a similar size, nearest first.
fn neighbours(dots: &[Dot]) -> Vec<Vec<(f32, usize)>> {
    // One grid per octave of dot size, with cells as wide as the search radius.
    let reach = |octave: i32| 9. * 2f32.powi(octave + 1);
    let octave = |size: f32| {
        #[allow(clippy::cast_possible_truncation, reason = "the size is a few pixels")]
        {
            size.log2().floor() as i32
        }
    };
    let cell = |p: Point, o: i32| {
        (
            o,
            f32_isize((p[0] / reach(o)).floor()),
            f32_isize((p[1] / reach(o)).floor()),
        )
    };
    let mut grid: HashMap<(i32, isize, isize), Vec<usize>> = HashMap::new();
    for (i, dot) in dots.iter().enumerate() {
        grid.entry(cell(dot.center, octave(dot.size)))
            .or_default()
            .push(i);
    }
    dots.iter()
        .enumerate()
        .map(|(i, dot)| {
            let mut near: Vec<(f32, usize)> = Vec::new();
            let own = octave(dot.size);
            for o in own - 1..=own + 1 {
                let (_, x, y) = cell(dot.center, o);
                for y in y - 1..=y + 1 {
                    for x in x - 1..=x + 1 {
                        for &j in grid.get(&(o, x, y)).into_iter().flatten() {
                            let other = dots[j];
                            let distance = length(sub(other.center, dot.center));
                            if j != i
                                && other.size < 1.7 * dot.size
                                && dot.size < 1.7 * other.size
                                && distance < 8. * dot.size.max(other.size)
                            {
                                near.push((distance, j));
                            }
                        }
                    }
                }
            }
            near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            near.truncate(NEIGHBOURS);
            near
        })
        .collect()
}

/// The module basis around a seed, from the diagonal neighbour vectors of the
/// seed and the dots next to it.
fn basis(dots: &[Dot], near: &[Vec<(f32, usize)>], seed: usize) -> Option<[Point; 2]> {
    let local: Vec<usize> = std::iter::once(seed)
        .chain(near[seed].iter().take(8).map(|n| n.1))
        .collect();
    let mut shortest: Vec<f32> = local
        .iter()
        .filter_map(|&i| near[i].first().map(|n| n.0))
        .collect();
    if shortest.len() < 4 {
        return None;
    }
    shortest.sort_by(f32::total_cmp);
    // The lower quartile: where most dots have only neighbours two modules away,
    // the median would give the lattice of every second dot.
    let pitch = shortest[(shortest.len() - 1) / 4];
    // Diagonal vectors, turned into the half plane to the right.
    let vectors: Vec<Point> = local
        .iter()
        .flat_map(|&i| {
            near[i]
                .iter()
                .filter(move |n| n.0 > 0.8 * pitch && n.0 < 1.25 * pitch)
                .map(move |n| sub(dots[n.1].center, dots[i].center))
        })
        .map(|v| if v[0] < 0. { [-v[0], -v[1]] } else { v })
        .collect();
    let first = *vectors.first()?;
    let cosine = |a: Point, b: Point| (a[0] * b[0] + a[1] * b[1]) / (length(a) * length(b));
    let mut sums = [[0.; 2]; 2];
    let mut counts = [0usize; 2];
    for &v in &vectors {
        let c = cosine(v, first);
        let group = if c.abs() > 0.85 {
            0
        } else if c.abs() < 0.5 {
            1
        } else {
            continue;
        };
        // Opposite directions of one diagonal differ only by their sign.
        let reference = match (group, counts[1]) {
            (0, _) => first,
            (_, 0) => v,
            _ => sums[1],
        };
        let sign = if cosine(v, reference) < 0. { -1. } else { 1. };
        sums[group] = along(sums[group], v, [0.; 2], sign, 0.);
        counts[group] += 1;
    }
    if counts[0] + counts[1] < 3 || 4 * (counts[0] + counts[1]) < 3 * vectors.len() {
        return None;
    }
    let a = [0, 1].map(|k| sums[0][k] / usize_f32(counts[0]));
    let b = if counts[1] > 0 {
        [0, 1].map(|k| sums[1][k] / usize_f32(counts[1]))
    } else {
        [a[1], -a[0]]
    };
    let mut u = [0, 1].map(|k| f32::midpoint(a[k], b[k]));
    let mut v = [0, 1].map(|k| f32::midpoint(a[k], -b[k]));
    // Never mirrored: `v` lies a quarter turn after `u`.
    if u[0] * v[1] - u[1] * v[0] < 0. {
        v = [-v[0], -v[1]];
    }
    // Keep the axis nearer to the horizontal as `u`.
    if u[0].abs() < u[1].abs() {
        (u, v) = (v, [-u[0], -u[1]]);
    }
    if u[0] < 0. {
        (u, v) = ([-u[0], -u[1]], [-v[0], -v[1]]);
    }
    Some([u, v])
}

/// A dot placed on the lattice.
#[derive(Clone, Copy)]
struct Node {
    dot: usize,
    at: [i32; 2],
}

#[derive(PartialEq)]
struct Step {
    distance: f32,
    from: usize,
    to: usize,
}

impl Eq for Step {}

impl Ord for Step {
    /// Shorter steps first out of a max-heap.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .distance
            .total_cmp(&self.distance)
            .then(other.from.cmp(&self.from))
            .then(other.to.cmp(&self.to))
    }
}

impl PartialOrd for Step {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Grow a lattice from `seed` over dots not claimed by an earlier one.
fn grow(
    dots: &[Dot],
    near: &[Vec<(f32, usize)>],
    seed: usize,
    first: [Point; 2],
    claimed: &[bool],
) -> Vec<Node> {
    let mut nodes = vec![Node {
        dot: seed,
        at: [0, 0],
    }];
    let mut bases = vec![first];
    let mut placed = HashSet::from([seed]);
    let mut cells = HashSet::from([[0, 0]]);
    let mut queue: BinaryHeap<Step> = near[seed]
        .iter()
        .map(|&(distance, to)| Step {
            distance,
            from: 0,
            to,
        })
        .collect();
    let mut bounds = [[0i32; 2]; 2];
    while let Some(Step { from, to, .. }) = queue.pop() {
        if claimed[to] || placed.contains(&to) {
            continue;
        }
        let [u, v] = bases[from];
        let delta = sub(dots[to].center, dots[nodes[from].dot].center);
        let det = u[0] * v[1] - u[1] * v[0];
        let exact = [
            (delta[0] * v[1] - delta[1] * v[0]) / det,
            (u[0] * delta[1] - u[1] * delta[0]) / det,
        ];
        let whole = exact.map(f32::round);
        if (0..2).any(|k| (exact[k] - whole[k]).abs() > 0.3 || whole[k].abs() > 3.) {
            continue;
        }
        let offset =
            whole.map(|w| i32::try_from(f32_isize(w)).expect("a step of at most three modules"));
        let reach = offset[0].abs() + offset[1].abs();
        if reach == 0 || reach > 4 || reach % 2 != 0 {
            continue;
        }
        let at = [0, 1].map(|k| nodes[from].at[k] + offset[k]);
        if cells.contains(&at) {
            continue;
        }
        let grown = [0, 1].map(|k| [bounds[k][0].min(at[k]), bounds[k][1].max(at[k])]);
        if grown.iter().any(|b| b[1] - b[0] >= 200) {
            continue;
        }
        bounds = grown;
        // Follow the local scale and angle.
        let error = sub(delta, along([0.; 2], u, v, whole[0], whole[1]));
        let norm = whole[0] * whole[0] + whole[1] * whole[1];
        let next = [(u, whole[0]), (v, whole[1])]
            .map(|(axis, w)| along(axis, error, [0.; 2], 0.5 * w / norm, 0.));
        let index = nodes.len();
        nodes.push(Node { dot: to, at });
        bases.push(next);
        placed.insert(to);
        cells.insert(at);
        queue.extend(near[to].iter().map(|&(distance, to)| Step {
            distance,
            from: index,
            to,
        }));
    }
    nodes
}

/// Least-squares homography from lattice to image coordinates.
fn fit(points: &[(Point, Point)]) -> Option<[f32; 8]> {
    let count = usize_f32(points.len());
    let mean = |pick: fn(&(Point, Point)) -> Point| {
        points.iter().fold([0.; 2], |sum, p| {
            let q = pick(p);
            [sum[0] + q[0] / count, sum[1] + q[1] / count]
        })
    };
    let (from, to) = (mean(|p| p.0), mean(|p| p.1));
    let spread = |pick: fn(&(Point, Point)) -> Point, centre: Point| {
        (points
            .iter()
            .map(|p| length(sub(pick(p), centre)))
            .sum::<f32>()
            / count)
            .max(1e-3)
    };
    let (unit_from, unit_to) = (spread(|p| p.0, from), spread(|p| p.1, to));
    let mut normal = [[0f64; 9]; 8];
    for &(p, q) in points {
        let [x, y] = sub(p, from).map(|c| f64::from(c / unit_from));
        let [a, b] = sub(q, to).map(|c| f64::from(c / unit_to));
        for row in [
            [x, y, 1., 0., 0., 0., -a * x, -a * y, a],
            [0., 0., 0., x, y, 1., -b * x, -b * y, b],
        ] {
            for i in 0..8 {
                for j in 0..9 {
                    normal[i][j] += row[i] * row[j];
                }
            }
        }
    }
    for col in 0..8 {
        let pivot =
            (col..8).max_by(|&i, &j| normal[i][col].abs().total_cmp(&normal[j][col].abs()))?;
        if normal[pivot][col].abs() < 1e-9 {
            return None;
        }
        normal.swap(pivot, col);
        let lead = normal[col];
        for (i, row) in normal.iter_mut().enumerate() {
            if i != col {
                let factor = row[col] / lead[col];
                for (value, l) in row.iter_mut().zip(lead) {
                    *value -= factor * l;
                }
            }
        }
    }
    #[allow(
        clippy::cast_possible_truncation,
        reason = "normalized coefficients of order one"
    )]
    let h: [f32; 8] = std::array::from_fn(|i| (normal[i][8] / normal[i][i]) as f32);
    // Undo the normalization of both sides, through four image points.
    let unit: [Point; 4] = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]];
    let source = unit.map(|p| along(from, p, [0.; 2], unit_from, 0.));
    let target = unit.map(|p| along(to, map(&h, p[0], p[1]), [0.; 2], unit_to, 0.));
    homography(source, target)
}

/// The grayscale value at a point, bilinear; `None` outside the frame.
fn value(gray: &[u8], [width, height]: [usize; 2], p: Point) -> Option<f32> {
    let (x, y) = (p[0] - 0.5, p[1] - 0.5);
    if !(x > -0.5 && y > -0.5 && x < usize_f32(width) - 0.5 && y < usize_f32(height) - 0.5) {
        return None;
    }
    let (x, y) = (x.max(0.), y.max(0.));
    let (left, top) = (x.floor(), y.floor());
    let (fx, fy) = (x - left, y - top);
    let left = f32_isize(left).cast_unsigned();
    let top = f32_isize(top).cast_unsigned();
    let (right, bottom) = ((left + 1).min(width - 1), (top + 1).min(height - 1));
    let at = |x: usize, y: usize| f32::from(gray[y * width + x]);
    Some(
        (at(left, top) * (1. - fx) + at(right, top) * fx) * (1. - fy)
            + (at(left, bottom) * (1. - fx) + at(right, bottom) * fx) * fy,
    )
}

/// A lattice with a fitted geometry.
struct Lattice {
    transform: [f32; 8],
    /// Measured minus fitted position of every placed dot.
    residuals: HashMap<[i32; 2], Point>,
    /// Smallest and largest lattice coordinate per axis.
    bounds: [[i32; 2]; 2],
}

fn coordinates(at: [i32; 2]) -> Point {
    at.map(|c| f32::from(i16::try_from(c).expect("lattice spans stay below 200")))
}

impl Lattice {
    fn new(dots: &[Dot], nodes: &[Node]) -> Option<Self> {
        let all: Vec<(Point, Point)> = nodes
            .iter()
            .map(|n| (coordinates(n.at), dots[n.dot].center))
            .collect();
        let rough = fit(&all)?;
        let module = length(sub(map(&rough, 1., 0.), map(&rough, 0., 0.)));
        let close: Vec<(Point, Point)> = all
            .iter()
            .copied()
            .filter(|&(p, q)| length(sub(map(&rough, p[0], p[1]), q)) < 0.35 * module)
            .collect();
        let transform = if close.len() >= MIN_DOTS && close.len() < all.len() {
            fit(&close)?
        } else {
            rough
        };
        let residuals = nodes
            .iter()
            .map(|n| {
                let p = coordinates(n.at);
                (n.at, sub(dots[n.dot].center, map(&transform, p[0], p[1])))
            })
            .collect();
        let bounds = [0, 1].map(|k| {
            let axis = nodes.iter().map(|n| n.at[k]);
            [axis.clone().min().unwrap_or(0), axis.max().unwrap_or(0)]
        });
        Some(Self {
            transform,
            residuals,
            bounds,
        })
    }

    /// The image position of a lattice cell: the fitted one, moved by what the
    /// dots around it are off.
    fn position(&self, at: [i32; 2]) -> Point {
        let p = coordinates(at);
        let fitted = map(&self.transform, p[0], p[1]);
        if let Some(&r) = self.residuals.get(&at) {
            return along(fitted, r, [0.; 2], 1., 0.);
        }
        for radius in [2, 4] {
            let (mut sum, mut count) = ([0.; 2], 0.);
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    if let Some(&r) = self.residuals.get(&[at[0] + dx, at[1] + dy]) {
                        sum = along(sum, r, [0.; 2], 1., 0.);
                        count += 1.;
                    }
                }
            }
            if count > 0. {
                return along(fitted, sum, [0.; 2], 1. / count, 0.);
            }
        }
        fitted
    }

    /// Mean value of a disk of a quarter module around a cell.
    fn disk(&self, gray: &[u8], size: [usize; 2], at: [i32; 2]) -> Option<f32> {
        let centre = self.position(at);
        let p = coordinates(at);
        let origin = map(&self.transform, p[0], p[1]);
        let u = sub(map(&self.transform, p[0] + 1., p[1]), origin);
        let v = sub(map(&self.transform, p[0], p[1] + 1.), origin);
        let mut sum = 0.;
        for (i, j) in [(0., 0.), (0.22, 0.), (-0.22, 0.), (0., 0.22), (0., -0.22)] {
            sum += value(gray, size, along(centre, u, v, i, j))?;
        }
        Some(sum / 5.)
    }
}

/// Dot darkness of every cell of the box `[left, top]` to `[right, bottom]`
/// widened by one cell, relative to the light cells beside each position.
struct Samples {
    origin: [i32; 2],
    width: usize,
    dark: Vec<f32>,
}

impl Samples {
    fn new(lattice: &Lattice, gray: &[u8], size: [usize; 2], inverted: bool) -> Self {
        let origin = [lattice.bounds[0][0] - 1, lattice.bounds[1][0] - 1];
        let span = |k: usize| {
            usize::try_from(lattice.bounds[k][1] - lattice.bounds[k][0] + 3)
                .expect("ordered bounds")
        };
        let (width, height) = (span(0), span(1));
        let cell = |x: usize, y: usize| {
            [
                origin[0] + i32::try_from(x).expect("below 203"),
                origin[1] + i32::try_from(y).expect("below 203"),
            ]
        };
        let values: Vec<Option<f32>> = (0..width * height)
            .map(|i| {
                let v = lattice.disk(gray, size, cell(i % width, i / width))?;
                Some(if inverted { 255. - v } else { v })
            })
            .collect();
        let lit = |at: [i32; 2]| (at[0] + at[1]).rem_euclid(2) == 0;
        let mut ink: Vec<f32> = lattice
            .residuals
            .keys()
            .filter_map(|&at| {
                let x = usize::try_from(at[0] - origin[0]).ok()?;
                let y = usize::try_from(at[1] - origin[1]).ok()?;
                values[y * width + x]
            })
            .collect();
        ink.sort_by(f32::total_cmp);
        let ink = ink.get(ink.len() / 2).copied().unwrap_or(0.);
        let dark = (0..width * height)
            .map(|i| {
                let (x, y) = (i % width, i / width);
                let Some(v) = values[i] else { return 0. };
                if !lit(cell(x, y)) {
                    return 0.;
                }
                let (mut light, mut count) = (0., 0.);
                for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let nx = x.checked_add_signed(dx).filter(|&n| n < width);
                    let ny = y.checked_add_signed(dy).filter(|&n| n < height);
                    if let (Some(nx), Some(ny)) = (nx, ny)
                        && let Some(l) = values[ny * width + nx]
                    {
                        light += l;
                        count += 1.;
                    }
                }
                let light = if count > 0. { light / count } else { 255. };
                ((light - v) / (light - ink).max(16.)).clamp(0., 1.)
            })
            .collect();
        Self {
            origin,
            width,
            dark,
        }
    }

    fn get(&self, at: [i32; 2]) -> f32 {
        let x = usize::try_from(at[0] - self.origin[0]).ok();
        let y = usize::try_from(at[1] - self.origin[1]).ok();
        match (x, y) {
            (Some(x), Some(y)) if x < self.width => {
                self.dark.get(y * self.width + x).copied().unwrap_or(0.)
            }
            _ => 0.,
        }
    }
}

/// The candidate extents of one axis: as seen, a cell wider on a side whose
/// edge line may be unlit, or a cell narrower where the edge holds one stray dot.
fn edges(nodes: &[Node], axis: usize, [low, high]: [i32; 2]) -> [Vec<(i32, i32)>; 2] {
    let single = |line: i32| nodes.iter().filter(|n| n.at[axis] == line).count() == 1;
    let side = |line: i32, outward: i32| {
        let mut options = vec![(line, 0), (line + outward, 1)];
        if single(line) {
            options.push((line - outward, 1));
        }
        options
    };
    [side(low, -1), side(high, 1)]
}

/// Whether a read of the smallest codes has evidence beyond its check words.
/// Their few check words also accept the repeating patterns of print and
/// texture, so they must read without a correction and show the dots that a
/// symbol has on more than half of its positions.
fn plausible(read: &dotcode::Read, dots: usize, positions: usize) -> bool {
    read.check_words > SMALL_CODE || read.corrected == 0 && 100 * dots >= SMALL_FILL * positions
}

/// A decoded lattice: the read and the outline of the symbol.
fn decode(
    lattice: &Lattice,
    samples: &Samples,
    nodes: &[Node],
) -> Option<(dotcode::Read, [Point; 4])> {
    let [lefts, rights] = edges(nodes, 0, lattice.bounds[0]);
    let [tops, bottoms] = edges(nodes, 1, lattice.bounds[1]);
    let mut boxes = Vec::new();
    for &(left, a) in &lefts {
        for &(right, b) in &rights {
            for &(top, c) in &tops {
                for &(bottom, d) in &bottoms {
                    let (Ok(w), Ok(h)) = (
                        usize::try_from(right - left + 1),
                        usize::try_from(bottom - top + 1),
                    ) else {
                        continue;
                    };
                    let changes = a + b + c + d;
                    if changes <= 2 && dotcode::valid_size(w, h) {
                        boxes.push((changes, [left, top], [w, h]));
                    }
                }
            }
        }
    }
    boxes.sort_unstable();
    let mut grid = Vec::new();
    for (_, [left, top], [w, h]) in boxes {
        for turn in 0..4 {
            let (width, height) = if turn % 2 == 0 { (w, h) } else { (h, w) };
            // The lattice cell of the symbol's column and row.
            let cell = |column: i32, row: i32| {
                let (w, h) = (
                    i32::try_from(w).expect("at most 202"),
                    i32::try_from(h).expect("at most 202"),
                );
                match turn {
                    0 => [left + column, top + row],
                    1 => [left + w - 1 - row, top + column],
                    2 => [left + w - 1 - column, top + h - 1 - row],
                    _ => [left + row, top + h - 1 - column],
                }
            };
            let origin = cell(0, 0);
            // Dots fall on even cells of the lattice and of the symbol.
            if (origin[0] + origin[1]).rem_euclid(2) != 0 {
                continue;
            }
            grid.clear();
            for row in 0..height {
                for column in 0..width {
                    let at = cell(
                        i32::try_from(column).expect("at most 202"),
                        i32::try_from(row).expect("at most 202"),
                    );
                    grid.push(samples.get(at));
                }
            }
            if let Some(read) = dotcode::decode_grid(&grid, width, height)
                && plausible(&read, nodes.len(), width * height / 2)
            {
                let edge = |n: usize| usize_f32(n) - 0.5;
                let corners = [
                    [-0.5, -0.5],
                    [edge(width), -0.5],
                    [edge(width), edge(height)],
                    [-0.5, edge(height)],
                ];
                let polygon = corners.map(|[x, y]| {
                    let o = coordinates(origin);
                    let ex = sub(coordinates(cell(1, 0)), o);
                    let ey = sub(coordinates(cell(0, 1)), o);
                    let p = along(o, ex, ey, x, y);
                    map(&lattice.transform, p[0], p[1])
                });
                return Some((read, polygon));
            }
        }
    }
    None
}

fn inside(polygon: &[Point; 4], point: Point) -> bool {
    let sides = (0..4).map(|i| {
        let from = polygon[i];
        let edge = sub(polygon[(i + 1) % 4], from);
        let offset = sub(point, from);
        edge[0] * offset[1] - edge[1] * offset[0] > 0.
    });
    sides.clone().all(|s| s) || sides.clone().all(|s| !s)
}

/// Read `DotCode` symbols from the binary images.
pub fn detect(
    width: usize,
    height: usize,
    regions: &mut regions::Regions,
    images: &mut binarization::Images<'_>,
    scanner: usize,
) -> (Vec<Detection>, bool) {
    let size = [width, height];
    let gray = images.gray();
    let mut results: Vec<Detection> = Vec::new();
    let mut limited = false;
    if width == 0 || height == 0 {
        return (results, limited);
    }
    let mut tiles = None;
    // The binary images as they are, then the cores of the dots: large or
    // blurred dots run into their diagonal neighbours.
    for pass in PASSES
        .into_iter()
        .filter(|pass| scanner > 0 || pass.quick())
    {
        let (bits, mode) = match pass {
            Pass::Image(mode) if images.is_duplicate(mode) => continue,
            Pass::Image(mode) => (std::borrow::Cow::Borrowed(images.get(mode)), mode),
            Pass::Core(share, inverted) => (
                cores(
                    gray,
                    size,
                    tiles.get_or_insert_with(|| ranges(gray, size)),
                    share,
                    inverted,
                )
                .into(),
                if inverted { 2 } else { 0 },
            ),
        };
        let (dots, cut) = dots(&bits, size);
        limited |= cut;
        if dots.len() < MIN_DOTS {
            continue;
        }
        let near = neighbours(&dots);
        let mut claimed: Vec<bool> = dots
            .iter()
            .map(|d| results.iter().any(|r| inside(&r.polygon, d.center)))
            .collect();
        let mut patches = Vec::new();
        for seed in 0..dots.len() {
            if claimed[seed] {
                continue;
            }
            let Some(first) = basis(&dots, &near, seed) else {
                continue;
            };
            let nodes = grow(&dots, &near, seed, first, &claimed);
            if nodes.len() >= MIN_DOTS {
                for node in &nodes {
                    claimed[node.dot] = true;
                }
                patches.push(nodes);
            }
        }
        patches.sort_by_key(|nodes| std::cmp::Reverse(nodes.len()));
        limited |= patches.len() > MAX_PATCHES;
        for nodes in patches.iter().take(MAX_PATCHES) {
            let Some(lattice) = Lattice::new(&dots, nodes) else {
                continue;
            };
            let [w, h] = lattice.bounds.map(|b| b[1] - b[0] + 1);
            // About half of the positions of a symbol carry a dot.
            let positions = usize::try_from(w * h / 2).unwrap_or(usize::MAX);
            if w < 4 || h < 4 || 10 * nodes.len() < 3 * positions {
                continue;
            }
            let samples = Samples::new(&lattice, gray, size, mode >= 2);
            let Some((read, polygon)) = decode(&lattice, &samples, nodes) else {
                continue;
            };
            let share = usize_f32(read.corrected) / usize_f32(read.check_words.max(1));
            regions.add("DotCode", polygon, 1. - share.min(1.), nodes.len());
            results.push(Detection {
                assembled_rows: false,
                bytes: Some(read.bytes),
                structured_append: read.structured_append,
                reader_initialization: read.reader_initialization,
                linked: false,
                addon: None,
                codabar_start_stop: None,
                format: "DotCode".into(),
                text: read.text,
                polygon,
                support: nodes.len(),
                error: usize_f32(read.corrected),
                gs1: read.gs1,
            });
        }
    }
    (results, limited)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dotcode::tests::{PLAIN, grid};

    /// A white image of the symbol with a quiet zone of three modules, turned
    /// by `degrees` and 4x4 supersampled.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    #[allow(clippy::cast_sign_loss)] // test renderer: small positive coordinates
    fn render(module: f32, degrees: f32, inverted: bool) -> (Vec<u8>, usize) {
        let (columns, rows) = (PLAIN.0, PLAIN.1.len());
        let dots = grid(PLAIN);
        let extent = [columns as f32 + 6., rows as f32 + 6.];
        let side = (extent[0].hypot(extent[1]) * module) as usize;
        let (sin, cos) = degrees.to_radians().sin_cos();
        let centre = side as f32 / 2.;
        let gray = (0..side * side)
            .map(|i| {
                let mut ink = 0;
                for sample in 0..16 {
                    let x = (i % side) as f32 + (sample % 4) as f32 / 4. + 0.125 - centre;
                    let y = (i / side) as f32 + (sample / 4) as f32 / 4. + 0.125 - centre;
                    let column = (x * cos + y * sin) / module + columns as f32 / 2.;
                    let row = (y * cos - x * sin) / module + rows as f32 / 2.;
                    let (c, r) = (column.floor(), row.floor());
                    if c >= 0. && r >= 0. && (c as usize) < columns && (r as usize) < rows {
                        let lit = dots[r as usize * columns + c as usize] > 0.5
                            && (c as usize + r as usize).is_multiple_of(2);
                        if lit && (column - c - 0.5).hypot(row - r - 0.5) < 0.4 {
                            ink += 1;
                        }
                    }
                }
                let value = u8::try_from(235 - ink * 13).unwrap();
                if inverted { 255 - value } else { value }
            })
            .collect();
        (gray, side)
    }

    #[test]
    fn reads_turned_and_inverted_symbols() {
        for module in [4., 7.5] {
            for degrees in [0., 17., 90., 135., 180., 263.] {
                for inverted in [false, true] {
                    let (gray, side) = render(module, degrees, inverted);
                    // Low and the modes above it.
                    for scanner in [0, 1] {
                        let mut images = binarization::Images::new(&gray, side, side);
                        let mut regions = regions::Regions::default();
                        let (reads, _) = detect(side, side, &mut regions, &mut images, scanner);
                        let texts: Vec<&str> = reads.iter().map(|r| r.text.as_str()).collect();
                        assert_eq!(
                            texts,
                            ["Tapirscan DotCode 2026"],
                            "module {module} degrees {degrees} inverted {inverted} mode {scanner}"
                        );
                    }
                }
            }
        }
    }
}
