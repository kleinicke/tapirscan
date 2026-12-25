//! Micro QR symbols read from gray levels, from the place of their finder.
//!
//! At two pixels a module and less, or under blur of about half a module at any size, no
//! threshold separates the modules. The gray levels of the fixed ones (finder, separator,
//! timing) still differ: the grid is tuned to tell them apart as clearly as possible,
//! first on the finder and then on ever larger symbols. The other modules are those whose
//! blurred picture explains the gray levels.
use crate::multiformat::module_fit::Fit;
use crate::multiformat::numeric::{isize_f32, usize_f32};
use crate::multiformat::sampling::Gray;
use crate::multiformat::{micro_qr, module_fit, qr};
use std::array::from_fn;

/// Largest number of separations measured on one refinement.
const EVALUATION_LIMIT: usize = 300;

/// Whether the module at (`x`, `y`) of a symbol is fixed dark (`Some(true)`), fixed
/// light (`Some(false)`) or carries data.
pub(super) fn fixed(x: usize, y: usize) -> Option<bool> {
    if x < 7 && y < 7 {
        let ring = x == 0 || y == 0 || x == 6 || y == 6;
        let core = (2..=4).contains(&x) && (2..=4).contains(&y);
        return Some(ring || core);
    }
    if x <= 7 && y <= 7 {
        return Some(false);
    }
    if y == 0 {
        return Some(x.is_multiple_of(2));
    }
    if x == 0 {
        return Some(y.is_multiple_of(2));
    }
    None
}

/// A module whose darkness is known: its center and whether it is dark.
pub(super) type Known = ([f32; 2], bool);

/// The fixed modules of a symbol of side `n`.
pub(super) fn fixed_modules(n: usize) -> Vec<Known> {
    (0..n)
        .flat_map(|y| (0..n).map(move |x| (x, y)))
        .filter_map(|(x, y)| Some(([x, y].map(|at| usize_f32(at) + 0.5), fixed(x, y)?)))
        .collect()
}

/// Count, sum and sum of squares of the gray levels of the light and of the dark `modules`,
/// whose centers lie at `place` in the image.
#[inline]
pub(super) fn sums(
    image: Gray<'_>,
    modules: &[Known],
    place: impl Fn([f32; 2]) -> [f32; 2],
) -> [[f32; 3]; 2] {
    // Of all modules and of the dark ones, by lane.
    let mut lanes = [[[0_f32; 8]; 3]; 2];
    let mut add = |group: &[Known; 8], used: usize| {
        let mut places = [[0.; 8]; 2];
        for (k, &(at, _)) in group.iter().enumerate() {
            let [x, y] = place(at);
            (places[0][k], places[1][k]) = (x - 0.5, y - 0.5);
        }
        let levels = image.levels(places);
        let all: [f32; 8] = from_fn(|k| f32::from(u8::from(k < used)));
        let dark: [f32; 8] = from_fn(|k| all[k] * f32::from(u8::from(group[k].1)));
        for (lanes, share) in lanes.iter_mut().zip([all, dark]) {
            for k in 0..8 {
                lanes[0][k] += share[k];
                lanes[1][k] += share[k] * levels[k];
                lanes[2][k] += share[k] * levels[k] * levels[k];
            }
        }
    };
    let (groups, rest) = modules.as_chunks();
    for group in groups {
        add(group, 8);
    }
    if let Some(&last) = rest.last() {
        add(&from_fn(|k| *rest.get(k).unwrap_or(&last)), rest.len());
    }
    let [all, dark] = lanes.map(|sums| sums.map(|lanes| lanes.iter().sum::<f32>()));
    [from_fn(|power| all[power] - dark[power]), dark]
}

/// The place in the image of one in modules on the affine `grid`.
#[inline]
pub(super) fn affine(grid: &[f32; 8]) -> impl Fn([f32; 2]) -> [f32; 2] {
    let [ax, bx, cx, ay, by, cy, ..] = *grid;
    move |[x, y]| [ax * x + bx * y + cx, ay * x + by * y + cy]
}

impl Gray<'_> {
    fn module(self, transform: &[f32; 8], x: usize, y: usize) -> Option<f32> {
        self.projected(transform, usize_f32(x) + 0.5, usize_f32(y) + 0.5)
    }

    /// How clearly the fixed `modules` of a symbol of side `n` stand out on the affine `grid`,
    /// with the light `paper` on rows and columns there: how far the means of the light and the
    /// dark levels lie apart, in standard deviations.
    fn separation(
        self,
        grid: &[f32; 8],
        n: usize,
        modules: &[Known],
        paper: &[f32],
    ) -> Option<f32> {
        for [x, y] in [[0, 0], [n - 1, 0], [n - 1, n - 1], [0, n - 1]] {
            self.module(grid, x, y)?;
        }
        let mut sums = sums(self, modules, affine(grid));
        for &line in paper {
            for k in 0..n {
                let k = usize_f32(k) + 0.5;
                // The quiet zone may lie outside the image.
                let levels = [(k, line), (line, k)].map(|(x, y)| self.projected(grid, x, y));
                for level in levels.into_iter().flatten() {
                    for (sum, power) in sums[0].iter_mut().zip([1., level, level * level]) {
                        *sum += power;
                    }
                }
            }
        }
        let [light, dark] = sums.map(|[count, sum, _]| sum / count);
        let squares = sums.map(|[count, sum, squares]| squares - sum * sum / count);
        let count = sums[0][0] + sums[1][0];
        let spread = (squares.iter().sum::<f32>().max(0.) / count).sqrt();
        Some((light - dark).abs() / (spread + 2.))
    }
}

/// The grid of `transform` for a symbol of side `n`, tuned by coordinate descent on
/// its six affine parameters to maximize the separation of its fixed modules, given up if that
/// is below `least` before the first and after a round.
fn refine(image: Gray<'_>, mut transform: [f32; 8], n: usize, least: [f32; 2]) -> Option<[f32; 8]> {
    let modules = fixed_modules(n);
    let separation = |t: &[f32; 8]| image.separation(t, n, &modules, &[]);
    let mut best = separation(&transform)?;
    if best < least[0] {
        return None;
    }
    let module = transform[0].hypot(transform[3]);
    let mut step = 0.3;
    let mut evaluations = 0;
    while step > 0.03 && evaluations < EVALUATION_LIMIT {
        let mut improved = false;
        for parameter in [2, 5, 0, 3, 1, 4] {
            // Translations move by `step` modules, the axes so that the far corner does.
            let unit = if parameter == 2 || parameter == 5 {
                step * module
            } else {
                step * module / usize_f32(n)
            };
            for direction in [1., -1.] {
                let mut candidate = transform;
                candidate[parameter] += direction * unit;
                // The axes turn and stretch about the middle of the finder.
                if parameter % 3 != 2 {
                    candidate[parameter / 3 * 3 + 2] -= 3.5 * direction * unit;
                }
                evaluations += 1;
                if let Some(better) = separation(&candidate)
                    && better > best
                {
                    best = better;
                    transform = candidate;
                    improved = true;
                }
            }
        }
        if !improved {
            if best < least[1] {
                return None;
            }
            step *= 0.5;
        }
    }
    Some(transform)
}

/// Sides of the symbols M1 to M4.
const SIDES: [usize; 4] = [11, 13, 15, 17];
/// Least separation of the modules of a finder with the light line around it, and of
/// the fixed modules of a symbol.
const FINDER_SEPARATION: f32 = 1.2;
const SYMBOL_SEPARATION: f32 = 1.;
/// Least contrast of the timing patterns in parts of that of the light ring of the finder: this
/// many times the contrast of the ring in parts of the full one, less a constant.
const TIMED: f32 = 1.4;
const TIMED_LESS: f32 = 0.8;
/// Modules from a symbol to where the paper beside it is measured.
const PAPER: f32 = 0.8;
/// Largest share of the contrast that the modules of a read may leave unexplained: the
/// symbols of test photos leave up to 0.09, half of the other print more than this. The
/// first fits, on a grid not yet placed, may leave more.
const UNEXPLAINED: f32 = 0.12;
const UNPLACED: f32 = 0.25;
const PLACING_FITS: usize = 3;
/// Fits of the modules of a symbol, and how many of them, the first, may leave modules
/// between dark and light.
const FITS: usize = 24;
const OPEN_FITS: usize = 12;

/// `grid` (finder at the origin) turned by a quarter turn about the finder's
/// center.
pub(super) fn quarter_turn(grid: &[f32; 8]) -> [f32; 8] {
    let [ax, bx, x, ay, by, y, ..] = *grid;
    [
        bx,
        -ax,
        7f32.mul_add(ax, x),
        by,
        -ay,
        7f32.mul_add(ay, y),
        0.,
        0.,
    ]
}

/// The grid of the finder near `transform`, if its modules and the light line around it stand
/// out clearly. The fit is given up at a separation below `least`, as in [`refine`].
pub(super) fn finder_grid(
    image: Gray<'_>,
    transform: &[f32; 8],
    least: [f32; 2],
) -> Option<[f32; 8]> {
    let grid = refine(image, *transform, 7, least)?;
    (separation(image, &grid, 7, &[-0.5, 7.5])? >= FINDER_SEPARATION).then_some(grid)
}

/// Decode the Micro QR symbol with the grid `finder` of its finder, with its modules blurred
/// into each other. Returns the read, its grid and side.
pub(super) fn decode_blurred(
    image: Gray<'_>,
    finder: &[f32; 8],
) -> Option<(qr::Payload, [f32; 8], usize)> {
    let (grid, n) = symbol_at(image, finder)?;
    read_fitted(image, grid, n)
}

/// The grid and side of the symbol whose fixed modules stand out most around the finder on the
/// grid `finder`: it is turned so that the fixed modules of the smallest symbol stand out most,
/// then tuned to those of ever larger symbols.
fn symbol_at(image: Gray<'_>, finder: &[f32; 8]) -> Option<([f32; 8], usize)> {
    let turns = std::iter::successors(Some(*finder), |grid| Some(quarter_turn(grid)));
    let turns = turns
        .take(4)
        .filter_map(|grid| Some((separation(image, &grid, SIDES[0], &[-PAPER])?, grid)));
    let (_, mut grid) = turns.max_by(|a, b| a.0.total_cmp(&b.0))?;
    let mut best = (0., grid, 0);
    for n in SIDES {
        let paper = [-PAPER, usize_f32(n) + PAPER];
        let tuned = refine(image, grid, n, [0.; 2]);
        let Some((tuned, apart)) =
            tuned.and_then(|grid| Some((grid, separation(image, &grid, n, &paper)?)))
        else {
            break;
        };
        grid = tuned;
        if n == SIDES[0] && !is_timed(image, &grid, n) {
            return None;
        }
        if apart > best.0 {
            best = (apart, grid, n);
        }
    }
    let (apart, grid, n) = best;
    (apart >= SYMBOL_SEPARATION && is_timed(image, &grid, n)).then_some((grid, n))
}

/// Whether the timing patterns of the symbol of side `n` on `grid` show as much as its finder
/// lets expect: of a sharp finder its light ring, one module wide, has the full contrast, and
/// so must they. Under blur the ring loses contrast, and they lose it faster.
fn is_timed(image: Gray<'_>, grid: &[f32; 8], n: usize) -> bool {
    let mean = |modules: &mut dyn Iterator<Item = (usize, usize)>| {
        let levels = modules.filter_map(|(x, y)| image.module(grid, x, y));
        let (sum, count) = levels.fold((0., 0.), |(sum, count), level| (sum + level, count + 1.));
        sum / count
    };
    let ring = |from: usize, to: usize| {
        (from..=to).flat_map(move |k| [(k, from), (k, to), (from, k), (to, k)])
    };
    let timing = |first: usize| (first..n).step_by(2).flat_map(|k| [(k, 0), (0, k)]);
    let full =
        mean(&mut (0..8).flat_map(|k| [(k, 7), (7, k)])) - mean(&mut std::iter::once((3, 3)));
    let narrow = mean(&mut ring(1, 5)) - mean(&mut ring(0, 6).chain(ring(2, 4)));
    let timed = mean(&mut timing(9)) - mean(&mut timing(8));
    let sharpness = narrow / full;
    timed / narrow >= TIMED * sharpness - TIMED_LESS
}

/// How clearly the fixed modules of a symbol of side `n` on `grid` stand out, with the
/// light `paper` on rows and columns there.
fn separation(image: Gray<'_>, grid: &[f32; 8], n: usize, paper: &[f32]) -> Option<f32> {
    image.separation(grid, n, &fixed_modules(n), paper)
}

/// The modules of a symbol of side `n` on `grid` that explain its gray levels.
fn fitted(
    image: Gray<'_>,
    grid: &[f32; 8],
    n: usize,
    before: Option<&Fit>,
    decided: bool,
) -> Option<Fit> {
    let level = |x: isize, y: isize| {
        let center = |v: isize| isize_f32(v) + 0.5;
        let (x, y) = (center(x), center(y));
        image.projected(grid, x, y)
    };
    module_fit::fit([n; 2], level, fixed, before, decided)
}

/// Read the symbol of side `n` near `grid` from the modules that explain its gray levels.
/// Every fit of the modules, first of any darkness, places the grid of the next.
fn read_fitted(
    image: Gray<'_>,
    mut grid: [f32; 8],
    n: usize,
) -> Option<(qr::Payload, [f32; 8], usize)> {
    let mut before: Option<Fit> = None;
    for round in 0..FITS {
        let decided = round >= OPEN_FITS;
        let fit = fitted(image, &grid, n, before.as_ref(), decided)?;
        let most = if round < PLACING_FITS {
            UNPLACED
        } else {
            UNEXPLAINED
        };
        if fit.left > most {
            return None;
        }
        if decided {
            if before.is_some_and(|before| before.modules == fit.modules) {
                return None;
            }
            let read = orientations(&dark_modules(&fit), n, &grid)
                .into_iter()
                .find_map(|(modules, grid)| {
                    let (symbol, mask) = format(&modules, n, 2)?;
                    let read = (micro_qr::size(symbol) == n)
                        .then(|| micro_qr::decode_matrix(&modules, n, symbol, mask))??;
                    Some((read, grid, n))
                });
            if read.is_some() {
                return read;
            }
        }
        grid = module_fit::placed(image, &grid, [n; 2], &fit.picture)?;
        before = Some(fit);
    }
    None
}

/// The modules of a decided `fit`, `true` for dark ones.
fn dark_modules(fit: &Fit) -> Vec<bool> {
    fit.modules.iter().map(|&darkness| darkness > 0.5).collect()
}

/// `modules` of side `n` sampled on `grid`, and the same modules transposed with the
/// mirrored grid that samples them so.
fn orientations(modules: &[bool], n: usize, grid: &[f32; 8]) -> [(Vec<bool>, [f32; 8]); 2] {
    let transposed: Vec<bool> = (0..n * n)
        .map(|at| modules[(at % n) * n + at / n])
        .collect();
    let mirrored = [
        grid[1], grid[0], grid[2], grid[4], grid[3], grid[5], grid[7], grid[6],
    ];
    [(modules.to_vec(), *grid), (transposed, mirrored)]
}

/// The symbol number and mask that the format modules of `modules`, of side `n`,
/// read with at most `most` bit errors.
pub(super) fn format(modules: &[bool], n: usize, most: u32) -> Option<(usize, usize)> {
    let word = (0..15).fold(0_u16, |word, bit| {
        let (x, y) = micro_qr::format_position(bit);
        (word << 1) | u16::from(modules[y * n + x])
    });
    let (symbol, mask, errors) = micro_qr::read_format(word)?;
    (errors <= most).then_some((symbol, mask))
}

#[cfg(test)]
pub(super) mod tests {
    use crate::multiformat::numeric::{f32_u8, f32_usize, usize_f32};

    /// Zint 2.16 `-b 97 --vers=3 --secure=2 -d abc`.
    const M3_M_ABC: [&str; 15] = [
        "#######.#.#.#.#",
        "#.....#.#.##.##",
        "#.###.#..#.#..#",
        "#.###.#..#.#.#.",
        "#.###.#.##..##.",
        "#.....#..#..###",
        "#######.##.#..#",
        "........#...##.",
        "#.....#####...#",
        ".#####.....#.##",
        "#..##.######..#",
        ".#.#..#.####.#.",
        "##.###.######..",
        ".#.######.#.###",
        "#####.##......#",
    ];

    /// Module-to-pixel grid with `module` pixels per module, turned by `turn` radians
    /// around the pixel `origin`.
    fn grid(module: f32, turn: f32, origin: [f32; 2]) -> [f32; 8] {
        let (sin, cos) = turn.sin_cos();
        [
            module * cos,
            -module * sin,
            origin[0],
            module * sin,
            module * cos,
            origin[1],
            0.,
            0.,
        ]
    }

    /// The modules of the symbol, its number and mask.
    pub fn symbol() -> (Vec<bool>, usize, usize) {
        let modules: Vec<bool> = M3_M_ABC.concat().bytes().map(|b| b == b'#').collect();
        let (symbol, mask) = super::format(&modules, 15, 0).unwrap();
        (modules, symbol, mask)
    }

    /// The `modules` of a symbol of side 15 under `truth`, dark 60 on light 200, area-sampled and blurred by a
    /// Gaussian of `sigma` pixels, with a fixed noise pattern of `noise` levels.
    fn render(modules: &[bool], truth: &[f32; 8], side: usize, sigma: f32, noise: f32) -> Vec<u8> {
        let det = truth[0] * truth[4] - truth[1] * truth[3];
        let mut plane = vec![0_f32; side * side];
        for (index, value) in plane.iter_mut().enumerate() {
            let mut sum = 0.;
            for sub in 0..16 {
                let px = usize_f32(index % side) + (usize_f32(sub % 4) + 0.5) / 4.;
                let py = usize_f32(index / side) + (usize_f32(sub / 4) + 0.5) / 4.;
                let (dx, dy) = (px - truth[2], py - truth[5]);
                let x = (truth[4] * dx - truth[1] * dy) / det;
                let y = (truth[0] * dy - truth[3] * dx) / det;
                let inside = [x, y].iter().all(|v| (0. ..15.).contains(v));
                let [column, row] = [x, y].map(f32_usize);
                let dark = inside && modules[row * 15 + column];
                sum += if dark { 60. } else { 200. };
            }
            *value = sum / 16.;
        }
        let reach = f32_usize((3. * sigma).ceil());
        let kernel: Vec<f32> = (0..=2 * reach)
            .map(|i| {
                let d = usize_f32(i) - usize_f32(reach);
                (-0.5 * d * d / (sigma * sigma)).exp()
            })
            .collect();
        let total: f32 = kernel.iter().sum();
        let pass = |plane: &[f32], step: usize| -> Vec<f32> {
            (0..side * side)
                .map(|i| {
                    let (x, y) = (i % side, i / side);
                    let along = if step == 1 { x } else { y };
                    kernel
                        .iter()
                        .enumerate()
                        .map(|(k, w)| {
                            let at = (along + k).saturating_sub(reach).min(side - 1);
                            let j = if step == 1 {
                                y * side + at
                            } else {
                                at * side + x
                            };
                            w * plane[j]
                        })
                        .sum::<f32>()
                        / total
                })
                .collect()
        };
        let blurred = pass(&pass(&plane, 1), side);
        blurred
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let wobble = usize_f32((i * 7919 + 13) % 17) / 8. - 1.;
                f32_u8(noise.mul_add(wobble, *v).round().clamp(0., 255.))
            })
            .collect()
    }

    #[test]
    fn a_symbol_blurred_over_half_a_module_reads_from_its_finder() {
        let side = 120;
        let module = 5.5;
        let truth = grid(module, 0.15, [30., 25.]);
        let gray = render(&symbol().0, &truth, side, 0.6 * module, 4.);
        let image = super::Gray::new(&gray, side, side);
        // The finder estimate: a third of a module off and 4 % too large.
        let start = grid(module * 1.04, 0.17, [31.8, 26.5]);
        // Any rotation of the finder's grid serves.
        let turned = super::quarter_turn(&super::quarter_turn(&start));
        let finder = super::finder_grid(image, &turned, [0.; 2]).unwrap();
        let (read, ..) = super::decode_blurred(image, &finder).unwrap();
        assert_eq!(read.text, "abc");
    }
    #[test]
    fn a_sharp_finder_without_timing_patterns_is_no_symbol() {
        let truth = grid(5.5, 0.15, [30., 25.]);
        let found = |modules: &[bool]| {
            let gray = render(modules, &truth, 120, 1., 4.);
            super::symbol_at(super::Gray::new(&gray, 120, 120), &truth).map(|(_, n)| n)
        };
        let (mut modules, ..) = symbol();
        assert_eq!(found(&modules), Some(15));
        // As beside the finder of an ordinary QR code.
        for k in 8..15 {
            modules[k] = k > 10;
            modules[k * 15] = k < 11;
        }
        assert_eq!(found(&modules), None);
    }
}
