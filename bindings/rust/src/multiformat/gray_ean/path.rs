//! Places of an EAN-13 on a bent label, whose modules change their width along the row.
//!
//! A path leads from stop to stop: the guard bars and the digits in turn. At each it pays for
//! what the best shape leaves of the row, and between them for a change of the width.
use super::{APART, Modules, Search, set_b, set_c};
use crate::multiformat::blur::{center, interpolate, phi};
use crate::multiformat::numeric::{f32_usize, usize_f32};
use std::ops::Range;
use std::sync::LazyLock;

/// The first guard bars, six digits, the middle, six digits and the last guard bars, each in
/// a window of seven modules, and the modules of their middles.
const STOPS: usize = 15;
const MIDDLES: [f32; STOPS] = [
    -0.5, 6.5, 13.5, 20.5, 27.5, 34.5, 41.5, 47.5, 53.5, 60.5, 67.5, 74.5, 81.5, 88.5, 95.5,
];
const MODULES: usize = 95;
/// Each stop of a path with its module and its place in the row.
pub(super) type Stops = [(f32, f32); STOPS];
/// Places per module of the box, and the number of widths that the modules may have.
const GRID: usize = 3;
const WIDTHS: usize = 10;
/// The cost of a change to the next width, in shares of the contrast of the box.
const TURN: f32 = 0.046;
const PATHS: usize = 3;
/// The blur of the shapes in modules, and the one at which a shape has the least contrast
/// that a stop may have.
const BLUR: f32 = 0.75;
const FAINT: f32 = 1.1;

/// Kinds of stops: a digit of the left and of the right half, both read backwards, and the
/// three guard bars.
const KINDS: usize = 7;
const GUARDS: usize = 4;
/// A value for each shape: in each of ten rows a digit in set B and in set C, and the
/// negatives of both, which are set A backwards and set A. The last row has the guard bars.
type Shapes<T> = [[T; 4]; 11];

struct Drawn {
    /// The shapes module by module, around their mean and of length one.
    modules: [Shapes<f32>; 7],
    least: Shapes<f32>,
}

static DRAWN: LazyLock<Drawn> = LazyLock::new(|| {
    // The modules from the one before the window to the one behind it.
    let shapes: Shapes<(Modules, f32)> = std::array::from_fn(|value| {
        if value == 10 {
            return [0b1010_0000, 0b1010_1010, 0b1010, 0b1010].map(|bits| (bits, 1.));
        }
        let (b, c) = (set_b(value) << 1 | 1, set_c(value) << 1 | 1 << 8);
        [(b, 1.), (c, 1.), (b, -1.), (c, -1.)]
    });
    let blurred = |bits: Modules, sigma: f32| {
        let dark = |x: f32| -> f32 {
            let bars = (0..9).filter(|m| bits >> m & 1 == 1).map(usize_f32);
            bars.map(|m| phi((x - m) / sigma) - phi((x - m - 1.) / sigma))
                .sum()
        };
        let mut shape: [f32; 7] = std::array::from_fn(|i| {
            let x = usize_f32(i) + 1.25;
            f32::midpoint(dark(x), dark(x + 0.5))
        });
        let length = center(&mut shape);
        (shape, length)
    };
    let sharp = shapes.map(|row| {
        row.map(|(bits, sign)| {
            let (shape, length) = blurred(bits, BLUR);
            shape.map(|v| sign * v / length)
        })
    });
    Drawn {
        modules: std::array::from_fn(|i| sharp.map(|row| row.map(|shape| shape[i]))),
        least: shapes.map(|row| row.map(|(bits, _)| blurred(bits, FAINT).1)),
    }
});

impl Drawn {
    /// What the best shape of each kind leaves of the modules `seen`.
    fn costs(&self, seen: [f32; 7]) -> [f32; KINDS] {
        let mean = seen.iter().sum::<f32>() / 7.;
        let square: f32 = seen.iter().map(|v| (v - mean) * (v - mean)).sum();
        let mut saved: Shapes<f32> = [[0.; 4]; 11];
        for (seen, drawn) in seen.iter().zip(&self.modules) {
            for (saved, drawn) in saved
                .as_flattened_mut()
                .iter_mut()
                .zip(drawn.as_flattened())
            {
                *saved += seen * drawn;
            }
        }
        let least = self.least.as_flattened();
        for (saved, least) in saved.as_flattened_mut().iter_mut().zip(least) {
            let contrast = saved.max(*least);
            *saved = (2. * *saved - contrast) * contrast;
        }
        let [digits @ .., [start, middle, end, _]] = &saved;
        let mut best = digits[0];
        for row in &digits[1..] {
            for (best, saved) in best.iter_mut().zip(row) {
                *best = best.max(*saved);
            }
        }
        let [b, c, light_b, light_c] = best;
        let saved = [b.max(light_c), c, b, c.max(light_b), *start, *middle, *end];
        saved.map(|saved| square - saved)
    }
}

/// The places that a stop may have.
struct Grid<'a> {
    dark: &'a [f32],
    from: f32,
    cell: f32,
    count: usize,
}

/// The places of a window of seven modules of a width.
fn window(width: usize) -> f32 {
    usize_f32(2 * width + 12)
}

/// The widths that may follow one, or come before it.
fn near(width: usize) -> Range<usize> {
    width.saturating_sub(1)..(width + 2).min(WIDTHS)
}

fn turn(widths: [usize; 2]) -> f32 {
    if widths[0] == widths[1] { 0. } else { TURN }
}

/// Places from the stop before `stop` to it.
fn ahead(stop: usize, widths: [usize; 2]) -> usize {
    let modules = MIDDLES[stop] - MIDDLES[stop - 1];
    let [before, after] = widths.map(window);
    f32_usize(modules / 7. * f32::midpoint(before, after) + 0.5)
}

impl Grid<'_> {
    /// The cost of each kind of stop at each place, for windows of a width.
    fn costs(&self, width: usize, gain: f32) -> [Vec<f32>; KINDS] {
        // Windows half a module apart share their samples.
        let half = window(width) / 14.;
        let nearest = |at: usize| f32_usize(usize_f32(at) / half + 0.5);
        let windows = nearest(self.count) + 1;
        let row: Vec<f32> = (0..windows + 14)
            .map(|i| {
                let at = half * (usize_f32(i) - 6.5);
                gain * interpolate(self.dark, self.from + self.cell * at)
            })
            .collect();
        let row: Vec<f32> = row.windows(2).map(|pair| pair[0] + pair[1]).collect();
        let costs: Vec<[f32; KINDS]> = (0..windows)
            .map(|i| DRAWN.costs(std::array::from_fn(|module| row[i + 2 * module])))
            .collect();
        std::array::from_fn(|kind| {
            let places = 0..self.count;
            places.map(|at| costs[nearest(at)][kind]).collect()
        })
    }
}

/// The least cost of a path to each stop, by the width and the place there. Paths begin at
/// the first `starts` places.
fn sums(costs: &[[Vec<f32>; KINDS]], starts: usize, reversed: bool) -> Vec<Vec<Vec<f32>>> {
    let left = if reversed { 2 } else { 0 };
    let first = costs.iter().map(|costs| {
        let mut sums = costs[GUARDS].clone();
        sums[starts..].fill(f32::INFINITY);
        sums
    });
    let mut all: Vec<Vec<Vec<f32>>> = vec![first.collect()];
    for stop in 1..STOPS {
        let kind = match stop {
            1..=6 => left,
            7 => GUARDS + 1,
            8..=13 => left + 1,
            _ => GUARDS + 2,
        };
        let before = &all[stop - 1];
        let next = costs.iter().enumerate().map(|(width, costs)| {
            let mut sums = vec![f32::INFINITY; costs[kind].len()];
            for from in near(width) {
                let widths = [from, width];
                let turn = turn(widths);
                let sums = &mut sums[ahead(stop, widths)..];
                for (sum, before) in sums.iter_mut().zip(&before[from]) {
                    *sum = sum.min(before + turn);
                }
            }
            for (sum, cost) in sums.iter_mut().zip(&costs[kind]) {
                *sum += cost;
            }
            sums
        });
        all.push(next.collect());
    }
    all
}

/// The width and the place at each stop of the best path that ends with these.
fn back(sums: &[Vec<Vec<f32>>], mut end: (usize, usize)) -> [(usize, usize); STOPS] {
    let mut path = [end; STOPS];
    for stop in (1..STOPS).rev() {
        let (width, at) = end;
        let before = near(width).filter_map(|from| {
            let widths = [from, width];
            let at = at.checked_sub(ahead(stop, widths))?;
            Some((sums[stop - 1][from][at] + turn(widths), (from, at)))
        });
        let best = before.min_by(|a, b| a.0.total_cmp(&b.0));
        end = best.map_or(end, |(_, before)| before);
        path[stop - 1] = end;
    }
    path
}

/// The best paths through symbols whose ends lie around those of a box, `inner`: whether the
/// symbol is reversed, and its stops in the direction in which it reads.
pub(super) fn paths(
    dark: &[f32],
    inner: [f32; 2],
    Search { reach, least, .. }: Search,
) -> Vec<(bool, Stops)> {
    let width = inner[1] - inner[0];
    let ends = 2 * f32_usize(reach * usize_f32(MODULES * GRID)) + 1;
    let grid = Grid {
        dark,
        from: inner[0] - reach * width,
        cell: width / usize_f32(MODULES * GRID),
        count: MODULES * GRID + ends,
    };
    let last = dark.len() - 1;
    let mut within = dark[f32_usize(inner[0]).min(last)..=f32_usize(inner[1]).min(last)].to_vec();
    let spread = center(&mut within) / usize_f32(within.len()).sqrt();
    // Seven sums of two samples of a row with this spread have the length one.
    let gain = 1. / (2. * 7_f32.sqrt() * spread).max(1.);
    let costs: Vec<_> = (0..WIDTHS).map(|width| grid.costs(width, gain)).collect();
    let both = [false, true].map(|reversed| sums(&costs, ends, reversed));
    let mut found: Vec<(f32, bool, (usize, usize))> = Vec::new();
    for (sums, reversed) in both.iter().zip([false, true]) {
        for at in grid.count - ends..grid.count {
            let sums = sums[STOPS - 1].iter().map(|sums| sums[at]).enumerate();
            let best = sums.min_by(|a, b| a.1.total_cmp(&b.1));
            found.extend(best.map(|(width, sum)| (sum, reversed, (width, at))));
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let apart = f32_usize(APART * usize_f32(GRID));
    let mut kept: Vec<(bool, (usize, usize))> = Vec::new();
    for (_, reversed, end) in found {
        let near = |(way, (_, at)): &(bool, (usize, usize))| {
            *way == reversed && at.abs_diff(end.1) <= apart
        };
        if kept.len() < PATHS && !kept.iter().any(near) {
            kept.push((reversed, end));
        }
    }
    let stops = kept.into_iter().map(|(reversed, end)| {
        let path = back(&both[usize::from(reversed)], end);
        let place = |i: usize| grid.from + grid.cell * usize_f32(path[i].1);
        let stops: Stops = std::array::from_fn(|i| {
            // The windows of a symbol lie evenly to both sides of its middle.
            let mirrored = STOPS - 1 - i;
            if reversed {
                (MIDDLES[i], usize_f32(last) - place(mirrored))
            } else {
                (MIDDLES[i], place(i))
            }
        });
        (reversed, stops)
    });
    stops
        .filter(|(_, stops)| stops[STOPS - 1].1 - stops[0].1 >= least * width)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::{BOX, encode};
    use super::paths;
    use crate::multiformat::blur::interpolate;
    use crate::multiformat::numeric::usize_f32;

    #[test]
    fn paths_follow_a_wavy_symbol_in_both_directions() {
        const PITCH: usize = 4;
        const BEFORE: usize = 12;
        let light = [0.; BEFORE];
        let symbol = encode(&[4, 0, 0, 6, 3, 8, 1, 3, 3, 3, 9, 3, 1]);
        let modules = [&light[..], &symbol, &light].concat();
        let ends = [BEFORE, BEFORE + symbol.len()].map(|m| usize_f32(m * PITCH));
        // Modules from the start of the symbol to a place, up to three off the even ones.
        let module = |at: f32| {
            let phase = (at - ends[0]) / (ends[1] - ends[0]) * std::f32::consts::TAU;
            (at - ends[0]) / usize_f32(PITCH) + 3. * phase.sin()
        };
        let mut dark: Vec<f32> = (0..=modules.len() * PITCH)
            .map(|i| {
                let at = module(usize_f32(i)) + usize_f32(BEFORE) - 0.5;
                100. * interpolate(&modules, at)
            })
            .collect();
        for reversed in [false, true] {
            let (found, stops) = paths(&dark, ends, BOX)[0];
            assert_eq!(found, reversed);
            for (expected, place) in stops {
                assert!(
                    (module(place) - expected).abs() < 1.,
                    "{expected} at {place}"
                );
            }
            dark.reverse();
        }
    }
}
