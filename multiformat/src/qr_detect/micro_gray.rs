//! Gray refinement of small Micro QR grids. At two pixels a module and less, a
//! frame-wide threshold merges neighboring modules and an orientation that the
//! finder, format and timing modules support still samples a wrong grid. The gray
//! values of the fixed modules (finder, separator, timing) still separate: the
//! grid is tuned to maximize that separation and the other modules are classified
//! against the level it learns.
//!
//! Under blur of about half a module, at any module size, the binary image no
//! longer separates the format and timing modules. [`decode_blurred`] tunes the
//! grid to the finder in gray, picks the blur that explains the finder's levels and
//! deconvolves the other modules before reading the format.
use crate::{gray_sample::bilinear, micro_qr, numeric::usize_f32};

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

struct Frame<'a> {
    gray: &'a [u8],
    width: usize,
    height: usize,
}

impl Frame<'_> {
    fn sample(&self, transform: &[f32; 8], x: usize, y: usize) -> Option<f32> {
        bilinear(
            self.gray,
            self.width,
            self.height,
            transform,
            usize_f32(x) + 0.5,
            usize_f32(y) + 0.5,
        )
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
/// its six affine parameters to maximize the light-minus-dark separation of the
/// fixed modules (`sign` -1 for light modules on a dark ground).
fn refine(
    frame: &Frame<'_>,
    mut transform: [f32; 8],
    modules: &[(usize, usize, bool)],
    n: usize,
    sign: f32,
) -> Option<([f32; 8], f32, f32)> {
    let contrast = |t: &[f32; 8]| frame.means(t, modules).map(|(d, l)| sign * (l - d));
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
    gray: &[u8],
    (width, height): (usize, usize),
    transform: &[f32; 8],
    symbol: usize,
    mask: usize,
) -> Option<(crate::qr::Payload, [f32; 8])> {
    let frame = Frame {
        gray,
        width,
        height,
    };
    let n = micro_qr::size(symbol);
    let modules = fixed_modules(n);
    let (dark, light) = frame.means(transform, &modules)?;
    let sign = if light >= dark { 1. } else { -1. };
    let (refined, dark, light) = refine(&frame, *transform, &modules, n, sign)?;
    if sign * (light - dark) < 12. {
        return None;
    }
    let cut = dark.midpoint(light);
    let mut grid = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            grid.push(sign * (frame.sample(&refined, x, y)? - cut) < 0.);
        }
    }
    let mut word = 0_u16;
    for i in 0..15 {
        let (x, y) = micro_qr::format_position(i);
        word = (word << 1) | u16::from(grid[y * n + x]);
    }
    let mut tries = vec![(symbol, mask)];
    if let Some((read_symbol, read_mask, errors)) = micro_qr::read_format(word)
        && errors <= 3
        && micro_qr::size(read_symbol) == n
        && (read_symbol, read_mask) != (symbol, mask)
    {
        tries.insert(0, (read_symbol, read_mask));
    }
    tries
        .into_iter()
        .find_map(|(symbol, mask)| micro_qr::decode_matrix(&grid, n, symbol, mask))
        .map(|read| (read, refined))
}

/// Gaussian blurs, in modules, among which the finder's gray levels choose before
/// the other modules are deconvolved.
const BLURS: [f32; 7] = [0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9];
/// Modules on each side of a module center that its blur reaches.
const REACH: usize = 2;
const SPAN: usize = 2 * REACH + 1;
/// Rounds of deconvolution.
const DECONVOLUTION_ROUNDS: usize = 8;
/// Mean darkness of the data modules beside a finder taken as evidence of a symbol;
/// data darker than the finder's core is not a symbol's.
const DATA_DARKNESS: std::ops::RangeInclusive<f32> = 0.25..=0.85;
/// Side of the smallest symbol, M1.
const SMALLEST: usize = 11;

/// Shares of a module center's darkness from the modules `-REACH..=REACH` along one
/// axis under a Gaussian blur of `sigma` modules.
fn weights(sigma: f32) -> [f32; SPAN] {
    std::array::from_fn(|i| {
        let k = usize_f32(i) - usize_f32(REACH);
        crate::retail_gray::normal_cdf((k + 0.5) / sigma)
            - crate::retail_gray::normal_cdf((k - 0.5) / sigma)
    })
}

/// Modules of a symbol of side `n` and its quiet zone, `REACH` wide, row by row.
struct Plane {
    side: usize,
    values: Vec<f32>,
}

impl Plane {
    /// The blurred darkness at the center of the symbol's module (`x`, `y`), whose
    /// window starts there on the plane.
    fn blurred(&self, weights: &[f32; SPAN], x: usize, y: usize) -> f32 {
        weights
            .iter()
            .enumerate()
            .map(|(dy, weight)| {
                let row = &self.values[(y + dy) * self.side + x..][..SPAN];
                weight * row.iter().zip(weights).map(|(v, w)| v * w).sum::<f32>()
            })
            .sum()
    }
}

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
    let at = |x: f32, y: f32| bilinear(frame.gray, frame.width, frame.height, grid, x, y);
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
pub(super) fn symbol_beside(
    gray: &[u8],
    (width, height): (usize, usize),
    transform: &[f32; 8],
) -> bool {
    let frame = Frame {
        gray,
        width,
        height,
    };
    std::iter::successors(Some(*transform), |t| Some(quarter_turn(t)))
        .take(4)
        .any(|t| data_darkness(&frame, &t).is_some_and(|d| DATA_DARKNESS.contains(&d)))
}

/// Decode a Micro QR symbol whose modules blur into each other from the grid of its
/// finder, `transform`. The grid is tuned to the finder, then, in the rotation with
/// most data beside the finder, to the fixed modules of the smallest symbol. Its
/// modules, deconvolved under the blur that best explains the finder's gray levels,
/// give the format and so the side, whose fixed modules tune the grid again before
/// the whole symbol is deconvolved. Returns the read, its grid and side.
pub(super) fn decode_blurred(
    gray: &[u8],
    (width, height): (usize, usize),
    transform: &[f32; 8],
) -> Option<(crate::qr::Payload, [f32; 8], usize)> {
    let frame = Frame {
        gray,
        width,
        height,
    };
    let finder = fixed_modules(7);
    let (dark, light) = frame.means(transform, &finder)?;
    let sign = if light >= dark { 1. } else { -1. };
    let (tuned, ..) = refine(&frame, *transform, &finder, 7, sign)?;
    let grid = std::iter::successors(Some(tuned), |t| Some(quarter_turn(t)))
        .take(4)
        .filter_map(|t| Some((data_darkness(&frame, &t)?, t)))
        .filter(|(darkness, _)| DATA_DARKNESS.contains(darkness))
        .max_by(|a, b| a.0.total_cmp(&b.0))?
        .1;
    let (grid, dark, light) = refine(&frame, grid, &fixed_modules(SMALLEST), SMALLEST, sign)?;
    if sign * (light - dark) < 12. {
        return None;
    }
    // The format modules lie next to the finder, beyond the blur's reach from the far
    // sides of the smallest symbol, so its modules tell the side.
    let modules = deconvolved(&frame, &grid, SMALLEST)?;
    orientations(modules, SMALLEST, &grid)
        .into_iter()
        .find_map(|(modules, grid)| {
            let (symbol, mask) = format(&modules, SMALLEST)?;
            let n = micro_qr::size(symbol);
            if n == SMALLEST {
                return micro_qr::decode_matrix(&modules, n, symbol, mask)
                    .map(|read| (read, grid, n));
            }
            let (grid, ..) = refine(&frame, grid, &fixed_modules(n), n, sign)?;
            let modules = deconvolved(&frame, &grid, n)?;
            micro_qr::decode_matrix(&modules, n, symbol, mask).map(|read| (read, grid, n))
        })
}

/// The blur, and the light and dark levels, that best explain the gray levels
/// `observed` of the finder modules whose blur windows on `plane` hold only known
/// modules.
fn fit_blur(
    plane: &Plane,
    observed: &[f32],
    index: impl Fn(usize, usize) -> usize,
) -> Option<([f32; SPAN], f32, f32)> {
    let mut best: Option<(f32, [f32; SPAN], f32, f32)> = None;
    for sigma in BLURS {
        let weights = weights(sigma);
        let pairs: Vec<(f32, f32)> = (0..6)
            .flat_map(|y| (0..6).map(move |x| (x, y)))
            .map(|(x, y)| (plane.blurred(&weights, x, y), observed[index(x, y)]))
            .collect();
        // Each level is light + (dark - light) * share of darkness: least squares in
        // the two levels.
        let (mut ll, mut ld, mut dd, mut on_light, mut on_dark) = (0., 0., 0., 0., 0.);
        for &(share, level) in &pairs {
            let lit = 1. - share;
            ll += lit * lit;
            ld += lit * share;
            dd += share * share;
            on_light += level * lit;
            on_dark += level * share;
        }
        let det = ll * dd - ld * ld;
        if det.abs() < 1e-6 {
            continue;
        }
        let light = (on_light * dd - on_dark * ld) / det;
        let dark = (on_dark * ll - on_light * ld) / det;
        let residual: f32 = pairs
            .iter()
            .map(|&(share, level)| {
                let error = level - light.mul_add(1. - share, dark * share);
                error * error
            })
            .sum();
        if best.is_none_or(|(least, ..)| residual < least) {
            best = Some((residual, weights, light, dark));
        }
    }
    best.map(|(_, weights, light, dark)| (weights, light, dark))
}

/// The modules of a symbol of side `n` on `grid`, deconvolved, dark `true`.
fn deconvolved(frame: &Frame<'_>, grid: &[f32; 8], n: usize) -> Option<Vec<bool>> {
    let side = n + 2 * REACH;
    let index = |x: usize, y: usize| (y + REACH) * side + x + REACH;
    // Gray levels of the symbol's modules; the quiet zone around them is known light.
    let mut observed = vec![0.; side * side];
    for y in 0..n {
        for x in 0..n {
            observed[index(x, y)] = frame.sample(grid, x, y)?;
        }
    }
    let known: Vec<Option<f32>> = (0..side * side)
        .map(|at| {
            let (x, y) = (at % side, at / side);
            if x < REACH || y < REACH || x >= n + REACH || y >= n + REACH {
                Some(0.)
            } else {
                fixed(x - REACH, y - REACH).map(|dark| if dark { 1. } else { 0. })
            }
        })
        .collect();
    let mut plane = Plane {
        side,
        values: known.iter().map(|value| value.unwrap_or(0.)).collect(),
    };
    let (weights, light, dark) = fit_blur(&plane, &observed, index)?;
    if (light - dark).abs() < 12. {
        return None;
    }
    let darkness: Vec<f32> = observed
        .iter()
        .map(|level| (level - light) / (dark - light))
        .collect();
    for ((value, known), darkness) in plane.values.iter_mut().zip(&known).zip(&darkness) {
        if known.is_none() {
            *value = darkness.clamp(0., 1.);
        }
    }
    // Each unknown module takes the darkness its center keeps once its neighbors'
    // shares are taken off.
    let center = weights[REACH] * weights[REACH];
    for _ in 0..DECONVOLUTION_ROUNDS {
        for y in 0..n {
            for x in 0..n {
                let at = index(x, y);
                if known[at].is_none() {
                    let others = plane.blurred(&weights, x, y) - center * plane.values[at];
                    plane.values[at] = ((darkness[at] - others) / center).clamp(0., 1.);
                }
            }
        }
    }
    Some(
        (0..n * n)
            .map(|at| plane.values[index(at % n, at / n)] > 0.5)
            .collect(),
    )
}

/// `modules` of side `n` sampled on `grid`, and the same modules transposed with the
/// mirrored grid that samples them so.
fn orientations(modules: Vec<bool>, n: usize, grid: &[f32; 8]) -> [(Vec<bool>, [f32; 8]); 2] {
    let transposed: Vec<bool> = (0..n * n)
        .map(|at| modules[(at % n) * n + at / n])
        .collect();
    let mirrored = [
        grid[1], grid[0], grid[2], grid[4], grid[3], grid[5], grid[7], grid[6],
    ];
    [(modules, *grid), (transposed, mirrored)]
}

/// The symbol number and mask that the format modules of `modules`, of side `n`,
/// read with at most two bit errors.
fn format(modules: &[bool], n: usize) -> Option<(usize, usize)> {
    let word = (0..15).fold(0_u16, |word, bit| {
        let (x, y) = micro_qr::format_position(bit);
        (word << 1) | u16::from(modules[y * n + x])
    });
    let (symbol, mask, errors) = micro_qr::read_format(word)?;
    (errors <= 2).then_some((symbol, mask))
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

    /// The symbol under `truth`, dark 95 on light 190, area-sampled and blurred.
    fn render(truth: &[f32; 8], side: usize) -> Vec<u8> {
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
                let dark = (0. ..15.).contains(&x)
                    && (0. ..15.).contains(&y)
                    && M3_M_ABC[crate::numeric::f32_usize(y)].as_bytes()
                        [crate::numeric::f32_usize(x)]
                        == b'#';
                sum += if dark { 95. } else { 190. };
            }
            *value = sum / 16.;
        }
        let mut gray = vec![0_u8; side * side];
        for y in 1..side - 1 {
            for x in 1..side - 1 {
                let blurred = (plane[y * side + x] * 4.
                    + plane[y * side + x - 1]
                    + plane[y * side + x + 1]
                    + plane[(y - 1) * side + x]
                    + plane[(y + 1) * side + x])
                    / 8.;
                gray[y * side + x] = crate::numeric::f32_u8(blurred.round());
            }
        }
        gray
    }

    /// The symbol under `truth`, dark 60 on light 200, area-sampled and blurred by a
    /// Gaussian of `sigma` pixels, with a fixed noise pattern of `noise` levels.
    fn render_gaussian(truth: &[f32; 8], side: usize, sigma: f32, noise: f32) -> Vec<u8> {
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
                let dark = (0. ..15.).contains(&x)
                    && (0. ..15.).contains(&y)
                    && M3_M_ABC[crate::numeric::f32_usize(y)].as_bytes()
                        [crate::numeric::f32_usize(x)]
                        == b'#';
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
    fn a_symbol_blurred_over_half_a_module_reads_deconvolved() {
        let side = 120;
        let module = 5.5;
        let truth = grid(module, 0.15, [30., 25.]);
        let gray = render_gaussian(&truth, side, 0.6 * module, 4.);
        // The finder estimate: a third of a module off and 4 % too large.
        let start = grid(module * 1.04, 0.17, [31.8, 26.5]);
        let word = (0..15).fold(0, |word, i| {
            let (x, y) = crate::micro_qr::format_position(i);
            (word << 1) | u16::from(M3_M_ABC[y].as_bytes()[x] == b'#')
        });
        let (symbol, mask, _) = crate::micro_qr::read_format(word).unwrap();
        assert!(super::decode(&gray, (side, side), &start, symbol, mask).is_none());
        // Any rotation of the finder's grid serves.
        let turned = super::quarter_turn(&super::quarter_turn(&start));
        assert!(super::symbol_beside(&gray, (side, side), &turned));
        let (read, ..) = super::decode_blurred(&gray, (side, side), &turned).unwrap();
        assert_eq!(read.text, "abc");
    }

    #[test]
    fn a_small_blurred_symbol_reads_on_a_grid_tuned_to_its_fixed_modules() {
        let side = 48;
        let truth = grid(1.7, 0.2, [12., 8.]);
        let gray = render(&truth, side);
        // The finder estimate: a third of a module off and 4% too large.
        let start = grid(1.77, 0.23, [12.6, 8.5]);
        let n = 15;
        let word = (0..15).fold(0, |word, i| {
            let (x, y) = crate::micro_qr::format_position(i);
            (word << 1) | u16::from(M3_M_ABC[y].as_bytes()[x] == b'#')
        });
        let (symbol, mask, _) = crate::micro_qr::read_format(word).unwrap();
        let at = |t: &[f32; 8], x: usize, y: usize| {
            let p = super::super::map(t, usize_f32(x) + 0.5, usize_f32(y) + 0.5);
            gray[crate::numeric::f32_usize(p[1]) * side + crate::numeric::f32_usize(p[0])] < 142
        };
        let hard: Vec<bool> = (0..n * n).map(|i| at(&start, i % n, i / n)).collect();
        assert!(crate::micro_qr::decode_matrix(&hard, n, symbol, mask).is_none());
        let (read, _) = super::decode(&gray, (side, side), &start, symbol, mask).unwrap();
        assert_eq!(read.text, "abc");
    }
}
