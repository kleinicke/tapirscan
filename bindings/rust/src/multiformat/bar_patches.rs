//! Patches of parallel bars, located by the direction of their edges.
//!
//! A bar code too small or too low for the scan lines of a whole image still stands out
//! as a patch whose edges all run one way. [`find`] measures that way in cells of a few
//! pixels, keeps the few directions that the image shows most, and joins the cells whose
//! edges follow one of them.
use crate::multiformat::numeric::{f32_usize, i32_f32, usize_f32};
use std::array::from_fn;

/// Side in pixels of the cells whose edges are measured.
const CELL: usize = 8;
/// Squared gray-level steps, as a share of those of the strongest cells of the image, that
/// make a cell one of a bar code, and least mean of the cells of a patch.
const ENERGY: f32 = 0.05;
const STEPS: f32 = 0.15;
/// Bounds of the squared steps of the strongest cells: noise alone and full contrast.
const STRONGEST: [f32; 2] = [6_000., 40_000.];
/// Share of the squared steps of a cell and its neighbours, beyond an even spread, that
/// goes one way where the cell alone shows the direction of a code.
const COHERENT: f32 = 0.75;
/// Share of the squared steps across the bars that joins a cell to a patch: low stacked
/// rows end in many edges the other way.
const ACROSS: f32 = 0.58;
/// Squared net step of a cell and its neighbours per squared step, above which they show
/// one edge, as that of a page, instead of bars, whose edges cancel out.
const SINGLE: f32 = 10.;
/// Directions of bars looked for in one image.
const DIRECTIONS: usize = 3;
/// Bins of the histogram of directions over half a turn.
const BINS: usize = 36;
/// Fewest coherent cells of a patch, and fewest cells.
const FEWEST: usize = 2;
const CELLS: usize = 14;
/// Cells between two that are joined: the wide elements of a code leave some empty.
const REACH: i8 = 3;
/// Least part of its rectangle that the cells of a patch fill, and the part below which they
/// are those of several codes side by side: only neighbours across the bars are joined then.
const FILLED: f32 = 0.25;
const WHOLE: f32 = 0.4;
/// Least extent of a patch across the bars in pixels.
const WIDTH: f32 = 48.;

/// A rectangle around parallel bars.
#[derive(Clone, Debug)]
pub struct Patch {
    /// Direction across the bars.
    pub cos: f32,
    pub sin: f32,
    /// Its bounds across the bars and along them, from the origin of the image.
    pub across: [f32; 2],
    pub along: [f32; 2],
    /// Mean squared gray-level steps of its cells.
    steps: f32,
}

impl Patch {
    /// The place in the image of a place `u` across and `v` along the bars.
    pub fn to_image(&self, [u, v]: [f32; 2]) -> [f32; 2] {
        [u * self.cos - v * self.sin, u * self.sin + v * self.cos]
    }
    pub fn area(&self) -> f32 {
        (self.across[1] - self.across[0]) * (self.along[1] - self.along[0])
    }
}

/// The squared gray-level steps `x² + y²` of a cell, and `x² - y²` and `2xy`: the double
/// angle of their direction. Steps along the two diagonals of four pixels share one place,
/// so that they show the direction of bars a pixel wide too. Then the plain sums of the
/// steps along both diagonals.
type Steps = [f32; 5];

fn steps(gray: &[u8], w: usize, columns: usize, rows: usize) -> Vec<Steps> {
    const HALF: usize = CELL / 2;
    let mut out = Vec::with_capacity(columns * rows);
    // The steps of a line along both diagonals.
    let mut line_steps = [(); 2].map(|()| vec![0_i16; columns * HALF]);
    let mut sums = vec![[[0_i32; HALF]; 5]; columns];
    for cy in 0..rows {
        sums.fill([[0; HALF]; 5]);
        // Every other place of every other row, so that bars of any direction are met.
        for line in 0..HALF {
            let (y, odd) = (cy * CELL + 2 * line, line % 2);
            let [row, below] = [y, y + 1].map(|y| gray[y * w + odd..].as_chunks::<2>().0);
            let [falling, rising] = &mut line_steps;
            for ((falling, rising), (here, under)) in falling
                .iter_mut()
                .zip(&mut *rising)
                .zip(row.iter().zip(below))
            {
                *falling = i16::from(under[1]) - i16::from(here[0]);
                *rising = i16::from(here[1]) - i16::from(under[0]);
            }
            let (falling, rising) = (falling.as_chunks::<HALF>().0, rising.as_chunks::<HALF>().0);
            for ((sums, falling), rising) in sums.iter_mut().zip(falling).zip(rising) {
                let [falling, rising] = [falling, rising].map(|steps| steps.map(i32::from));
                for i in 0..HALF {
                    sums[0][i] += falling[i] * falling[i];
                    sums[1][i] += falling[i] * rising[i];
                    sums[2][i] += rising[i] * rising[i];
                    sums[3][i] += falling[i];
                    sums[4][i] += rising[i];
                }
            }
        }
        out.extend(sums.iter().map(|sums| {
            let [falling, both, rising, down, up] =
                sums.map(|sums| i32_f32(sums.iter().sum::<i32>()));
            let [sum, difference] = [falling + rising, falling - rising].map(|v| v / 2.);
            [sum, both, difference, down, up]
        }));
    }
    out
}

/// The sums of the cell at column `x` and row `y` and its neighbours.
fn around(cells: &[Steps], columns: usize, [x, y]: [usize; 2]) -> Steps {
    let mut sums = [0.; 5];
    for line in cells
        .chunks_exact(columns)
        .take(y + 2)
        .skip(y.saturating_sub(1))
    {
        for cell in &line[x.saturating_sub(1)..(x + 2).min(columns)] {
            for (sum, v) in sums.iter_mut().zip(cell) {
                *sum += v;
            }
        }
    }
    sums
}

/// The steps of the strongest cells of the image, short of single outliers, by which the
/// others are judged: a dull photo has weak bars.
fn strongest(cells: &[Steps]) -> f32 {
    let mut steps: Vec<f32> = cells.iter().map(|cell| cell[0]).collect();
    let rank = 24.min(steps.len() - 1);
    let (_, &mut found, _) = steps.select_nth_unstable_by(rank, |a, b| b.total_cmp(a));
    found.clamp(STRONGEST[0], STRONGEST[1])
}

/// The directions that most of the coherent cells follow, as double angles of length one.
fn directions(coherent: &[(usize, [f32; 2])]) -> Vec<[f32; 2]> {
    let mut bins = [[0_f32; 3]; BINS];
    for (_, [x, y]) in coherent {
        let turn = y.atan2(*x) / std::f32::consts::TAU + 0.5;
        let bin = f32_usize(turn * usize_f32(BINS)) % BINS;
        for (sum, v) in bins[bin].iter_mut().zip([1., *x, *y]) {
            *sum += v;
        }
    }
    let mut out = Vec::new();
    while out.len() < DIRECTIONS {
        let near = |bin: usize| [bin + BINS - 1, bin, bin + 1].map(|bin| bin % BINS);
        let count = |bin: &usize| near(*bin).iter().map(|&bin| bins[bin][0]).sum::<f32>();
        let Some(best) = (0..BINS).max_by(|a, b| count(a).total_cmp(&count(b))) else {
            break;
        };
        if count(&best) < usize_f32(FEWEST) {
            break;
        }
        let [x, y] = [1, 2].map(|i| near(best).iter().map(|&bin| bins[bin][i]).sum::<f32>());
        for bin in near(best) {
            bins[bin] = [0.; 3];
        }
        let norm = x.hypot(y).max(1e-6);
        out.push([x / norm, y / norm]);
    }
    out
}

/// Whether `point` lies in the convex `quad`, or less than `margin` outside each of its sides.
pub(crate) fn inside(quad: &[[f32; 2]; 4], [x, y]: [f32; 2], margin: f32) -> bool {
    let beyond = |i: usize| {
        let ([ax, ay], [bx, by]) = (quad[i], quad[(i + 1) % 4]);
        let (dx, dy) = (bx - ax, by - ay);
        (dx * (y - ay) - dy * (x - ax)) / dx.hypot(dy).max(1e-6)
    };
    let sides: [f32; 4] = from_fn(beyond);
    sides.iter().all(|side| *side > -margin) || sides.iter().all(|side| *side < margin)
}

/// The neighbours of a cell on one row: how many rows below the cell it is, and their first and
/// last column beside it.
type Near = (i8, [i8; 2]);

/// The cells of `open`, which are closed, that steps to neighbours `near` join to `seed`.
fn joined(open: &mut [bool], columns: usize, seed: usize, near: &[Near]) -> Vec<usize> {
    let rows = open.len() / columns;
    open[seed] = false;
    let mut members = vec![seed];
    let mut next = 0;
    while let Some(&cell) = members.get(next) {
        next += 1;
        for &(down, [first, last]) in near {
            let row = (cell / columns).checked_add_signed(isize::from(down));
            let Some(row) = row.filter(|&row| row < rows) else {
                continue;
            };
            let column = |step: i8| (cell % columns).saturating_add_signed(isize::from(step));
            let from = row * columns + column(first);
            let to = row * columns + column(last + 1).min(columns);
            for (i, open) in (from..to).zip(&mut open[from.min(to)..to]) {
                if std::mem::take(open) {
                    members.push(i);
                }
            }
        }
    }
    members
}

/// The patches of parallel bars in the image, beside the symbols `known`, those with the
/// strongest edges first.
pub fn find(gray: &[u8], [w, h]: [usize; 2], known: &[[[f32; 2]; 4]]) -> Vec<Patch> {
    let (columns, rows) = (w.saturating_sub(1) / CELL, h.saturating_sub(2) / CELL);
    if columns < 2 || rows < 2 {
        return Vec::new();
    }
    let cells = steps(gray, w, columns, rows);
    let strongest = strongest(&cells);
    let strong: Vec<(usize, Steps)> = (0..cells.len())
        .filter(|&i| cells[i][0] >= ENERGY * strongest)
        .filter(|&i| {
            let centre = [i % columns, i / columns].map(|v| (usize_f32(v) + 0.5) * usize_f32(CELL));
            !known
                .iter()
                .any(|quad| inside(quad, centre, usize_f32(CELL)))
        })
        .map(|i| (i, around(&cells, columns, [i % columns, i / columns])))
        .filter(|(_, [sum, _, _, down, up])| down * down + up * up <= SINGLE * sum)
        .collect();
    let coherent: Vec<(usize, [f32; 2])> = strong
        .iter()
        .filter_map(|&(i, [sum, x, y, ..])| {
            let norm = x.hypot(y).max(1.);
            (norm >= COHERENT * sum).then_some((i, [x / norm, y / norm]))
        })
        .collect();
    let mut is_coherent = vec![None; cells.len()];
    for &(i, double) in &coherent {
        is_coherent[i] = Some(double);
    }
    let mut patches = Vec::new();
    for [x, y] in directions(&coherent) {
        let mut open = vec![false; cells.len()];
        for &(i, [sum, double_x, double_y, ..]) in &strong {
            open[i] = 0.5 * (sum + double_x * x + double_y * y) >= ACROSS * sum;
        }
        let (sin, cos) = (0.5 * y.atan2(x)).sin_cos();
        // The cells of a row that lie at most so far along the bars from one follow each other.
        let near = |most: f32| -> Vec<Near> {
            let row = |down: i8| {
                let along = |step: i8| (f32::from(down) * cos - f32::from(step) * sin).abs();
                let mut steps = (-REACH..=REACH).filter(|&step| along(step) <= most);
                let first = steps.next()?;
                Some((down, [first, steps.next_back().unwrap_or(first)]))
            };
            (-REACH..=REACH).filter_map(row).collect()
        };
        let (near, beside) = (near(f32::INFINITY), near(1.));
        let patch = |members: &[usize]| {
            patch(members, &is_coherent, &cells, [x, y], columns)
                .filter(|(patch, _)| patch.steps >= STEPS * strongest)
        };
        for &(seed, double) in &coherent {
            if !open[seed] || double[0] * x + double[1] * y < 0.9 {
                continue;
            }
            let members = joined(&mut open, columns, seed, &near);
            let whole = patch(&members);
            if whole.as_ref().is_none_or(|(_, filled)| *filled >= WHOLE) {
                patches.extend(whole.map(|(patch, _)| patch));
                continue;
            }
            for &cell in &members {
                open[cell] = true;
            }
            for &cell in &members {
                if open[cell] {
                    let part = patch(&joined(&mut open, columns, cell, &beside));
                    patches.extend(
                        part.filter(|(_, filled)| *filled >= FILLED)
                            .map(|(patch, _)| patch),
                    );
                }
            }
        }
    }
    patches.sort_by(|a, b| b.steps.total_cmp(&a.steps));
    patches
}

/// The rectangle around the cells `members`, whose bars follow the double angle `common`, and
/// the part of it that they fill.
fn patch(
    members: &[usize],
    coherent: &[Option<[f32; 2]>],
    cells: &[Steps],
    common: [f32; 2],
    columns: usize,
) -> Option<(Patch, f32)> {
    let mut double = [0., 0.];
    let mut count = 0;
    let mut energy = 0.;
    for &cell in members {
        energy += cells[cell][0];
        if let Some([x, y]) = coherent[cell].filter(|d| d[0] * common[0] + d[1] * common[1] > 0.9) {
            double = [double[0] + x, double[1] + y];
            count += 1;
        }
    }
    if count < FEWEST || members.len() < CELLS {
        return None;
    }
    // A few cells show the direction less well than the rest of the image does.
    let prior = 8.;
    let angle = 0.5 * (double[1] + prior * common[1]).atan2(double[0] + prior * common[0]);
    // The steps of narrow bars on the raster of pixels turn it towards the nearest axis.
    let angle = angle + 0.05 * (4. * angle).sin();
    let (sin, cos) = angle.sin_cos();
    let mut bounds = [[f32::INFINITY, f32::NEG_INFINITY]; 2];
    for &cell in members {
        let [x, y] =
            [cell % columns, cell / columns].map(|v| (usize_f32(v) + 0.5) * usize_f32(CELL));
        for (bounds, place) in bounds
            .iter_mut()
            .zip([x * cos + y * sin, y * cos - x * sin])
        {
            *bounds = [bounds[0].min(place), bounds[1].max(place)];
        }
    }
    let margin = usize_f32(CELL) / 2. * (cos.abs() + sin.abs());
    let [across, along] = bounds.map(|[from, to]| [from - margin, to + margin]);
    let count = usize_f32(members.len());
    let patch = Patch {
        cos,
        sin,
        across,
        along,
        steps: energy / count,
    };
    let filled = count * usize_f32(CELL * CELL) / patch.area();
    (across[1] - across[0] >= WIDTH).then_some((patch, filled))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image that is as dark as `dark` says at four places of each pixel.
    fn image(size: usize, dark: impl Fn(f32, f32) -> bool) -> Vec<u8> {
        let count = |i: usize| {
            let [x, y] = [i % size, i / size].map(usize_f32);
            [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)]
                .into_iter()
                .map(|(dx, dy)| u8::from(dark(x + dx, y + dy)))
                .sum::<u8>()
        };
        (0..size * size).map(|i| 240 - 50 * count(i)).collect()
    }

    #[test]
    fn finds_bars_at_any_angle() {
        for degrees in [0_f32, 20., 45., 90., 130.] {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let gray = image(320, |x, y| {
                let (x, y) = (x - 160.3, y - 159.6);
                let (u, v) = (x * cos + y * sin, y * cos - x * sin);
                u.abs() < 70. && v.abs() < 20. && u.rem_euclid(5.) < 2.
            });
            let patches = find(&gray, [320, 320], &[]);
            assert_eq!(patches.len(), 1, "{degrees}: {patches:?}");
            let patch = &patches[0];
            let across = patch.cos * cos + patch.sin * sin;
            assert!(across.abs() > 0.9995, "{degrees}: {patch:?}");
            assert!((140. ..175.).contains(&(patch.across[1] - patch.across[0])));
            assert!((40. ..70.).contains(&(patch.along[1] - patch.along[0])));
        }
    }

    #[test]
    fn codes_beside_each_other_are_patches_of_their_own() {
        // Two codes, the second a step along the bars further, whose corners nearly touch.
        let gray = image(320, |x, y| {
            let on = |[left, top]: [f32; 2]| {
                (left..left + 110.).contains(&x) && (top..top + 32.).contains(&y)
            };
            (on([24., 40.]) || on([150., 88.])) && x.rem_euclid(5.) < 2.
        });
        let patches = find(&gray, [320, 320], &[]);
        assert_eq!(patches.len(), 2, "{patches:?}");
        let first = [[24., 40.], [134., 40.], [134., 72.], [24., 72.]];
        let beside = find(&gray, [320, 320], &[first]);
        assert_eq!(beside.len(), 1, "{beside:?}");
        assert!(beside[0].to_image([beside[0].across[0], beside[0].along[0]])[0] > 134.);
    }

    #[test]
    fn single_edges_and_checks_are_no_patches() {
        let page = image(320, |x, y| x + 0.2 * y > 150.);
        assert!(find(&page, [320, 320], &[]).is_empty());
        let checks = image(320, |x, y| {
            (x.rem_euclid(10.) < 5.) != (y.rem_euclid(10.) < 5.)
        });
        assert!(find(&checks, [320, 320], &[]).is_empty());
        assert!(find(&[200; 64], [8, 8], &[]).is_empty());
    }
}
