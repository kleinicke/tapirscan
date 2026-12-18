//! Bounded rMQR finder search with format-first rejection and timing refinement.
use super::{finders_with_rows, map, single};
use crate::{Detection, numeric::usize_f32 as f, rmqr, rmqr_tables as tables};

type Transform = [f32; 8];
fn module(image: &[bool], size: [usize; 2], t: &Transform, x: usize, y: usize) -> Option<bool> {
    let p = map(t, f(x) + 0.5, f(y) + 0.5);
    if p[0] < 0. || p[1] < 0. || p[0] >= f(size[0]) || p[1] >= f(size[1]) {
        return None;
    }
    Some(image[crate::numeric::f32_usize(p[1]) * size[0] + crate::numeric::f32_usize(p[0])])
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
        word |= u32::from(module(image, size, t, x, y)?) << bit;
    }
    let mut best = (usize::MAX, 19);
    for (i, &value) in tables::FORMAT_INFO_LEFT.iter().enumerate() {
        let distance = (word ^ value).count_ones();
        if distance < best.1 {
            best = (i, distance);
        }
    }
    (best.1 <= 1).then_some(best.0)
}
/// Timing columns, from the finder's side, before which a candidate frame is judged: a
/// frame taken from the finder alone drifts by several modules over the far columns
/// of a wide symbol until `refine` fits it, so only the timing next to the finder can
/// reject it.
const CANDIDATE_COLUMNS: usize = 16;

/// Timing modules sampled wrong under `t`, on columns from 12 up to `end`.
fn score_until(
    image: &[bool],
    size: [usize; 2],
    t: &Transform,
    version: usize,
    end: usize,
) -> usize {
    let (w, h) = (tables::WIDTH[version], tables::HEIGHT[version]);
    let mut errors = 0;
    for x in 12..(w - 8).min(end) {
        let expected = timing_dark(w, x);
        for y in [0, h - 1] {
            errors += usize::from(module(image, size, t, x, y) != Some(expected));
        }
    }
    errors
}
fn score(image: &[bool], size: [usize; 2], t: &Transform, version: usize) -> usize {
    score_until(image, size, t, version, usize::MAX)
}
fn alignment_score(image: &[bool], size: [usize; 2], t: &Transform, version: usize) -> usize {
    let mut errors = score(image, size, t, version);
    let (w, h) = (tables::WIDTH[version], tables::HEIGHT[version]);
    for y in 0..5 {
        for x in 0..5 {
            let expected = x == 0 || x == 4 || y == 0 || y == 4 || (x == 2 && y == 2);
            errors +=
                2 * usize::from(module(image, size, t, w - 5 + x, h - 5 + y) != Some(expected));
        }
    }
    errors
}
fn refine(image: &[bool], size: [usize; 2], initial: Transform, version: usize) -> Transform {
    let mut best = initial;
    for (pitch, turn, steps) in [(0.02, 0.015, 3i16), (0.004, 0.003, 2)] {
        let center = map(&best, 3.5, 3.5);
        let mut winner = (alignment_score(image, size, &best, version), best);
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
                let error = alignment_score(image, size, &trial, version);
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
        if alignment_score(image, size, &trial, version)
            < alignment_score(image, size, &best, version)
        {
            best = trial;
        }
    }
    best
}
/// Whether timing module `x` of a symbol `width` modules wide is dark: every other
/// one, and the alignment columns where they cross the timing tracks.
fn timing_dark(width: usize, x: usize) -> bool {
    let group = tables::WIDTH[..5].iter().position(|&v| v == width);
    x.is_multiple_of(2) || group.is_some_and(|g| tables::TABLE_D1[g * 4..g * 4 + 4].contains(&x))
}
/// The gray value of module (`x`, `y`) under `t`, or `None` outside the image.
fn gray_module(gray: &[u8], size: [usize; 2], t: &Transform, x: usize, y: usize) -> Option<u8> {
    let p = map(t, f(x) + 0.5, f(y) + 0.5);
    if p[0] < 0. || p[1] < 0. || p[0] >= f(size[0]) || p[1] >= f(size[1]) {
        return None;
    }
    Some(gray[crate::numeric::f32_usize(p[1]) * size[0] + crate::numeric::f32_usize(p[0])])
}
/// Contrast of the known modules under `t`: gray of the light ones minus the dark ones,
/// on the finder, the timing tracks, the corner alignment pattern and both format
/// copies; `None` outside the image.
fn contrast(gray: &[u8], size: [usize; 2], t: &Transform, info: usize) -> Option<i32> {
    let version = info % 32;
    let (width, height) = (tables::WIDTH[version], tables::HEIGHT[version]);
    let signed = |x: usize, y: usize, dark: bool, weight: i32| {
        let value = weight * i32::from(gray_module(gray, size, t, x, y)?);
        Some(if dark { -value } else { value })
    };
    let mut sum = 0;
    for x in 12..width - 8 {
        for y in [0, height - 1] {
            sum += signed(x, y, timing_dark(width, x), 1)?;
        }
    }
    for y in 0..5 {
        for x in 0..5 {
            let dark = x == 0 || x == 4 || y == 0 || y == 4 || (x == 2 && y == 2);
            sum += signed(width - 5 + x, height - 5 + y, dark, 2)?;
        }
    }
    for y in 0..7 {
        for x in 0..7 {
            let ring = x.min(y).min(6 - x).min(6 - y);
            sum += signed(x, y, ring != 1, 1)?;
        }
    }
    // Both format copies; the right one pins the far end, where the timing repeats
    // every two modules.
    for (right, words) in [
        (false, tables::FORMAT_INFO_LEFT),
        (true, tables::FORMAT_INFO_RIGHT),
    ] {
        for bit in 0..18 {
            let (x, y) = rmqr::format_position(bit, width, height, right);
            sum += signed(x, y, words[info] >> bit & 1 == 1, 2)?;
        }
    }
    Some(sum)
}
type Corners = [[f32; 2]; 4];
/// Climb the contrast of the known modules by moving single corners, then the left
/// and right edges as a whole, in steps from two modules down to a quarter.
fn descend(
    gray: &[u8],
    size: [usize; 2],
    info: usize,
    start: Corners,
    pitch: f32,
) -> Option<(i32, Transform)> {
    let version = info % 32;
    let (cols, rows) = (f(tables::WIDTH[version]), f(tables::HEIGHT[version]));
    let grid = [[0., 0.], [cols, 0.], [cols, rows], [0., rows]];
    let mut corners = start;
    let t = super::homography(grid, corners)?;
    let mut best = (contrast(gray, size, &t, info)?, t);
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
                    let Some(value) = contrast(gray, size, &h, info) else {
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

/// Fit a homography to a wide symbol in perspective, which drifts from any affine
/// grid towards its far end. The timing repeats every two modules, so the descent
/// starts from the far edge shifted by up to three modules along the symbol.
fn corner_refine(gray: &[u8], size: [usize; 2], t: Transform, info: usize) -> Option<Transform> {
    let version = info % 32;
    let (cols, rows) = (f(tables::WIDTH[version]), f(tables::HEIGHT[version]));
    let corners = [[0., 0.], [cols, 0.], [cols, rows], [0., rows]].map(|[x, y]| map(&t, x, y));
    let pitch = t[0].hypot(t[3]).max(1.);
    let along = |a: [f32; 2], b: [f32; 2]| [(b[0] - a[0]) / cols, (b[1] - a[1]) / cols];
    let (top, bottom) = (along(corners[0], corners[1]), along(corners[3], corners[2]));
    (-3i16..=3)
        .filter_map(|shift| {
            let k = f32::from(shift);
            let mut start = corners;
            start[1] = [start[1][0] + k * top[0], start[1][1] + k * top[1]];
            start[2] = [start[2][0] + k * bottom[0], start[2][1] + k * bottom[1]];
            descend(gray, size, info, start, pitch)
        })
        .max_by_key(|best| best.0)
        .map(|best| best.1)
}
/// Modules sampled from `image` under `t`, or `None` if any falls outside.
fn binary_grid(
    image: &[bool],
    size: [usize; 2],
    t: &Transform,
    version: usize,
) -> Option<Vec<bool>> {
    let (width, height) = (tables::WIDTH[version], tables::HEIGHT[version]);
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| module(image, size, t, x, y))
        .collect()
}
/// Modules sampled from `gray` under `t`, each cut halfway between the dark and light
/// timing modules within eight columns: a fixed binarization can fail along a long
/// symbol where light and shade change.
fn gray_grid(gray: &[u8], size: [usize; 2], t: &Transform, version: usize) -> Option<Vec<bool>> {
    let (width, height) = (tables::WIDTH[version], tables::HEIGHT[version]);
    let value = |x, y| gray_module(gray, size, t, x, y).map(f32::from);
    let mut timing = Vec::with_capacity(width - 20);
    for x in 12..width - 8 {
        let mean = f32::midpoint(value(x, 0)?, value(x, height - 1)?);
        timing.push((x, timing_dark(width, x), mean));
    }
    let cuts: Vec<f32> = (0..width)
        .map(|column| {
            // Columns beyond the timing tracks take the nearest window.
            let column = column.clamp(12, width - 9);
            let (mut dark, mut light) = ((0., 0.), (0., 0.));
            for &(_, is_dark, mean) in timing.iter().filter(|e| e.0.abs_diff(column) <= 8) {
                let total = if is_dark { &mut dark } else { &mut light };
                total.0 += mean;
                total.1 += 1.;
            }
            f32::midpoint(dark.0 / dark.1, light.0 / light.1)
        })
        .collect();
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| Some(value(x, y)? < cuts[x]))
        .collect()
}

/// Find rectangular symbols independently of QR triples; every attempt is bounded.
pub fn detect(
    size: [usize; 2],
    images: &mut crate::binarization::Images<'_>,
    regions: &mut crate::regions::Regions,
) -> (Vec<Detection>, bool) {
    let [w, h] = size;
    let mut results: Vec<Detection> = Vec::new();
    let mut attempts = 0;
    let mut limited = false;
    let gray = images.gray();
    for mode in 0..4 {
        if images.is_duplicate(mode) {
            continue;
        }
        let image = images.get(mode);
        let (found, cut) = finders_with_rows(image, w, h, None);
        limited |= cut;
        limited |= found.len() > 64;
        for finder in found.iter().take(64) {
            if results
                .iter()
                .any(|d| super::micro::inside(&d.polygon, finder.x, finder.y))
            {
                continue;
            }
            let mut candidates = Vec::new();
            for (quad, span) in [
                (finder.quad, 3.),
                (single::outer_quad(image, w, h, finder), 7.),
            ] {
                let Some(quad) = quad else {
                    continue;
                };
                for rotation in 0..4 {
                    for mirror in [false, true] {
                        let frame = single::frame(quad, rotation, mirror, span);
                        for scale in [1., 0.96, 1.04] {
                            for angle in [0., -0.04, 0.04] {
                                let t = transform(frame, scale, angle);
                                if let Some(info) = header(image, size, &t) {
                                    let version = info % 32;
                                    let end = (tables::WIDTH[version] - 8).min(CANDIDATE_COLUMNS);
                                    let error = score_until(image, size, &t, version, end);
                                    if error * 3 <= 2 * (end - 12) {
                                        candidates.push((error, info, t));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            candidates.sort_by_key(|c| c.0);
            'candidate: for (_, info, initial) in candidates.into_iter().take(4) {
                let version = info % 32;
                let refined = refine(image, size, initial, version);
                let (cols, rows) = (tables::WIDTH[version], tables::HEIGHT[version]);
                let polygon = [[0., 0.], [f(cols), 0.], [f(cols), f(rows)], [0., f(rows)]]
                    .map(|[x, y]| map(&refined, x, y));
                if score(image, size, &refined, version) * 8 <= 2 * (cols - 20) {
                    regions.add("RMQRCode", polygon, 0.9, finder.support);
                }
                // Binary samples on the finder frame and its affine fit, then gray
                // samples on a perspective fit for wide symbols.
                let binary = [initial, refined].map(|t| (t, binary_grid(image, size, &t, version)));
                let perspective = std::iter::once_with(|| {
                    corner_refine(gray, size, refined, info)
                        .map(|t| (t, gray_grid(gray, size, &t, version)))
                })
                .flatten();
                for (t, grid) in binary.into_iter().chain(perspective) {
                    if attempts >= 128 {
                        return (results, true);
                    }
                    attempts += 1;
                    if let Some(payload) =
                        grid.and_then(|grid| rmqr::decode_matrix(&grid, cols, rows))
                    {
                        let polygon = [[0., 0.], [f(cols), 0.], [f(cols), f(rows)], [0., f(rows)]]
                            .map(|[x, y]| map(&t, x, y));
                        results.push(Detection {
                            format: "RMQRCode".into(),
                            text: payload.text,
                            bytes: Some(payload.bytes),
                            polygon,
                            support: finder.support,
                            error: f(payload.corrected),
                            structured_append: payload.structured_append,
                            reader_initialization: false,
                            linked: false,
                            gs1: payload.gs1,
                            assembled_rows: false,
                            addon: None,
                            codabar_start_stop: None,
                        });
                        break 'candidate;
                    }
                }
            }
        }
    }
    (results, limited)
}
