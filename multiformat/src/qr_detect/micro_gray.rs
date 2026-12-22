//! Gray refinement of small Micro QR grids. At two pixels a module and less, a
//! frame-wide threshold merges neighboring modules and an orientation that the
//! finder, format and timing modules support still samples a wrong grid. The gray
//! values of the fixed modules (finder, separator, timing) still separate: the
//! grid is tuned to maximize that separation and the other modules are classified
//! against the level it learns.
//!
//! Under blur of about half a module, at any module size, the binary image no
//! longer separates the format and timing modules. [`decode_blurred`] then looks for
//! the modules whose blurred picture explains the gray levels, from the grid of the
//! finder; [`outlined`] gives [`decode_on`] a grid where the finder is lost too.
use crate::{gray_sample::bilinear, micro_qr, module_fit::Fit, numeric::usize_f32};

/// Largest number of contrast evaluations spent on one refinement.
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

/// The gray levels of an image.
pub(super) struct Frame<'a> {
    pub(super) gray: &'a [u8],
    pub(super) width: usize,
    pub(super) height: usize,
}

impl Frame<'_> {
    fn at(&self, transform: &[f32; 8], x: f32, y: f32) -> Option<f32> {
        bilinear(self.gray, self.width, self.height, transform, x, y)
    }

    fn sample(&self, transform: &[f32; 8], x: usize, y: usize) -> Option<f32> {
        self.at(transform, usize_f32(x) + 0.5, usize_f32(y) + 0.5)
    }

    /// Dark and light means of the fixed modules.
    fn means(&self, transform: &[f32; 8], modules: &[(usize, usize, bool)]) -> Option<(f32, f32)> {
        let (mut dark, mut light, mut dark_count, mut light_count) = (0., 0., 0., 0.);
        for &(x, y, expected) in modules {
            let value = self.sample(transform, x, y)?;
            if expected {
                dark += value;
                dark_count += 1.;
            } else {
                light += value;
                light_count += 1.;
            }
        }
        Some((dark / dark_count, light / light_count))
    }
}

/// The grid of `transform` for a symbol of side `n`, tuned by coordinate descent on
/// its six affine parameters to maximize the separation of the dark and light fixed
/// `modules`, whose mean levels it returns too.
fn refine(
    frame: &Frame<'_>,
    mut transform: [f32; 8],
    modules: &[(usize, usize, bool)],
    n: usize,
) -> Option<([f32; 8], f32, f32)> {
    let contrast = |t: &[f32; 8]| frame.means(t, modules).map(|(d, l)| (l - d).abs());
    let mut best = contrast(&transform)?;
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
                if let Some(value) = contrast(&candidate)
                    && value > best
                {
                    best = value;
                    transform = candidate;
                    improved = true;
                }
            }
        }
        if !improved {
            step *= 0.5;
        }
    }
    let (dark, light) = frame.means(&transform, modules)?;
    Some((transform, dark, light))
}

/// Decode a Micro QR symbol of `symbol` number on the grid `transform` (finder at the
/// origin) after gray refinement; returns the read and the refined grid.
pub(super) fn decode(
    frame: &Frame<'_>,
    transform: &[f32; 8],
    symbol: usize,
    mask: usize,
) -> Option<(crate::qr::Payload, [f32; 8])> {
    let n = micro_qr::size(symbol);
    let (refined, dark, light) = refine(frame, *transform, &fixed_modules(n), n)?;
    if (light - dark).abs() < 12. {
        return None;
    }
    let cut = dark.midpoint(light);
    let mut grid = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            grid.push((frame.sample(&refined, x, y)? < cut) == (dark < light));
        }
    }
    let read = format(&grid, n, 3).filter(|&(symbol, _)| micro_qr::size(symbol) == n);
    let searched = Some((symbol, mask)).filter(|&searched| read != Some(searched));
    read.into_iter()
        .chain(searched)
        .find_map(|(symbol, mask)| micro_qr::decode_matrix(&grid, n, symbol, mask))
        .map(|read| (read, refined))
}

/// Mean darkness of the data modules beside a finder taken as evidence of a symbol;
/// data darker than the finder's core is not a symbol's.
const DATA_DARKNESS: std::ops::RangeInclusive<f32> = 0.25..=0.85;
/// Side of the smallest symbol, M1.
const SMALLEST: usize = 11;
/// Sides of the symbols M1 to M4.
const SIDES: [usize; 4] = [11, 13, 15, 17];
/// Least [`separation`] in the outline of a symbol: 19 of 20 blurred symbols of test
/// photos have more, and a twelfth of the other print.
const OUTLINED_SEPARATION: f32 = 1.;
/// Largest share of the contrast that the modules of a read may leave unexplained: the
/// symbols of test photos leave up to 0.09, half of the other print more than this.
const UNEXPLAINED: f32 = 0.12;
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

/// Mean darkness of the data modules of the smallest symbol on `grid`, from the
/// quiet zone a module beyond the finder's outer sides (0) to its core (1); none off
/// the image. Blur keeps it near one half on a symbol, where the paper around a lone
/// finder-like pattern stays light.
fn data_darkness(frame: &Frame<'_>, grid: &[f32; 8]) -> Option<f32> {
    let at = |x: f32, y: f32| frame.at(grid, x, y);
    let mut light = 0.;
    for k in 0..7 {
        let k = usize_f32(k) + 0.5;
        light += at(-1., k)? + at(k, -1.)?;
    }
    light /= 14.;
    let mut dark = 0.;
    for y in 2..5 {
        for x in 2..5 {
            dark += frame.sample(grid, x, y)?;
        }
    }
    dark /= 9.;
    if (light - dark).abs() < 12. {
        return None;
    }
    let n = SMALLEST;
    let (mut sum, mut count) = (0., 0.);
    for y in 1..n {
        for x in 1..n {
            if fixed(x, y).is_none() {
                sum += (light - frame.sample(grid, x, y)?) / (light - dark);
                count += 1.;
            }
        }
    }
    Some(sum / count)
}

/// Whether a rotation of grid `transform` (finder at the origin) has the data
/// modules of a symbol beside its finder.
pub(super) fn symbol_beside(frame: &Frame<'_>, transform: &[f32; 8]) -> bool {
    std::iter::successors(Some(*transform), |t| Some(quarter_turn(t)))
        .take(4)
        .any(|t| data_darkness(frame, &t).is_some_and(|d| DATA_DARKNESS.contains(&d)))
}

/// Decode a Micro QR symbol whose modules blur into each other from the grid of its
/// finder, `transform`. The grid is tuned to the finder, then, in the rotation with
/// most data beside the finder, to the fixed modules of the smallest symbol. The
/// modules there that explain the gray levels give the format and so the side.
/// Returns the read, its grid and side.
pub(super) fn decode_blurred(
    frame: &Frame<'_>,
    transform: &[f32; 8],
) -> Option<(crate::qr::Payload, [f32; 8], usize)> {
    let (tuned, ..) = refine(frame, *transform, &fixed_modules(7), 7)?;
    let grid = std::iter::successors(Some(tuned), |t| Some(quarter_turn(t)))
        .take(4)
        .filter_map(|t| Some((data_darkness(frame, &t)?, t)))
        .filter(|(darkness, _)| DATA_DARKNESS.contains(darkness))
        .max_by(|a, b| a.0.total_cmp(&b.0))?
        .1;
    let (grid, dark, light) = refine(frame, grid, &fixed_modules(SMALLEST), SMALLEST)?;
    if (light - dark).abs() < 12. {
        return None;
    }
    // The format modules, which name the side, also lie in the smallest symbol.
    let open = fitted(frame, &grid, SMALLEST, None, false)?;
    let smallest = fitted(frame, &grid, SMALLEST, Some(&open), true)?;
    let n = orientations(&dark_modules(&smallest), SMALLEST, &grid)
        .into_iter()
        .find_map(|(modules, _)| Some(micro_qr::size(format(&modules, SMALLEST, 2)?.0)))?;
    let (grid, ..) = refine(frame, grid, &fixed_modules(n), n)?;
    read_fitted(frame, grid, n)
}

/// The grid and side of the Micro QR symbol that fills the rectangle `quad`: of all sides
/// and rotations, the printed one separates the fixed modules most.
pub(super) fn outlined(frame: &Frame<'_>, quad: &[[f32; 2]; 4]) -> Option<([f32; 8], usize)> {
    let (separation, grid, n) = SIDES
        .into_iter()
        .flat_map(|n| (0..4).map(move |corner| (n, corner)))
        .filter_map(|(n, corner)| {
            let [origin, right, _, down] = std::array::from_fn(|i| quad[(corner + i) % 4]);
            let axis = |to: [f32; 2], k: usize| (to[k] - origin[k]) / usize_f32(n);
            let grid = [
                axis(right, 0),
                axis(down, 0),
                origin[0],
                axis(right, 1),
                axis(down, 1),
                origin[1],
                0.,
                0.,
            ];
            Some((separation(frame, &grid, n)?, grid, n))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    (separation >= OUTLINED_SEPARATION).then_some((grid, n))
}

/// Decode the Micro QR symbol of side `n` near `grid`.
pub(super) fn decode_on(
    frame: &Frame<'_>,
    grid: [f32; 8],
    n: usize,
) -> Option<(crate::qr::Payload, [f32; 8], usize)> {
    let (grid, ..) = refine(frame, grid, &fixed_modules(n), n)?;
    read_fitted(frame, grid, n)
}

/// How far the light and dark fixed modules of a symbol of side `n` on `grid`, with the
/// quiet zone beside them, lie apart, in standard deviations of their gray levels.
fn separation(frame: &Frame<'_>, grid: &[f32; 8], n: usize) -> Option<f32> {
    // Count, sum and sum of squares of the light and the dark levels.
    let mut levels = [[0_f32; 3]; 2];
    let mut add = |dark: bool, value: f32| {
        let sums = &mut levels[usize::from(dark)];
        for (sum, power) in sums.iter_mut().zip([1., value, value * value]) {
            *sum += power;
        }
    };
    for (x, y, dark) in fixed_modules(n) {
        add(dark, frame.sample(grid, x, y)?);
    }
    for k in 0..n {
        let k = usize_f32(k) + 0.5;
        for (x, y) in [(k, -0.8), (-0.8, k)] {
            // The quiet zone may lie outside the image.
            if let Some(value) = frame.at(grid, x, y) {
                add(false, value);
            }
        }
    }
    let [light, dark] = levels.map(|[count, sum, _]| sum / count);
    let squares: f32 = levels
        .iter()
        .map(|[count, sum, squares]| squares - sum * sum / count)
        .sum();
    let spread = (squares.max(0.) / (levels[0][0] + levels[1][0])).sqrt();
    Some((light - dark).abs() / (spread + 2.))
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
        let center = |v: isize| crate::numeric::isize_f32(v) + 0.5;
        let (x, y) = (center(x), center(y));
        frame.at(grid, x, y)
    };
    crate::module_fit::fit(n, level, fixed, before, decided)
}

/// The `grid` of a symbol of side `n`, its corners moved by a step to where the image looks
/// most like `picture`, the levels at the module centers of the symbol and one around it.
fn placed(frame: &Frame<'_>, grid: &[f32; 8], n: usize, picture: &[f32]) -> Option<[f32; 8]> {
    let side = usize_f32(n);
    let level = |x: f32, y: f32, [right, down]: [f32; 2]| {
        let mut grid = *grid;
        for (k, by) in [(0, right), (3, down)] {
            // Moves the place in the image, whatever the perspective.
            grid[k] += by * grid[6];
            grid[k + 1] += by * grid[7];
            grid[k + 2] += by;
        }
        frame.at(&grid, x, y)
    };
    let mut system = crate::blur::System::<8>::EMPTY;
    for (at, pictured) in picture.iter().enumerate() {
        let [x, y] = [at % (n + 2), at / (n + 2)].map(|v| usize_f32(v) - 0.5);
        let step = |by| Some(level(x, y, by)? - level(x, y, [-by[0], -by[1]])?);
        if let (Some(seen), Some(right), Some(down)) =
            (level(x, y, [0.; 2]), step([0.5, 0.]), step([0., 0.5]))
        {
            let [[left, right_share], [top, bottom]] = [x, y].map(|at| [1. - at / side, at / side]);
            let shares = [
                left * top,
                right_share * top,
                right_share * bottom,
                left * bottom,
            ];
            let row = std::array::from_fn(|i| shares[i / 2] * [right, down][i % 2]);
            system.add(&row, pictured - seen);
        }
    }
    let moves = system.solve(1e-3, 1.)?;
    let corners = [[0., 0.], [side, 0.], [side, side], [0., side]];
    let mut targets = corners.map(|[x, y]| super::map(grid, x, y));
    for (target, by) in targets.iter_mut().flatten().zip(moves) {
        *target += by;
    }
    super::homography(corners, targets)
}

/// Read the symbol of side `n` near `grid` from the modules that explain its gray levels.
/// Every fit of the modules, first of any darkness, places the grid of the next.
fn read_fitted(
    frame: &Frame<'_>,
    mut grid: [f32; 8],
    n: usize,
) -> Option<(crate::qr::Payload, [f32; 8], usize)> {
    let mut before: Option<Fit> = None;
    for round in 0..FITS {
        let decided = round >= OPEN_FITS;
        let fit = fitted(frame, &grid, n, before.as_ref(), decided)?;
        if fit.left > UNEXPLAINED {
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
        grid = placed(frame, &grid, n, &fit.picture)?;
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
    use crate::numeric::usize_f32;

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
                let [column, row] = [x, y].map(crate::numeric::f32_usize);
                let dark = inside && modules[row * 15 + column];
                sum += if dark { 60. } else { 200. };
            }
            *value = sum / 16.;
        }
        let reach = crate::numeric::f32_usize((3. * sigma).ceil());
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
                crate::numeric::f32_u8(noise.mul_add(wobble, *v).round().clamp(0., 255.))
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
        let (_, symbol, mask) = symbol();
        assert!(super::decode(&frame, &start, symbol, mask).is_none());
        // Any rotation of the finder's grid serves.
        let turned = super::quarter_turn(&super::quarter_turn(&start));
        assert!(super::symbol_beside(&frame, &turned));
        let (read, ..) = super::decode_blurred(&frame, &turned).unwrap();
        assert_eq!(read.text, "abc");
    }

    #[test]
    fn a_blurred_symbol_reads_from_its_outline() {
        let side = 120;
        let module = 5.5;
        let truth = grid(module, 0.15, [30., 25.]);
        let gray = render(&truth, side, 0.65 * module, 2.);
        let frame = square(&gray, side);
        // The outline starts at any corner and is a third of a module off.
        let outline = [[15.3, 0.], [15., 15.2], [-0.3, 15.], [0., -0.2]]
            .map(|[x, y]| super::super::map(&truth, x, y));
        let (grid, n) = super::outlined(&frame, &outline).unwrap();
        assert_eq!(n, 15);
        let (read, ..) = super::decode_on(&frame, grid, n).unwrap();
        assert_eq!(read.text, "abc");
        // Stripes separate no fixed modules.
        let stripes: Vec<u8> = (0..side * side)
            .map(|i| if i % side / 6 % 2 == 0 { 60 } else { 200 })
            .collect();
        assert!(super::outlined(&square(&stripes, side), &outline).is_none());
    }

    #[test]
    fn a_small_blurred_symbol_reads_on_a_grid_tuned_to_its_fixed_modules() {
        let side = 48;
        let truth = grid(1.7, 0.2, [12., 8.]);
        let gray = render(&truth, side, 0.5, 0.);
        let frame = square(&gray, side);
        // The finder estimate: a third of a module off and 4% too large.
        let start = grid(1.77, 0.23, [12.6, 8.5]);
        let n = 15;
        let (_, symbol, mask) = symbol();
        let at = |t: &[f32; 8], x: usize, y: usize| {
            let p = super::super::map(t, usize_f32(x) + 0.5, usize_f32(y) + 0.5);
            gray[crate::numeric::f32_usize(p[1]) * side + crate::numeric::f32_usize(p[0])] < 130
        };
        let hard: Vec<bool> = (0..n * n).map(|i| at(&start, i % n, i / n)).collect();
        assert!(crate::micro_qr::decode_matrix(&hard, n, symbol, mask).is_none());
        let (read, _) = super::decode(&frame, &start, symbol, mask).unwrap();
        assert_eq!(read.text, "abc");
    }
}
