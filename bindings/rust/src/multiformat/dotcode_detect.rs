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
use crate::Format;
use std::collections::{BinaryHeap, HashSet};

use crate::multiformat::blur::System;
use crate::multiformat::module_fit::rectangle;
use crate::multiformat::numeric::{f32_isize, f32_usize, usize_f32, usize_u32};
use crate::multiformat::patches::{Patch, patches};
use crate::multiformat::qr_detect::{homography, map};
use crate::multiformat::qr_enhance::sharpen;
use crate::multiformat::sampling::Gray;
use crate::multiformat::{Detection, binarization, dotcode, regions, transition_offsets_into};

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
/// How far these may be, in diameters of the larger dot.
const REACH: f32 = 6.5;

type Point = [f32; 2];

#[derive(Clone, Copy, Debug)]
struct Dot {
    center: Point,
    /// Diameter of the disk of the same area.
    size: f32,
}

/// The compact ones among the patches of an image.
fn dots(patches: &[Patch], size: [usize; 2]) -> (Vec<Dot>, bool) {
    let limit = usize_u32((size[0].min(size[1]) / 6).max(4));
    let mut found = Vec::new();
    for patch in patches {
        let extent = patch.extent();
        let (long, short) = (extent[0].max(extent[1]), extent[0].min(extent[1]));
        // Round or square dots, possibly foreshortened or turned.
        if patch.pixels < 4
            || long > limit
            || long > 2 * short + 1
            || 100 * patch.pixels < 45 * long * short
        {
            continue;
        }
        if found.len() == MAX_DOTS {
            return (found, true);
        }
        found.push(Dot {
            center: patch.center(),
            size: (patch.area() * 4. / std::f32::consts::PI).sqrt(),
        });
    }
    (found, false)
}

/// How one pass finds its dots.
#[derive(Clone, Copy)]
enum Pass {
    /// The image of this mode in [`binarization::Images`] of the sharpened frame.
    Image(usize),
    /// See [`cores`]: the share of the local range, and light dots.
    Core(u32, bool),
    /// The same in the sharpened frame.
    SharpCore(u32, bool),
}

/// The dots as they are, then their cores: large or blurred dots run into their diagonal
/// neighbours. In a sharpened frame the gaps between small dots show better, but so does noise.
const PASSES: [Pass; 6] = [
    Pass::Image(0),
    Pass::Image(2),
    Pass::Core(33, false),
    Pass::Core(33, true),
    Pass::SharpCore(25, false),
    Pass::SharpCore(25, true),
];
/// Those of them that Low runs.
const LOW_PASSES: usize = 3;

/// Side of the tiles whose extremes set the threshold of [`cores`].
const TILE: usize = 8;
/// Dots differ from their surroundings by this at least.
const LEAST_CONTRAST: u8 = 20;
/// The same where [`cores`] looks for them.
const LEAST_RANGE: u8 = 40;

/// The darkest and lightest pixel in and next to every tile.
fn ranges(gray: &[u8], [width, _]: [usize; 2]) -> Vec<(u8, u8)> {
    let low = extremes(gray, width, u8::MAX, u8::min);
    low.into_iter()
        .zip(extremes(gray, width, u8::MIN, u8::max))
        .collect()
}

/// The pixels in and next to every tile, `join`ed from the value `none` on.
fn extremes(gray: &[u8], width: usize, none: u8, join: impl Fn(u8, u8) -> u8) -> Vec<u8> {
    let all = |to: &mut [u8], from: &[u8]| {
        for (to, &from) in to.iter_mut().zip(from) {
            *to = join(*to, from);
        }
    };
    let columns = width.div_ceil(TILE);
    let mut across = Vec::new();
    let mut row = vec![none; width];
    for band in gray.chunks(TILE * width) {
        // Row by row, as many pixels at once as the processor can, then along the row.
        row.fill(none);
        band.chunks_exact(width)
            .for_each(|pixels| all(&mut row, pixels));
        let tiles = row.chunks(TILE);
        let tiles: Vec<u8> = tiles.map(|v| v.iter().copied().fold(none, &join)).collect();
        let start = across.len();
        across.extend_from_slice(&tiles);
        all(&mut across[start + 1..], &tiles);
        all(&mut across[start..], &tiles[1..]);
    }
    let mut tiles = across.clone();
    all(&mut tiles[columns..], &across);
    all(&mut tiles, &across[columns..]);
    tiles
}

/// The patches of the pixels in the darkest `share` percent of the range around them, or the
/// lightest if `inverted`: the centres of dots whose rims a threshold between ink and paper
/// would join. `ranges` are those of [`ranges`].
fn cores(
    gray: &[u8],
    [width, height]: [usize; 2],
    ranges: &[(u8, u8)],
    share: u32,
    inverted: bool,
) -> Vec<Patch> {
    // The first value set in each tile and how many are.
    let bounds: Vec<(u8, u8)> = ranges
        .iter()
        .map(|&(low, high)| {
            if high - low < LEAST_RANGE {
                return (0, 0);
            }
            let depth = u32::from(high - low) * share / 100;
            let depth = u8::try_from(depth).expect("below the range");
            (if inverted { high - depth + 1 } else { low }, depth)
        })
        .collect();
    let mut bits = vec![false; width];
    patches(height, |y, offsets| {
        let bounds = &bounds[y / TILE * width.div_ceil(TILE)..];
        let row = &gray[y * width..][..width];
        let set = |v: u8, (from, count): (u8, u8)| v.wrapping_sub(from) < count;
        let (tiles, rest) = row.as_chunks::<TILE>();
        let (out, out_rest) = bits.as_chunks_mut::<TILE>();
        for ((out, tile), &bounds) in out.iter_mut().zip(tiles).zip(bounds) {
            *out = tile.map(|v| set(v, bounds));
        }
        for (bit, &v) in out_rest.iter_mut().zip(rest) {
            *bit = set(v, bounds[tiles.len()]);
        }
        transition_offsets_into(&bits, offsets);
        bits[0]
    })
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

/// Up to [`NEIGHBOURS`] nearest dots of a similar size of every dot, nearest first.
struct Neighbours {
    /// Where those of every dot start, and where those of the last one end.
    starts: Vec<usize>,
    /// Distances and dots.
    near: Vec<(f32, usize)>,
}

impl Neighbours {
    fn new(dots: &[Dot], size: [usize; 2]) -> Self {
        // One grid of cells per octave of dot size.
        let octave = |size: f32| f32_usize(size.log2().max(0.));
        let grids: Vec<Cells> = (0..=dots.iter().map(|dot| octave(dot.size)).max().unwrap_or(0))
            .map(|own| Cells::new(dots, size, 8 << own, |dot| octave(dot.size) == own))
            .collect();
        let mut all = Self {
            starts: vec![0],
            near: Vec::new(),
        };
        let mut near: Vec<(f32, usize)> = Vec::new();
        for (i, dot) in dots.iter().enumerate() {
            near.clear();
            let own = octave(dot.size);
            for (octave, grid) in grids
                .iter()
                .enumerate()
                .take(own + 2)
                .skip(own.saturating_sub(1))
            {
                // Dots of the octave and of a similar size reach this far at most.
                let largest = (1.7 * dot.size).min(usize_f32(2 << octave));
                grid.around(dot.center, REACH * largest.max(dot.size), |j| {
                    let other = dots[j];
                    let [x, y] = sub(other.center, dot.center);
                    let (distance, reach) = (x * x + y * y, REACH * dot.size.max(other.size));
                    if j != i
                        && other.size < 1.7 * dot.size
                        && dot.size < 1.7 * other.size
                        && distance < reach * reach
                    {
                        near.push((distance, j));
                    }
                });
            }
            let nearer =
                |a: &(f32, usize), b: &(f32, usize)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));
            if near.len() > NEIGHBOURS {
                near.select_nth_unstable_by(NEIGHBOURS, nearer);
                near.truncate(NEIGHBOURS);
            }
            near.sort_unstable_by(nearer);
            all.near
                .extend(near.iter().map(|&(square, j)| (square.sqrt(), j)));
            all.starts.push(all.near.len());
        }
        all
    }

    fn of(&self, dot: usize) -> &[(f32, usize)] {
        &self.near[self.starts[dot]..self.starts[dot + 1]]
    }
}

/// Dots by the square cells of the image that they lie in.
struct Cells {
    /// Pixels per side of a cell.
    side: f32,
    /// Cells per row and per column.
    count: [usize; 2],
    /// Where the dots of every cell start in `dots`, and where those of the last one end.
    starts: Vec<usize>,
    dots: Vec<usize>,
}

impl Cells {
    /// Those of the `dots` that it `has` in cells of `pitch` pixels.
    fn new(dots: &[Dot], size: [usize; 2], pitch: usize, has: impl Fn(&Dot) -> bool) -> Self {
        let mut cells = Self {
            side: usize_f32(pitch),
            count: size.map(|pixels| pixels / pitch + 1),
            starts: Vec::new(),
            dots: Vec::new(),
        };
        let place = |dot: &Dot| {
            let [x, y] = dot.center.map(|at| f32_usize(at / cells.side));
            y * cells.count[0] + x
        };
        let mut places: Vec<(usize, usize)> = (dots.iter().enumerate())
            .filter(|(_, dot)| has(dot))
            .map(|(at, dot)| (place(dot), at))
            .collect();
        places.sort_unstable();
        let mut seen = 0;
        for cell in 0..=cells.count[0] * cells.count[1] {
            seen += places[seen..]
                .iter()
                .take_while(|place| place.0 < cell)
                .count();
            cells.starts.push(seen);
        }
        cells.dots = places.into_iter().map(|place| place.1).collect();
        cells
    }

    /// Calls `see` with the dots of all cells within `reach` of a place.
    fn around(&self, at: Point, reach: f32, mut see: impl FnMut(usize)) {
        let [columns, rows] = [0, 1].map(|axis| {
            let cell = |place: f32| f32_usize(place / self.side).min(self.count[axis] - 1);
            [cell(at[axis] - reach), cell(at[axis] + reach)]
        });
        for row in rows[0]..=rows[1] {
            let row = row * self.count[0];
            let dots = self.starts[row + columns[0]]..self.starts[row + columns[1] + 1];
            self.dots[dots].iter().for_each(|&dot| see(dot));
        }
    }
}

/// The module basis around a seed, from the diagonal neighbour vectors of the
/// seed and the dots next to it.
fn basis(dots: &[Dot], near: &Neighbours, seed: usize) -> Option<[Point; 2]> {
    let local: Vec<usize> = std::iter::once(seed)
        .chain(near.of(seed).iter().take(8).map(|n| n.1))
        .collect();
    let mut shortest: Vec<f32> = local
        .iter()
        .filter_map(|&i| near.of(i).first().map(|n| n.0))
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
            near.of(i)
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

/// Grow a lattice from `seed` over dots not claimed by an earlier one. `taken` holds one more
/// than the last seed that a dot was placed from.
fn grow(
    dots: &[Dot],
    near: &Neighbours,
    seed: usize,
    first: [Point; 2],
    claimed: &[bool],
    taken: &mut [usize],
) -> Vec<Node> {
    let mut nodes = vec![Node {
        dot: seed,
        at: [0, 0],
    }];
    let mut bases = vec![first];
    taken[seed] = seed + 1;
    let mut cells = HashSet::from([[0, 0]]);
    let mut queue: BinaryHeap<Step> = near
        .of(seed)
        .iter()
        .map(|&(distance, to)| Step {
            distance,
            from: 0,
            to,
        })
        .collect();
    let mut bounds = [[0i32; 2]; 2];
    while let Some(Step { from, to, .. }) = queue.pop() {
        if claimed[to] || taken[to] == seed + 1 {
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
        taken[to] = seed + 1;
        cells.insert(at);
        queue.extend(near.of(to).iter().map(|&(distance, to)| Step {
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
    // The centre of one side of the pairs and the mean distance from it.
    let frame = |side: fn(&(Point, Point)) -> Point| {
        let centre = [0, 1].map(|k| points.iter().map(|p| side(p)[k]).sum::<f32>() / count);
        let away = points.iter().map(|p| length(sub(side(p), centre)));
        (centre, (away.sum::<f32>() / count).max(1e-3))
    };
    let ((from, unit_from), (to, unit_to)) = (frame(|p| p.0), frame(|p| p.1));
    let mut system = System::<8>::EMPTY;
    for &(p, q) in points {
        let [x, y] = sub(p, from).map(|c| c / unit_from);
        let [a, b] = sub(q, to).map(|c| c / unit_to);
        system.add(&[x, y, 1., 0., 0., 0., -a * x, -a * y], a);
        system.add(&[0., 0., 0., x, y, 1., -b * x, -b * y], b);
    }
    let h = system.solve(0., 1e-6)?;
    // Undo the normalization of both sides, through four image points.
    let unit = rectangle([-1., -1., 1., 1.]);
    let source = unit.map(|p| along(from, p, [0.; 2], unit_from, 0.));
    let target = unit.map(|p| along(to, map(&h, p[0], p[1]), [0.; 2], unit_to, 0.));
    homography(source, target)
}

/// A lattice with a fitted geometry.
struct Lattice {
    transform: [f32; 8],
    /// Columns and rows, with one that has no dots on every side.
    size: [usize; 2],
    /// Measured minus fitted position of the dot on every cell that has one, row by row.
    dots: Vec<Option<Point>>,
    /// Dots fall on the cells whose column and row have this sum modulo two.
    parity: usize,
}

impl Lattice {
    fn new(dots: &[Dot], nodes: &[Node]) -> Option<Self> {
        let [columns, rows] = [0, 1].map(|k| nodes.iter().map(move |node| node.at[k]));
        let low = [columns.clone().min()?, rows.clone().min()?];
        let cell = |at: [i32; 2]| [0, 1].map(|k| at[k].abs_diff(low[k]) as usize + 1);
        let last = cell([columns.max()?, rows.max()?]);
        let cells: Vec<[usize; 2]> = nodes.iter().map(|node| cell(node.at)).collect();
        let all: Vec<(Point, Point)> = (cells.iter().zip(nodes))
            .map(|(cell, node)| (cell.map(usize_f32), dots[node.dot].center))
            .collect();
        let rough = fit(&all)?;
        let module = length(sub(map(&rough, 1., 0.), map(&rough, 0., 0.)));
        let mut close = all.clone();
        close.retain(|&(p, q)| length(sub(map(&rough, p[0], p[1]), q)) < 0.35 * module);
        let transform = if close.len() >= MIN_DOTS && close.len() < all.len() {
            fit(&close)?
        } else {
            rough
        };
        let mut lattice = Self {
            transform,
            size: last.map(|line| line + 2),
            dots: Vec::new(),
            parity: (cells[0][0] + cells[0][1]) % 2,
        };
        lattice.dots = vec![None; lattice.size[0] * lattice.size[1]];
        for ([x, y], (_, center)) in cells.into_iter().zip(all) {
            lattice.dots[y * lattice.size[0] + x] = Some(sub(center, lattice.fitted([x, y])));
        }
        Some(lattice)
    }

    fn fitted(&self, at: [usize; 2]) -> Point {
        let [x, y] = at.map(usize_f32);
        map(&self.transform, x, y)
    }

    /// The image position of a cell: the fitted one, moved by what its dot or the dots
    /// around it are off.
    fn position(&self, at: [usize; 2]) -> Point {
        for radius in [0, 2, 4] {
            let [columns, rows] = [0, 1].map(|k| {
                let end = (at[k] + radius + 1).min(self.size[k]);
                at[k].saturating_sub(radius)..end
            });
            let (mut sum, mut count) = ([0.; 2], 0.);
            for row in rows {
                let row = &self.dots[row * self.size[0]..][columns.clone()];
                for &off in row.iter().flatten() {
                    sum = along(sum, off, [0.; 2], 1., 0.);
                    count += 1.;
                }
            }
            if count > 0. {
                return along(self.fitted(at), sum, [0.; 2], 1. / count, 0.);
            }
        }
        self.fitted(at)
    }

    /// Mean level of a disk of a quarter module around a cell, if the `image` has it.
    fn disk(&self, image: Gray<'_>, at @ [x, y]: [usize; 2]) -> Option<f32> {
        let (centre, origin) = (self.position(at), self.fitted(at));
        let [u, v] = [[x + 1, y], [x, y + 1]].map(|next| sub(self.fitted(next), origin));
        let size = [image.width, image.height].map(usize_f32);
        let mut sum = 0.;
        for (i, j) in [(0., 0.), (0.22, 0.), (-0.22, 0.), (0., 0.22), (0., -0.22)] {
            let place = along(centre, u, v, i, j);
            if (0..2).any(|k| place[k] < 0. || place[k] >= size[k]) {
                return None;
            }
            // The outer half of the first pixels has their level, as that of the last ones.
            sum += image.between(place.map(|at| (at - 0.5).max(0.)));
        }
        Some(sum / 5.)
    }

    /// The darkness of every cell that may have a dot, from 0 for that of the cells beside it
    /// to 1 for that of a dot; light dots count as dark ones if `inverted`.
    fn darkness(&self, image: Gray<'_>, inverted: bool) -> Vec<f32> {
        let [width, height] = self.size;
        let levels: Vec<Option<f32>> = (0..width * height)
            .map(|i| {
                let level = self.disk(image, [i % width, i / width])?;
                Some(if inverted { 255. - level } else { level })
            })
            .collect();
        let dots = levels.iter().zip(&self.dots);
        let mut ink: Vec<f32> = dots.filter_map(|(level, dot)| dot.and(*level)).collect();
        ink.sort_by(f32::total_cmp);
        let ink = ink.get(ink.len() / 2).copied().unwrap_or(0.);
        let dark = |i: usize| {
            let (x, y) = (i % width, i / width);
            let level = levels[i].filter(|_| (x + y) % 2 == self.parity)?;
            let beside = [
                (x.wrapping_sub(1), y),
                (x + 1, y),
                (x, y.wrapping_sub(1)),
                (x, y + 1),
            ];
            let (mut light, mut count) = (0., 0.);
            for (x, y) in beside.into_iter().filter(|&(x, y)| x < width && y < height) {
                if let Some(level) = levels[y * width + x] {
                    light += level;
                    count += 1.;
                }
            }
            let light = if count > 0. { light / count } else { 255. };
            Some(((light - level) / (light - ink).max(16.)).clamp(0., 1.))
        };
        (0..levels.len()).map(|i| dark(i).unwrap_or(0.)).collect()
    }

    /// First line, number of lines and changes of the extents that a symbol may have along an
    /// axis: as seen, a line wider on a side whose edge line may be unlit, or a line narrower
    /// where the edge holds one stray dot.
    fn extents(&self, axis: usize) -> Vec<(usize, usize, usize)> {
        let width = self.size[0];
        let has_one = |line: usize| {
            let dots = self
                .dots
                .iter()
                .enumerate()
                .filter(|(_, dot)| dot.is_some());
            let on_line = dots.filter(|(i, _)| [i % width, i / width][axis] == line);
            on_line.count() == 1
        };
        let last = self.size[axis] - 2;
        let [mut firsts, mut lasts] = [vec![(1, 0), (0, 1)], vec![(last, 0), (last + 1, 1)]];
        firsts.extend(has_one(1).then_some((2, 1)));
        lasts.extend(has_one(last).then_some((last - 1, 1)));
        let ends = |&(first, a): &(usize, usize)| {
            lasts
                .iter()
                .map(move |&(last, b)| (first, last + 1 - first, a + b))
        };
        firsts.iter().flat_map(ends).collect()
    }
}

/// Whether a read of the smallest codes has evidence beyond its check words.
/// Their few check words also accept the repeating patterns of print and
/// texture, so they must read without a correction and show the dots that a
/// symbol has on more than half of its positions.
fn plausible(read: &dotcode::Read, dots: usize, positions: usize) -> bool {
    read.check_words > SMALL_CODE
        || read.payload.corrected == 0 && 100 * dots >= SMALL_FILL * positions
}

/// The read of a lattice with this many `dots` and the outline of the symbol.
fn decode(lattice: &Lattice, dark: &[f32], dots: usize) -> Option<(dotcode::Read, [Point; 4])> {
    let rows = lattice.extents(1);
    let mut boxes: Vec<_> = (lattice.extents(0).iter())
        .flat_map(|&(left, w, a)| {
            rows.iter()
                .map(move |&(top, h, b)| (a + b, [left, top], [w, h]))
        })
        .filter(|&(changes, _, [w, h])| changes <= 2 && dotcode::valid_size(w, h))
        .collect();
    boxes.sort_unstable();
    for (_, [left, top], [w, h]) in boxes {
        for turn in 0..4 {
            let (width, height) = if turn % 2 == 0 { (w, h) } else { (h, w) };
            // The lattice cell of the symbol's column and row.
            let cell = |column: usize, row: usize| match turn {
                0 => [left + column, top + row],
                1 => [left + w - 1 - row, top + column],
                2 => [left + w - 1 - column, top + h - 1 - row],
                _ => [left + row, top + h - 1 - column],
            };
            // Dots fall on even cells of the symbol.
            if cell(0, 0).iter().sum::<usize>() % 2 != lattice.parity {
                continue;
            }
            let cells = (0..width * height).map(|i| cell(i % width, i / width));
            let grid: Vec<f32> = cells.map(|[x, y]| dark[y * lattice.size[0] + x]).collect();
            if let Some(read) = dotcode::decode_grid(&grid, width, height)
                && plausible(&read, dots, width * height / 2)
            {
                let ends = [left, top, left + w, top + h].map(|end| usize_f32(end) - 0.5);
                let mut corners = rectangle(ends);
                corners.rotate_left(turn);
                return Some((read, corners.map(|[x, y]| map(&lattice.transform, x, y))));
            }
        }
    }
    None
}

/// The lattices of the `dots` that are not `claimed`, the largest ones first.
fn lattices(dots: &[Dot], size: [usize; 2], mut claimed: Vec<bool>) -> Vec<Vec<Node>> {
    let near = Neighbours::new(dots, size);
    let mut taken = vec![0; dots.len()];
    let mut lattices = Vec::new();
    for seed in 0..dots.len() {
        // A lattice from a dot of one that stayed small would stay small too.
        if claimed[seed] || taken[seed] > 0 {
            continue;
        }
        let Some(first) = basis(dots, &near, seed) else {
            continue;
        };
        let nodes = grow(dots, &near, seed, first, &claimed, &mut taken);
        if nodes.len() >= MIN_DOTS {
            for node in &nodes {
                claimed[node.dot] = true;
            }
            lattices.push(nodes);
        }
    }
    lattices.sort_by_key(|nodes| std::cmp::Reverse(nodes.len()));
    lattices
}

/// Read the `DotCode` symbols of a frame of this `size`.
pub fn detect(gray: &[u8], size: [usize; 2], scanner: usize) -> (Vec<Detection>, bool) {
    let [width, height] = size;
    let image = Gray::new(gray, width, height);
    let mut results: Vec<Detection> = Vec::new();
    let mut limited = false;
    if width == 0 || height == 0 {
        return (results, limited);
    }
    let sharp = sharpen(gray, width, height);
    let mut images = binarization::Images::new(&sharp, width, height);
    let frame_ranges = ranges(gray, size);
    let (passes, sharp_ranges) = if scanner > 0 {
        // Sharpening also brings out the noise of a flat area.
        let is_flat = |&(low, high): &(u8, u8)| high - low < LEAST_RANGE;
        let tiles = ranges(&sharp, size).into_iter().zip(&frame_ranges);
        let tiles = tiles.map(|(tile, frame)| if is_flat(frame) { (0, 0) } else { tile });
        (&PASSES[..], tiles.collect())
    } else {
        (&PASSES[..LOW_PASSES], Vec::new())
    };
    for &pass in passes {
        let (patches, inverted) = match pass {
            Pass::Image(mode) => (images.patches(mode), mode >= 2),
            Pass::Core(percent, inverted) => (
                cores(gray, size, &frame_ranges, percent, inverted),
                inverted,
            ),
            Pass::SharpCore(percent, inverted) => (
                cores(&sharp, size, &sharp_ranges, percent, inverted),
                inverted,
            ),
        };
        let (mut dots, cut) = dots(&patches, size);
        limited |= cut;
        // Noise of a flat area is no dot. The rim of a large dot tells more than its middle.
        dots.retain(|dot| {
            let rim = (dot.center[0] + dot.size / 2.).min(usize_f32(width - 1));
            let [x, y] = [rim, dot.center[1]].map(|at| f32_usize(at) / TILE);
            let (low, high) = frame_ranges[y * width.div_ceil(TILE) + x];
            high - low >= LEAST_CONTRAST
        });
        if dots.len() < MIN_DOTS {
            continue;
        }
        let is_read = |dot: &Dot| {
            let mut reads = results.iter();
            reads.any(|read| regions::inside(&read.polygon, dot.center))
        };
        let claimed = dots.iter().map(is_read).collect();
        let lattices = lattices(&dots, size, claimed);
        limited |= lattices.len() > MAX_PATCHES;
        for nodes in lattices.iter().take(MAX_PATCHES) {
            let Some(lattice) = Lattice::new(&dots, nodes) else {
                continue;
            };
            let [w, h] = lattice.size.map(|lines| lines - 2);
            // About half of the positions of a symbol carry a dot.
            if w < 4 || h < 4 || 10 * nodes.len() < 3 * (w * h / 2) {
                continue;
            }
            let dark = lattice.darkness(image, inverted);
            if let Some((read, polygon)) = decode(&lattice, &dark, nodes.len()) {
                results.push(Detection::from_payload(
                    Format::DotCode,
                    read.payload,
                    polygon,
                    nodes.len(),
                ));
            }
        }
    }
    (results, limited)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::dotcode::tests::{PLAIN, grid};
    use crate::multiformat::sampling::pictures::{blurred, drawn};

    /// A white image of the symbol with a quiet zone of three modules, turned by `degrees`.
    fn render(module: f32, degrees: f32, inverted: bool) -> (Vec<u8>, usize) {
        let dots = grid(PLAIN);
        let extent = [PLAIN.0, PLAIN.1.len()].map(usize_f32);
        let side = f32_usize((extent[0] + 6.).hypot(extent[1] + 6.) * module);
        let (sin, cos) = degrees.to_radians().sin_cos();
        let centre = usize_f32(side) / 2.;
        let mut gray = drawn([side; 2], |x, y| {
            let (x, y) = ((x - centre) / module, (y - centre) / module);
            let place = [x * cos + y * sin, y * cos - x * sin];
            let [x, y] = [0, 1].map(|i| place[i] + extent[i] / 2.);
            let is_inside = x >= 0. && y >= 0. && x < extent[0] && y < extent[1];
            let [column, row] = [x, y].map(f32_usize);
            let is_dot = is_inside
                && (column + row).is_multiple_of(2)
                && dots[row * PLAIN.0 + column] > 0.5
                && (x.fract() - 0.5).hypot(y.fract() - 0.5) < 0.4;
            if is_dot { 27. } else { 235. }
        });
        if inverted {
            for level in &mut gray {
                *level = 255 - *level;
            }
        }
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
                        let (reads, _) = detect(&gray, [side; 2], scanner);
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

    #[test]
    fn small_and_blurred_dots_part_in_the_sharpened_frame() {
        // Dots of two pixels in Low, and dots blurred by half a module above it.
        for (module, blur, scanner) in [(2.5, 0, 0), (4., 8, 1)] {
            for (degrees, inverted) in [(0., false), (17., false), (0., true), (17., true)] {
                let (gray, side) = render(module, degrees, inverted);
                let (reads, _) = detect(&blurred(gray, side, blur), [side; 2], scanner);
                let count = reads.len();
                assert_eq!(
                    count, 1,
                    "module {module} degrees {degrees} inverted {inverted}"
                );
            }
        }
    }

    /// How many symbols a square image of this `side` has.
    fn count(gray: &[u8], side: usize) -> usize {
        detect(gray, [side; 2], 1).0.len()
    }

    #[test]
    fn faint_symbols_read_and_noise_of_a_flat_area_has_no_dots() {
        let (gray, side) = render(6., 17., false);
        // The same symbol within fewer gray levels.
        for (part, reads) in [(8, 1), (16, 0)] {
            let faint: Vec<u8> = gray.iter().map(|level| 200 + level / part).collect();
            assert_eq!(count(&faint, side), reads, "one level of {part}");
        }
    }

    #[test]
    fn dots_that_touch_the_image_edge_are_dark() {
        // Four by four cells, 2.4 pixels apart, of which every other one has a dot.
        let has_dot = |x: usize, y: usize| {
            (1..5).contains(&x) && (1..5).contains(&y) && (x + y).is_multiple_of(2)
        };
        let dots = (0..36).map(|i| has_dot(i % 6, i / 6).then_some([0.; 2]));
        let lattice = Lattice {
            transform: [2.4, 0., -1.5, 0., 2.4, -1.5, 0., 0.],
            size: [6, 6],
            dots: dots.collect(),
            parity: 0,
        };
        let gray = drawn([9, 9], |x, y| {
            let is_dot = (0..36).filter(|&i| lattice.dots[i].is_some()).any(|i| {
                let [u, v] = lattice.fitted([i % 6, i / 6]);
                (x - u).hypot(y - v) < 0.9
            });
            if is_dot { 27. } else { 235. }
        });
        let dark = lattice.darkness(Gray::new(&gray, 9, 9), false);
        for (i, dot) in lattice.dots.iter().enumerate() {
            assert_eq!(dark[i] > 0.5, dot.is_some(), "{i}: {}", dark[i]);
        }
    }

    #[test]
    fn dots_wider_than_the_tiles_read() {
        // Dots of 48 pixels, whose middle is flat.
        const SCALE: usize = 12;
        let (gray, side) = render(5., 0., false);
        let large: Vec<u8> = (0..(side * SCALE).pow(2))
            .map(|i| gray[i / SCALE / (side * SCALE) * side + i % (side * SCALE) / SCALE])
            .collect();
        assert_eq!(count(&large, side * SCALE), 1);
    }
}
