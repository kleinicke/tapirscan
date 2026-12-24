//! Bounded rMQR finder search with format-first rejection and timing refinement.
use super::{map, outer};
use crate::Format;
use crate::multiformat::module_fit::rectangle;
use crate::multiformat::numeric::{f32_usize, usize_f32 as f};
use crate::multiformat::{Detection, binarization, qr, regions, rmqr, rmqr_tables as tables};

type Transform = [f32; 8];

/// Frames in a row that are refined and do not read.
const MAX_ATTEMPTS: usize = 48;

/// A module that all symbols of a format have alike: its center and how much it counts, below
/// zero if it is dark.
type Known = ([f32; 2], i32);

/// The known modules of the symbols of format `info` that a frame is judged by: the timing
/// tracks by column, see [`timing`], the pattern in the corner opposite the finder, the finder
/// and both format copies.
fn known(info: usize) -> Vec<Known> {
    let (width, height) = (tables::WIDTH[info % 32], tables::HEIGHT[info % 32]);
    let square = |from: [usize; 2], side: usize| {
        (0..side * side).map(move |i| [from[0] + i % side, from[1] + i / side])
    };
    let timing = (12..width - 8).flat_map(|x| [[x, 0], [x, height - 1]]);
    let corner = square([width - 5, height - 5], 5);
    let weighted = timing.map(|at| (at, 1)).chain(corner.map(|at| (at, 2)));
    let fixed = weighted.chain(square([0, 0], 7).map(|at| (at, 1)));
    let signed = |weight: i32, dark: bool| if dark { -weight } else { weight };
    let mut known: Vec<Known> = fixed
        .map(|([x, y], weight)| {
            let dark = rmqr::shared(width, height, x, y) == Some(true);
            (center(x, y), signed(weight, dark))
        })
        .collect();
    // The right copy pins the far end, where the timing repeats every two modules.
    for (right, words) in [
        (false, tables::FORMAT_INFO_LEFT),
        (true, tables::FORMAT_INFO_RIGHT),
    ] {
        known.extend((0..18).map(|bit| {
            let (x, y) = rmqr::format_position(bit, width, height, right);
            (center(x, y), signed(2, words[info] >> bit & 1 == 1))
        }));
    }
    known
}
/// How many of the [`known`] modules of a symbol `width` modules wide are on the timing tracks
/// between the finder and the corner pattern.
fn timing(width: usize) -> usize {
    2 * (width - 20)
}
/// The center of the module in column `x` and row `y`.
fn center(x: usize, y: usize) -> [f32; 2] {
    [f(x) + 0.5, f(y) + 0.5]
}
/// The pixel at a place in modules under `t`, or `None` outside the image.
fn pixel(size: [usize; 2], t: &Transform, [x, y]: [f32; 2]) -> Option<usize> {
    let p = map(t, x, y);
    if p[0] < 0. || p[1] < 0. || p[0] >= f(size[0]) || p[1] >= f(size[1]) {
        return None;
    }
    Some(f32_usize(p[1]) * size[0] + f32_usize(p[0]))
}
fn transform(frame: [f32; 6], scale: f32, angle: f32) -> Transform {
    let (sin, cos) = angle.sin_cos();
    let [row_x, row_y, cx, column_x, column_y, cy] =
        [frame[0], frame[1], frame[4], frame[2], frame[3], frame[5]];
    let (u, v) = (
        [
            scale * (row_x * cos - row_y * sin),
            scale * (row_x * sin + row_y * cos),
        ],
        [
            scale * (column_x * cos - column_y * sin),
            scale * (column_x * sin + column_y * cos),
        ],
    );
    [
        u[0],
        v[0],
        cx - 3.5 * (u[0] + v[0]),
        u[1],
        v[1],
        cy - 3.5 * (u[1] + v[1]),
        0.,
        0.,
    ]
}
fn header(image: &[bool], size: [usize; 2], t: &Transform) -> Option<usize> {
    let mut word = 0u32;
    for bit in 0..18 {
        let (x, y) = rmqr::left_format_position(bit);
        word |= u32::from(image[pixel(size, t, center(x, y))?]) << bit;
    }
    let codes = tables::FORMAT_INFO_LEFT.iter();
    let (format, errors) = qr::nearest(codes.map(|code| (word ^ code).count_ones()))?;
    (errors <= 1).then_some(format)
}
/// Timing modules next to the finder by which a candidate frame is judged: a frame taken
/// from the finder alone drifts by several modules over the far columns of a wide symbol
/// until `refine` fits it.
const CANDIDATE_MODULES: usize = 8;
/// How many of these a candidate may miss.
const CANDIDATE_ERRORS: usize = 2;

/// The weight of the `known` modules sampled wrong under `t`.
fn errors(image: &[bool], size: [usize; 2], t: &Transform, known: &[Known]) -> usize {
    let wrong =
        |&(at, weight): &Known| pixel(size, t, at).is_none_or(|pixel| image[pixel] != (weight < 0));
    let weight = |&(_, weight): &Known| weight.unsigned_abs() as usize;
    known.iter().filter(|known| wrong(known)).map(weight).sum()
}

fn refine(image: &[bool], size: [usize; 2], initial: Transform, known: &[Known]) -> Transform {
    let mut best = initial;
    for (pitch, turn, steps) in [(0.02, 0.015, 3i16), (0.004, 0.003, 2)] {
        let center = map(&best, 3.5, 3.5);
        let mut winner = (errors(image, size, &best, known), best);
        for a in -steps..=steps {
            for b in -steps..=steps {
                let (sin, cos) = (f32::from(b) * turn).sin_cos();
                let scale = 1. + f32::from(a) * pitch;
                let u = [
                    scale * (best[0] * cos - best[3] * sin),
                    scale * (best[0] * sin + best[3] * cos),
                ];
                let mut trial = best;
                trial[0] = u[0];
                trial[3] = u[1];
                trial[2] = center[0] - 3.5 * (trial[0] + trial[1]);
                trial[5] = center[1] - 3.5 * (trial[3] + trial[4]);
                let error = errors(image, size, &trial, known);
                if error < winner.0 {
                    winner = (error, trial);
                }
            }
        }
        best = winner.1;
    }
    for step in [-3i16, -2, -1, 0, 1, 2, 3] {
        let center = map(&best, 3.5, 3.5);
        let mut trial = best;
        let scale = 1. + f32::from(step) * 0.015;
        trial[1] *= scale;
        trial[4] *= scale;
        trial[2] = center[0] - 3.5 * (trial[0] + trial[1]);
        trial[5] = center[1] - 3.5 * (trial[3] + trial[4]);
        if errors(image, size, &trial, known) < errors(image, size, &best, known) {
            best = trial;
        }
    }
    best
}
/// Contrast of the `known` modules under `t`: gray of the light ones minus the dark ones;
/// `None` outside the image.
fn contrast(gray: &[u8], size: [usize; 2], t: &Transform, known: &[Known]) -> Option<i32> {
    let mut sum = 0;
    for &(at, weight) in known {
        sum += weight * i32::from(gray[pixel(size, t, at)?]);
    }
    Some(sum)
}
type Corners = [[f32; 2]; 4];
/// Climb the contrast of the known modules by moving single corners, then the left
/// and right edges as a whole, in steps from two modules down to a quarter.
fn descend(
    gray: &[u8],
    size: [usize; 2],
    known: &[Known],
    grid: Corners,
    start: Corners,
    pitch: f32,
) -> Option<(i32, Transform)> {
    let mut corners = start;
    let t = super::homography(grid, corners)?;
    let mut best = (contrast(gray, size, &t, known)?, t);
    for step in [2., 1., 0.5, 0.25] {
        loop {
            let mut improved = false;
            for moved in [&[0][..], &[1], &[2], &[3], &[0, 3], &[1, 2]] {
                for delta in [[step, 0.], [-step, 0.], [0., step], [0., -step]] {
                    let mut trial = corners;
                    for &corner in moved {
                        trial[corner][0] += delta[0] * pitch;
                        trial[corner][1] += delta[1] * pitch;
                    }
                    let Some(h) = super::homography(grid, trial) else {
                        continue;
                    };
                    let Some(value) = contrast(gray, size, &h, known) else {
                        continue;
                    };
                    if value > best.0 {
                        best = (value, h);
                        corners = trial;
                        improved = true;
                    }
                }
            }
            if !improved {
                break;
            }
        }
    }
    Some(best)
}

/// The corners of a symbol of `modules` columns and rows, in modules.
fn outline(modules: [usize; 2]) -> Corners {
    rectangle([0., 0., f(modules[0]), f(modules[1])])
}

/// Fit a homography to a wide symbol in perspective, which drifts from any affine
/// grid towards its far end. The timing repeats every two modules, so the descent
/// starts from the far edge shifted by up to three modules along the symbol.
fn corner_refine(
    gray: &[u8],
    size: [usize; 2],
    t: &Transform,
    modules: [usize; 2],
    known: &[Known],
) -> Option<Transform> {
    let grid = outline(modules);
    let corners = grid.map(|[x, y]| map(t, x, y));
    let pitch = t[0].hypot(t[3]).max(1.);
    let along = |a: [f32; 2], b: [f32; 2]| [0, 1].map(|axis| (b[axis] - a[axis]) / f(modules[0]));
    let (top, bottom) = (along(corners[0], corners[1]), along(corners[3], corners[2]));
    (-3i16..=3)
        .filter_map(|shift| {
            let k = f32::from(shift);
            let mut start = corners;
            start[1] = [start[1][0] + k * top[0], start[1][1] + k * top[1]];
            start[2] = [start[2][0] + k * bottom[0], start[2][1] + k * bottom[1]];
            descend(gray, size, known, grid, start, pitch)
        })
        .max_by_key(|best| best.0)
        .map(|best| best.1)
}
/// The modules under `t` as `is_dark` tells them by column and pixel, or `None` if any falls
/// outside the image.
fn sample(
    size: [usize; 2],
    t: &Transform,
    [width, height]: [usize; 2],
    is_dark: impl Fn(usize, usize) -> bool,
) -> Option<Vec<bool>> {
    (0..width * height)
        .map(|i| (i % width, i / width))
        .map(|(x, y)| Some(is_dark(x, pixel(size, t, center(x, y))?)))
        .collect()
}
/// The gray levels halfway between the dark and the light ones of the `timing` modules within
/// eight columns of every column: a fixed binarization can fail along a long symbol where
/// light and shade change.
fn cuts(
    gray: &[u8],
    size: [usize; 2],
    t: &Transform,
    width: usize,
    timing: &[Known],
) -> Option<Vec<f32>> {
    let level = |&(at, weight): &Known| {
        let level = f32::from(gray[pixel(size, t, at)?]);
        Some((at[0], weight < 0, level))
    };
    let levels: Vec<_> = timing.iter().map(level).collect::<Option<_>>()?;
    let cut = |column: usize| {
        // Columns beyond the timing tracks take the nearest window.
        let [x, _] = center(column.clamp(12, width - 9), 0);
        let mean = |dark: bool| {
            let near = levels
                .iter()
                .filter(|e| e.1 == dark && (e.0 - x).abs() <= 8.);
            let (sum, count) = near.fold((0., 0.), |(sum, count), e| (sum + e.2, count + 1.));
            sum / count
        };
        f32::midpoint(mean(true), mean(false))
    };
    Some((0..width).map(cut).collect())
}
/// Find rectangular symbols independently of QR triples; every attempt is bounded.
pub fn detect(
    size: [usize; 2],
    images: &mut binarization::Images<'_>,
    regions: &mut regions::Regions,
) -> (Vec<Detection>, bool) {
    let [w, h] = size;
    let mut results: Vec<Detection> = Vec::new();
    let mut limited = false;
    let gray = images.gray();
    let (mut inverted, mut attempts) = (Vec::new(), 0);
    for mode in 0..4 {
        if images.is_duplicate(mode) {
            continue;
        }
        let found = images.finders(mode);
        let (found, cut) = &*found;
        let image = images.get(mode);
        limited |= cut;
        limited |= found.len() > 64;
        for finder in found.iter().take(64) {
            if results
                .iter()
                .any(|d| regions::inside(&d.polygon, [finder.x, finder.y]))
            {
                continue;
            }
            let mut candidates = Vec::new();
            for (quad, span) in [(finder.quad, 3.), (outer::quad(image, w, h, finder), 7.)] {
                let Some(quad) = quad else {
                    continue;
                };
                for rotation in 0..4 {
                    for mirror in [false, true] {
                        let frame = outer::frame(quad, rotation, mirror, span);
                        for scale in [1., 0.96, 1.04] {
                            for angle in [0., -0.04, 0.04] {
                                let t = transform(frame, scale, angle);
                                if let Some(info) = header(image, size, &t) {
                                    let known = known(info);
                                    let near = &known[..CANDIDATE_MODULES];
                                    let error = errors(image, size, &t, near);
                                    if error <= CANDIDATE_ERRORS {
                                        candidates.push((error, info, known, t));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            candidates.sort_by_key(|c| c.0);
            for (_, info, known, initial) in candidates.into_iter().take(4) {
                if attempts == MAX_ATTEMPTS {
                    return (results, true);
                }
                attempts += 1;
                let modules @ [width, height] =
                    [tables::WIDTH, tables::HEIGHT].map(|n| n[info % 32]);
                let timing = &known[..timing(width)];
                let refined = refine(image, size, initial, &known[..timing.len() + 25]);
                let polygon = |t: &Transform| outline(modules).map(|[x, y]| map(t, x, y));
                if errors(image, size, &refined, timing) * 8 <= timing.len() {
                    regions.add(Format::RmQrCode, polygon(&refined), 0.9, finder.support);
                }
                let decode = |t: &Transform, grid: Option<Vec<bool>>| {
                    let payload = rmqr::decode_matrix(&grid?, width, height)?;
                    let (format, support) = (Format::RmQrCode, finder.support);
                    Some(Detection::from_payload(
                        format,
                        payload,
                        polygon(t),
                        support,
                    ))
                };
                // Binary samples on the finder frame and its affine fit, then gray
                // samples on a perspective fit for wide symbols.
                let binary = [initial, refined]
                    .iter()
                    .find_map(|t| decode(t, sample(size, t, modules, |_, at| image[at])));
                let read = binary.or_else(|| {
                    let gray = binarization::dark_ink(gray, mode, &mut inverted);
                    let t = corner_refine(gray, size, &refined, modules, &known)?;
                    let cuts = cuts(gray, size, &t, width, timing)?;
                    decode(
                        &t,
                        sample(size, &t, modules, |x, at| f32::from(gray[at]) < cuts[x]),
                    )
                });
                if let Some(read) = read {
                    results.push(read);
                    attempts = 0;
                    break;
                }
            }
        }
    }
    (results, limited)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::numeric::f32_u8;
    use crate::multiformat::qr_detect::homography;

    /// "TAPIR" as a symbol of 77 x 7 modules.
    const SYMBOL: [&str; 7] = [
        "11111110101010101010101011101010101010101010101010111010101010101010101010111",
        "10000010000110011001110110100100010110001110100100101000010010000010110000001",
        "10111010000110101010001111111000101101000110110001111011101000100000101011111",
        "10111010001101010111000110111101110100011000010001101000111110001010001010001",
        "10111010100010111100010011101001011101101000011110111010110000010000100110101",
        "10000010011011001001010110110101010000111100001111101111100101111110101010001",
        "11111110101010101010101011101010101010101010101010111010101010101010101011111",
    ];
    /// A module of the images in pixels.
    const MODULE: usize = 3;

    /// How many symbols are found, all of them "TAPIR".
    fn read(gray: &[u8], width: usize) -> usize {
        let size = [width, gray.len() / width];
        let mut images = binarization::Images::new(gray, size[0], size[1]);
        let (reads, _) = detect(size, &mut images, &mut regions::Regions::default());
        assert!(reads.iter().all(|read| read.text == "TAPIR"));
        reads.len()
    }

    /// The symbol seen from the right, so that the edge at the finder is shorter by a twelfth of
    /// the height, in light that falls by `shade` from the left to the right.
    fn photo(shade: f32) -> (Vec<u8>, usize) {
        let modules = [SYMBOL[0].len(), SYMBOL.len()];
        let size = modules.map(|side| (side + 8) * MODULE);
        let mut seen = outline(modules).map(|corner| corner.map(|at| (at + 4.) * f(MODULE)));
        let less = 0.04 * f(modules[1] * MODULE);
        seen[0][1] += less;
        seen[3][1] -= less;
        let t = homography(seen, outline(modules)).unwrap();
        let is_dark = |x: f32, y: f32| {
            let [column, row] = map(&t, x, y);
            column >= 0.
                && row >= 0.
                && SYMBOL
                    .get(f32_usize(row))
                    .is_some_and(|modules| modules.as_bytes().get(f32_usize(column)) == Some(&b'1'))
        };
        let level = |i: usize| {
            let [x, y] = [i % size[0], i / size[0]].map(f);
            let part = |k: usize| f(k) / 4. + 0.125;
            let ink = (0..16).filter(|k| is_dark(x + part(k % 4), y + part(k / 4)));
            let light = 1. - shade * x / f(size[0]);
            f32_u8(light * (220. - 170. * f(ink.count()) / 16.))
        };
        ((0..size[0] * size[1]).map(level).collect(), size[0])
    }

    #[test]
    fn long_symbols_in_perspective_read_in_uneven_light() {
        for shade in [0.4, 0.7] {
            let (gray, width) = photo(shade);
            assert_eq!(read(&gray, width), 1, "shade {shade}");
            let light_on_dark: Vec<u8> = gray.iter().map(|level| 255 - level).collect();
            assert_eq!(read(&light_on_dark, width), 1, "inverted, shade {shade}");
        }
    }

    #[test]
    fn a_sheet_of_more_symbols_than_attempts_reads() {
        const ROWS: usize = 17;
        let quiet = "0".repeat(4);
        let blank = "0".repeat(3 * (SYMBOL[0].len() + 4) + 4);
        let mut rows = vec![blank.clone(); 4];
        for _ in 0..ROWS {
            let three = |row: &&str| quiet.clone() + &[*row; 3].join(&quiet) + &quiet;
            rows.extend(SYMBOL.iter().map(three));
            rows.extend(vec![blank.clone(); 4]);
        }
        let level = |module: u8| if module == b'1' { 50 } else { 220 };
        let line = |row: &String| -> Vec<u8> {
            let wide = row.bytes().flat_map(|module| [level(module); MODULE]);
            wide.collect::<Vec<_>>().repeat(MODULE)
        };
        let gray: Vec<u8> = rows.iter().flat_map(line).collect();
        const { assert!(3 * ROWS > MAX_ATTEMPTS) };
        assert_eq!(read(&gray, blank.len() * MODULE), 3 * ROWS);
    }
}
