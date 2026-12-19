//! Gray refinement of small Micro QR grids. At two pixels a module and less, a
//! frame-wide threshold merges neighboring modules and an orientation that the
//! finder, format and timing modules support still samples a wrong grid. The gray
//! values of the fixed modules (finder, separator, timing) still separate: the
//! grid is tuned to maximize that separation and the other modules are classified
//! against the level it learns.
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
