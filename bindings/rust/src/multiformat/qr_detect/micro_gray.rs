//! Micro QR symbols read from gray levels, from the place of their finder.
//!
//! At two pixels a module and less, or under blur of about half a module at any size, no
//! threshold separates the modules. The gray levels of the fixed ones (finder, separator,
//! timing) still differ: the grid is tuned to tell them apart as clearly as possible,
//! first on the finder and then on ever larger symbols. The other modules are those whose
//! blurred picture explains the gray levels.
use crate::multiformat::numeric::isize_f32;
use crate::multiformat::{gray_sample::Frame, micro_qr, module_fit::Fit, numeric::usize_f32};

/// Largest number of separations measured on one refinement.
const EVALUATION_LIMIT: usize = 300;

/// Whether the module at (`x`, `y`) of a symbol is fixed dark (`Some(true)`), fixed
/// light (`Some(false)`) or carries data.
fn fixed(x: usize, y: usize) -> Option<bool> {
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

/// The fixed modules of a symbol of side `n`, with their expected darkness.
fn fixed_modules(n: usize) -> Vec<(usize, usize, bool)> {
    (0..n)
        .flat_map(|y| (0..n).map(move |x| (x, y)))
        .filter_map(|(x, y)| fixed(x, y).map(|dark| (x, y, dark)))
        .collect()
}

impl Frame<'_> {
    fn sample(&self, transform: &[f32; 8], x: usize, y: usize) -> Option<f32> {
        self.at(transform, usize_f32(x) + 0.5, usize_f32(y) + 0.5)
    }

    /// How clearly the fixed `modules` of a symbol of side `n` stand out on `grid`, with the
    /// light `paper` on rows and columns there: how far the means of the light and the dark
    /// levels lie apart, in standard deviations.
    fn separation(
        &self,
        grid: &[f32; 8],
        n: usize,
        modules: &[(usize, usize, bool)],
        paper: &[f32],
    ) -> Option<f32> {
        // Count, sum and sum of squares of the light and the dark levels.
        let mut sums = [[0_f32; 3]; 2];
        let mut add = |dark: bool, value: f32| {
            let sums = &mut sums[usize::from(dark)];
            for (sum, power) in sums.iter_mut().zip([1., value, value * value]) {
                *sum += power;
            }
        };
        for &(x, y, dark) in modules {
            add(dark, self.sample(grid, x, y)?);
        }
        for &line in paper {
            for k in 0..n {
                let k = usize_f32(k) + 0.5;
                // The quiet zone may lie outside the image.
                let levels = [(k, line), (line, k)].map(|(x, y)| self.at(grid, x, y));
                levels.into_iter().flatten().for_each(|v| add(false, v));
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
/// its six affine parameters to maximize the separation of its fixed modules.
fn refine(frame: &Frame<'_>, mut transform: [f32; 8], n: usize) -> Option<[f32; 8]> {
    let modules = fixed_modules(n);
    let separation = |t: &[f32; 8]| frame.separation(t, n, &modules, &[]);
    let mut best = separation(&transform)?;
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
fn quarter_turn(grid: &[f32; 8]) -> [f32; 8] {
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

/// Decode the Micro QR symbol whose finder lies near the grid `transform`, with its modules
/// blurred into each other. Returns the read, its grid and side.
pub(super) fn decode_blurred(
    frame: &Frame<'_>,
    transform: &[f32; 8],
) -> Option<(crate::multiformat::qr::Payload, [f32; 8], usize)> {
    let (grid, n) = symbol_at(frame, transform)?;
    read_fitted(frame, grid, n)
}

/// The grid and side of the symbol whose fixed modules stand out most around the finder near
/// the grid `transform`. The grid is tuned to the finder, then to the fixed modules of the
/// smallest symbol in the rotation that separates them most, and grows with the sides from
/// there.
fn symbol_at(frame: &Frame<'_>, transform: &[f32; 8]) -> Option<([f32; 8], usize)> {
    let finder = refine(frame, *transform, 7)?;
    if separation(frame, &finder, 7, &[-0.5, 7.5])? < FINDER_SEPARATION {
        return None;
    }
    let turns = std::iter::successors(Some(finder), |grid| Some(quarter_turn(grid)));
    let smallest = turns.take(4).filter_map(|grid| {
        let grid = refine(frame, grid, SIDES[0])?;
        Some((separation(frame, &grid, SIDES[0], &[-PAPER])?, grid))
    });
    let (_, mut grid) = smallest.max_by(|a, b| a.0.total_cmp(&b.0))?;
    let symbols = SIDES.into_iter().map_while(|n| {
        grid = refine(frame, grid, n)?;
        let paper = [-PAPER, usize_f32(n) + PAPER];
        Some((separation(frame, &grid, n, &paper)?, (grid, n)))
    });
    let (apart, symbol) = symbols.max_by(|a, b| a.0.total_cmp(&b.0))?;
    (apart >= SYMBOL_SEPARATION).then_some(symbol)
}

/// How clearly the fixed modules of a symbol of side `n` on `grid` stand out, with the
/// light `paper` on rows and columns there.
fn separation(frame: &Frame<'_>, grid: &[f32; 8], n: usize, paper: &[f32]) -> Option<f32> {
    frame.separation(grid, n, &fixed_modules(n), paper)
}

/// The modules of a symbol of side `n` on `grid` that explain its gray levels.
fn fitted(
    frame: &Frame<'_>,
    grid: &[f32; 8],
    n: usize,
    before: Option<&Fit>,
    decided: bool,
) -> Option<Fit> {
    let level = |x: isize, y: isize| {
        let center = |v: isize| isize_f32(v) + 0.5;
        let (x, y) = (center(x), center(y));
        frame.at(grid, x, y)
    };
    crate::multiformat::module_fit::fit([n; 2], level, fixed, before, decided)
}

/// Read the symbol of side `n` near `grid` from the modules that explain its gray levels.
/// Every fit of the modules, first of any darkness, places the grid of the next.
fn read_fitted(
    frame: &Frame<'_>,
    mut grid: [f32; 8],
    n: usize,
) -> Option<(crate::multiformat::qr::Payload, [f32; 8], usize)> {
    let mut before: Option<Fit> = None;
    for round in 0..FITS {
        let decided = round >= OPEN_FITS;
        let fit = fitted(frame, &grid, n, before.as_ref(), decided)?;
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
        grid = crate::multiformat::module_fit::placed(frame, &grid, [n; 2], &fit.picture)?;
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
fn format(modules: &[bool], n: usize, most: u32) -> Option<(usize, usize)> {
    let word = (0..15).fold(0_u16, |word, bit| {
        let (x, y) = micro_qr::format_position(bit);
        (word << 1) | u16::from(modules[y * n + x])
    });
    let (symbol, mask, errors) = micro_qr::read_format(word)?;
    (errors <= most).then_some((symbol, mask))
}

#[cfg(test)]
mod tests {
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

    fn square(gray: &[u8], side: usize) -> super::Frame<'_> {
        super::Frame {
            gray,
            width: side,
            height: side,
        }
    }

    /// The modules of the symbol, its number and mask.
    fn symbol() -> (Vec<bool>, usize, usize) {
        let modules: Vec<bool> = M3_M_ABC.concat().bytes().map(|b| b == b'#').collect();
        let (symbol, mask) = super::format(&modules, 15, 0).unwrap();
        (modules, symbol, mask)
    }

    /// The symbol under `truth`, dark 60 on light 200, area-sampled and blurred by a
    /// Gaussian of `sigma` pixels, with a fixed noise pattern of `noise` levels.
    fn render(truth: &[f32; 8], side: usize, sigma: f32, noise: f32) -> Vec<u8> {
        let (modules, ..) = symbol();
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
        let gray = render(&truth, side, 0.6 * module, 4.);
        let frame = square(&gray, side);
        // The finder estimate: a third of a module off and 4 % too large.
        let start = grid(module * 1.04, 0.17, [31.8, 26.5]);
        // Any rotation of the finder's grid serves.
        let turned = super::quarter_turn(&super::quarter_turn(&start));
        let (read, ..) = super::decode_blurred(&frame, &turned).unwrap();
        assert_eq!(read.text, "abc");
    }
}
