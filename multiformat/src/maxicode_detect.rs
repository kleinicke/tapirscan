//! `MaxiCode` circular finder localization and affine hexagonal-grid sampling.

use crate::maxicode_tables::MARKERS;
use crate::{Detection, maxicode, maxicode_tables::GRID};
#[derive(Clone)]
struct Center {
    x: f32,
    y: f32,
    sx: f32,
    sy: f32,
    support: usize,
}
fn pixel(bits: &[bool], w: usize, h: usize, x: f32, y: f32) -> Option<bool> {
    if x < 0. || y < 0. || x >= crate::numeric::usize_f32(w) || y >= crate::numeric::usize_f32(h) {
        None
    } else {
        Some(bits[crate::numeric::f32_usize(y) * w + crate::numeric::f32_usize(x)])
    }
}
fn cross(
    bits: &[bool],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    vertical: bool,
    maximum: usize,
) -> Option<(f32, f32, f32)> {
    let at = if vertical { y } else { x };
    let limit = if vertical { h } else { w };
    let get = |i: usize| {
        crate::count_finder_work(1);
        if vertical {
            bits[i * w + x]
        } else {
            bits[y * w + i]
        }
    };
    if get(at) {
        return None;
    }
    // `maximum` exceeds every hole or ring width an accepted cross can have (see
    // the callers), so longer runs are rejected before following them through a
    // striped or flat image.
    let mut left = at;
    let mut right = at + 1;
    while left > 0 && !get(left - 1) {
        left -= 1;
        if right - left > maximum {
            return None;
        }
    }
    while right < limit && !get(right) {
        right += 1;
        if right - left > maximum {
            return None;
        }
    }
    let center = crate::numeric::usize_f32(left + right) * 0.5;
    let hole = crate::numeric::usize_f32(right - left);
    let mut widths = [0f32; 10];
    for ring in 0..5 {
        let black = ring % 2 == 0;
        // An inner ring longer than `maximum` fails the width check. The outer ring
        // may run into data on one side; there a run cut at `maximum` is still at
        // least 1.5 times any acceptable opposite width, so it is replaced the same.
        let outer = ring == 4;
        let previous = left;
        while left > 0 && get(left - 1) == black {
            left -= 1;
            if previous - left >= maximum {
                if outer {
                    break;
                }
                return None;
            }
        }
        widths[ring * 2] = crate::numeric::usize_f32(previous - left);
        let previous = right;
        while right < limit && get(right) == black {
            right += 1;
            if right - previous >= maximum {
                if outer {
                    break;
                }
                return None;
            }
        }
        widths[ring * 2 + 1] = crate::numeric::usize_f32(right - previous);
    }
    // The outer ring can touch a data hexagon on one side. Its opposite
    // cross-section still measures the ring width without that attachment. Under
    // blur it can touch data on both sides; there the inner dark rings give its width.
    let inner = (widths[0] + widths[1] + widths[4] + widths[5]) / 4.;
    if widths[8].min(widths[9]) > inner * 1.5 {
        widths[8] = inner;
        widths[9] = inner;
    }
    let outer = widths[8].min(widths[9]);
    if widths[8].max(widths[9]) > outer * 1.5 {
        widths[8] = outer;
        widths[9] = outer;
    }
    let pitch = (hole + widths.iter().sum::<f32>()) / 9.;
    if pitch < 1.
        || !(0.6..=3.).contains(&(hole / pitch))
        || widths.iter().any(|v| (*v / pitch - 0.78453).abs() > 0.58)
    {
        return None;
    }
    Some((center, pitch, hole / pitch))
}
/// Walk bound for a cross whose pitch is at most `pitch`: a longer hole or ring
/// is more than three pitches wide and cannot be accepted.
fn walk_limit(pitch: f32) -> usize {
    crate::numeric::f32_usize((pitch * 3.).ceil()) + 1
}
/// How far the rings on both sides of the hole of the row window starting at run
/// `i` differ, in quarter pitches up to 16: concentric rings are mirror-symmetric
/// about the hole, a window of noise runs is not.
fn asymmetry(offsets: &[usize], i: usize, pitch: f32) -> usize {
    let width = |k: usize| offsets[i + k + 1] - offsets[i + k];
    let difference: usize = (1..5).map(|k| width(5 - k).abs_diff(width(5 + k))).sum();
    crate::numeric::f32_usize((crate::numeric::usize_f32(difference) / pitch * 4.).round()).min(16)
}
/// Bullseye checks a frame may spend per image column. Real images, including
/// labels next to text and photos of textured products, need at most about seven;
/// periodic textures (checkerboards, stripes, noise) pass the row test at nearly
/// every run.
const CHECKS_PER_COLUMN: usize = 16;
/// About the number of rows scanned, more than for other finders: a row must cross the small
/// hole of the bullseye.
const SCANNED_ROWS: usize = 700;
/// The center and pitches of the bullseye whose row window has its hole at `[x, y]`,
/// if its vertical and horizontal cross sections and oblique rays show the rings.
fn crossed(
    bits: &[bool],
    w: usize,
    h: usize,
    [x, y]: [usize; 2],
    pitch: f32,
) -> Option<(f32, f32, f32, f32)> {
    // A row through the hole spans at least 0.9 of the bullseye diameter, so the
    // vertical pitch of an accepted (at most 2:1 elliptic) bullseye stays below 3 row
    // pitches, and its hole below 3 of its own pitches.
    let (cy, sy, hy) = cross(bits, w, h, x, y, true, walk_limit(pitch * 3.))?;
    // Accepted horizontal pitches are at most twice the vertical one.
    let row = crate::numeric::f32_usize(cy.floor());
    let (cx, sx, hx) = cross(bits, w, h, x, row, false, walk_limit(sy * 2.))?;
    // Require the three rings also along oblique rays: linear stripes fail here.
    ((0.5..=2.).contains(&(sx / sy))
        && oblique_errors(bits, w, h, [cx, cy], [sx, sy], hx + hy) <= 20)
        .then_some((cx, cy, sx, sy))
}
/// Returns the centers by support and whether the check budget cut any row short.
fn centers_with_rows(
    bits: &[bool],
    w: usize,
    h: usize,
    row_cache: &crate::binarization::RowOffsets,
    mut near: Option<&mut CenterIndex>,
) -> (Vec<Center>, bool) {
    let mut index = CenterIndex::new(w, h);
    let step = crate::finder_budget::step_for(SCANNED_ROWS, w, h);
    let mut offsets = Vec::new();
    let mut windows = Vec::new();
    let mut keys = Vec::new();
    let mut starts = Vec::new();
    let mut plans = crate::finder_budget::Rows::default();
    // Half of the budget is available from the start, for dense rows such as a
    // linear barcode near the top. Each scanned row adds an equal share of the
    // other half and unused checks carry over, so a textured band cannot exhaust
    // the checks of the rows below it. A check costs `charge` units, which keeps
    // the accounting exact in integers. That is one unit per scanned row, except
    // where the frame's area sets the row step (frames more than four times wider
    // than tall): there the checks per column shrink with the share of rows
    // scanned, so wide frames get the checks of a square frame of their area.
    let rows = h.div_ceil(step);
    let charge = h.min(SCANNED_ROWS).max(rows);
    let share = CHECKS_PER_COLUMN / 2 * w;
    let mut available = share * rows;
    let mut limited = false;
    for y in (0..h).step_by(step) {
        available += share;
        let row = &bits[y * w..(y + 1) * w];
        row_cache.copy_or_extract(y, row, &mut offsets);
        let width = |run: usize| crate::numeric::usize_f32(offsets[run + 1] - offsets[run]);
        // A short row skips windows inside periodic textures and checks the
        // windows whose rings end soonest and are most symmetric about the hole.
        let allowed = available / charge;
        let (first_dark, end) = (usize::from(!row[0]), offsets.len().saturating_sub(11));
        let plan = plans.starts(&mut starts, &offsets, first_dark, end, (0, 10), allowed, y);
        let short = plan.is_some();
        limited |= plan == Some(true);
        windows.clear();
        crate::finder_budget::for_each_start(plan, &starts, first_dark, end, |i| {
            // The pitch is at most a ninth of the window, and no ring wider than 1.37 pitches.
            let widest = crate::numeric::usize_f32(offsets[i + 11] - offsets[i]) / 6.5;
            if (1..10).any(|k| k != 5 && width(i + k) > widest) {
                return;
            }
            let mut widths: [f32; 11] = std::array::from_fn(|k| width(i + k));
            let inner = (widths[2] + widths[4] + widths[6] + widths[8]) / 4.;
            if widths[0].min(widths[10]) > inner * 1.5 {
                widths[0] = inner;
                widths[10] = inner;
            }
            let outer = widths[0].min(widths[10]);
            if widths[0].max(widths[10]) > outer * 1.5 {
                widths[0] = outer;
                widths[10] = outer;
            }
            let pitch = widths.iter().sum::<f32>() / 9.;
            if pitch >= 1.
                && (0.6..=3.).contains(&(widths[5] / pitch))
                && (0..11)
                    .filter(|&k| k != 5)
                    .all(|k| (widths[k] / pitch - 0.78453).abs() <= 0.58)
            {
                windows.push((i, pitch));
            }
        });
        if windows.len() > allowed {
            limited = true;
            let phase = crate::finder_budget::phase(y);
            crate::finder_budget::thin(&mut windows, allowed, phase, &mut keys, |&(i, pitch)| {
                crate::finder_budget::around(&offsets, i, i + 10, 8) + asymmetry(&offsets, i, pitch)
            });
        }
        // A short row spends its whole allowance, also what skipped texture windows
        // leave over: banked, it would pay for checking the texture of later rows.
        available -= if short { allowed } else { windows.len() } * charge;
        for &(i, pitch) in &windows {
            let x = usize::midpoint(offsets[i + 5], offsets[i + 6]);
            if let Some((cx, cy, sx, sy)) = crossed(bits, w, h, [x, y], pitch) {
                index.insert(cx, cy, sx, sy);
            } else if let Some(near) = near.as_deref_mut().filter(|_| pitch < SMALL_PITCH) {
                let [px, py] = [x, y].map(crate::numeric::usize_f32);
                near.insert(px, py, pitch * 4., pitch * 4.);
            }
        }
    }
    let mut out = index.centers;
    out.sort_by_key(|c| std::cmp::Reverse(c.support));
    (out, limited)
}
/// Count ring mismatches along 16 oblique rays, stopping once more than 16 are
/// found: callers reject such centers, and periodic textures pass the row and
/// cross tests at almost every position.
fn oblique_errors(
    bits: &[bool],
    w: usize,
    h: usize,
    [cx, cy]: [f32; 2],
    [sx, sy]: [f32; 2],
    holes: f32,
) -> usize {
    let mut errors = 0;
    for angle in 0..16 {
        let a = crate::numeric::f64_f32(f64::from(angle)) * std::f32::consts::TAU / 16.;
        for ring in 0..6 {
            let radius = if ring == 0 {
                0.2
            } else {
                holes * 0.25
                    + (crate::numeric::f64_f32(f64::from(ring)) - 0.5) * (4.5 - holes * 0.25) / 5.
            };
            crate::count_finder_work(1);
            if pixel(
                bits,
                w,
                h,
                cx + sx * a.cos() * radius,
                cy + sy * a.sin() * radius,
            ) != Some(ring % 2 == 1)
            {
                errors += 1;
                if errors > 20 {
                    return errors;
                }
            }
        }
    }
    errors
}
/// Clusters centers exactly like a first-match linear search over insertion order,
/// but only compares centers in the 32-pixel cells within the match radius.
/// Tiled ring textures produce thousands of distinct centers.
struct CenterIndex {
    centers: Vec<Center>,
    cells: Vec<Vec<usize>>,
    columns: usize,
    rows: usize,
}
impl CenterIndex {
    fn new(w: usize, h: usize) -> Self {
        let columns = w.div_ceil(32).max(1);
        let rows = h.div_ceil(32).max(1);
        Self {
            centers: Vec::new(),
            cells: vec![Vec::new(); columns * rows],
            columns,
            rows,
        }
    }
    fn cell(&self, x: f32, y: f32) -> usize {
        let column = (crate::numeric::f32_usize(x.max(0.)) / 32).min(self.columns - 1);
        let row = (crate::numeric::f32_usize(y.max(0.)) / 32).min(self.rows - 1);
        row * self.columns + column
    }
    fn insert(&mut self, cx: f32, cy: f32, sx: f32, sy: f32) {
        let radius = sx.min(sy) * 1.2;
        let first = self.cell(cx - radius, cy - radius);
        let last = self.cell(cx + radius, cy + radius);
        let mut matched: Option<usize> = None;
        for row in first / self.columns..=last / self.columns {
            for column in first % self.columns..=last % self.columns {
                for &index in &self.cells[row * self.columns + column] {
                    if matched.is_some_and(|old| old <= index) {
                        continue;
                    }
                    let (dx, dy) = (self.centers[index].x - cx, self.centers[index].y - cy);
                    // hypot is at least max(|dx|, |dy|): the bound rejects only what
                    // hypot rejects.
                    if dx.abs() < radius && dy.abs() < radius && dx.hypot(dy) < radius {
                        matched = Some(index);
                    }
                }
            }
        }
        let Some(index) = matched else {
            let cell = self.cell(cx, cy);
            self.cells[cell].push(self.centers.len());
            self.centers.push(Center {
                x: cx,
                y: cy,
                sx,
                sy,
                support: 1,
            });
            return;
        };
        let before = self.cell(self.centers[index].x, self.centers[index].y);
        let old = &mut self.centers[index];
        let count = crate::numeric::usize_f32(old.support);
        old.x = (old.x * count + cx) / (count + 1.);
        old.y = (old.y * count + cy) / (count + 1.);
        old.sx = (old.sx * count + sx) / (count + 1.);
        old.sy = (old.sy * count + sy) / (count + 1.);
        old.support += 1;
        let after = self.cell(self.centers[index].x, self.centers[index].y);
        if before != after {
            self.cells[before].retain(|&other| other != index);
            self.cells[after].push(index);
        }
    }
}
fn point(t: &[f32; 6], x: f32, y: f32) -> [f32; 2] {
    [t[0] * x + t[1] * y + t[2], t[3] * x + t[4] * y + t[5]]
}
fn cell(row: usize, col: usize) -> [f32; 2] {
    [
        crate::numeric::usize_f32(col) - 14. + crate::numeric::usize_f32(row % 2) * 0.5,
        (crate::numeric::usize_f32(row) - 16.) * 0.866_025_4,
    ]
}
fn template() -> Vec<(f32, f32, bool)> {
    GRID.iter()
        .enumerate()
        .filter_map(|(i, &v)| {
            let row = i / 30;
            let col = i % 30;
            let [x, y] = cell(row, col);
            (v == 0 && !(row % 2 == 1 && col == 29) && x.hypot(y) > 4.7).then_some((
                x,
                y,
                MARKERS.contains(&(row, col)),
            ))
        })
        .collect()
}
/// Projective terms tried, nearest first, in steps of `PERSPECTIVE_STEP` up to
/// `PERSPECTIVE_STEPS` to each side, when a symbol's primary message reads but its
/// secondary does not: the finder fixes the grid's affine part at the center, but a
/// tilt of 25 degrees already moves the corners about three modules.
const PERSPECTIVE_STEP: f32 = 0.003;
const PERSPECTIVE_STEPS: i16 = 4;
fn perspective_grid() -> impl Iterator<Item = [f32; 2]> {
    let range = -PERSPECTIVE_STEPS..=PERSPECTIVE_STEPS;
    (1..=2 * PERSPECTIVE_STEPS).flat_map(move |ring| {
        let range = range.clone();
        range.clone().flat_map(move |a| {
            range
                .clone()
                .filter(move |b| a.abs() + b.abs() == ring)
                .map(move |b| {
                    [
                        f32::from(a) * PERSPECTIVE_STEP,
                        f32::from(b) * PERSPECTIVE_STEP,
                    ]
                })
        })
    })
}
/// The 30 x 33 module matrix under the affine finder transform, with projective terms
/// `tilt` around the symbol center.
fn sample(bits: &[bool], w: usize, h: usize, transform: &[f32; 6], tilt: [f32; 2]) -> Vec<bool> {
    (0..990)
        .map(|i| {
            let [x, y] = cell(i / 30, i % 30);
            let depth = 1. + tilt[0] * x + tilt[1] * y;
            let [px, py] = point(transform, x / depth, y / depth);
            pixel(bits, w, h, px, py).unwrap_or(false)
        })
        .collect()
}
fn score(bits: &[bool], w: usize, h: usize, t: &[f32; 6], template: &[(f32, f32, bool)]) -> usize {
    let mut errors = 0;
    for &(x, y, expected) in template {
        let [px, py] = point(t, x, y);
        errors += usize::from(pixel(bits, w, h, px, py) != Some(expected));
        if errors > 5 {
            return errors;
        }
    }
    errors
}
/// First step sizes of the corrections [`refine`] tries: a shift in modules, the four
/// linear terms and the two projective terms.
const REFINE_STEPS: [f32; 8] = [0.25, 0.25, 0.01, 0.01, 0.01, 0.01, 0.001, 0.001];
/// The levels of [`refine`]: the radius in modules of the data modules it samples, and
/// the divisor of [`REFINE_STEPS`]. Near the bullseye a small error of scale or rotation
/// moves the samples least, so the shift settles there before the outer modules join;
/// fitted to all modules at once, a center off by a third of a module can lock onto
/// the wrong row.
const REFINE_LEVELS: [(f32, f32); 5] = [
    (8., 1.),
    (8., 2.),
    (f32::INFINITY, 2.),
    (f32::INFINITY, 4.),
    (f32::INFINITY, 8.),
];
/// Spread evaluations a refinement may spend.
const REFINE_EVALUATIONS: usize = 400;
/// The refinement starts of a frame: bullseye center and linear part of the finder
/// transform.
#[derive(Default)]
struct Refinements(Vec<([f32; 2], [f32; 4])>);
impl Refinements {
    /// Whether `finder` is a new start for the bullseye `c`, then recorded: up to four
    /// per bullseye, as refinements from starts a degree or a scale step apart end at
    /// the same optimum.
    fn admit(&mut self, c: &Center, finder: &[f32; 6]) -> bool {
        let linear = [finder[0], finder[1], finder[3], finder[4]];
        let near: Vec<&[f32; 4]> = self
            .0
            .iter()
            .filter(|(center, _)| (center[0] - c.x).hypot(center[1] - c.y) < c.sx * 4.)
            .map(|(_, other)| other)
            .collect();
        if near.len() >= 4
            || near
                .iter()
                .any(|other| other.iter().zip(linear).all(|(a, b)| (a - b).abs() < 0.1))
        {
            return false;
        }
        self.0.push(([c.x, c.y], linear));
        true
    }
}
/// The affine finder transform `finder` after the module-space correction
/// `[dx, dy, xx, xy, yx, yy, gx, gy]`, which maps `(x, y)` to
/// `((1 + xx) x + xy y + dx, yx x + (1 + yy) y + dy)` over `gx x + gy y + 1`, as one
/// projective transform.
fn corrected(finder: &[f32; 6], correction: &[f32; 8]) -> [f32; 8] {
    let [dx, dy, xx, xy, yx, yy, gx, gy] = *correction;
    let row = |u: f32, v: f32, z: f32| {
        [
            u * (1. + xx) + v * yx + z * gx,
            u * xy + v * (1. + yy) + z * gy,
            u * dx + v * dy + z,
        ]
    };
    let [m0, m1, m2] = row(finder[0], finder[1], finder[2]);
    let [m3, m4, m5] = row(finder[3], finder[4], finder[5]);
    [m0, m1, m2, m3, m4, m5, gx, gy]
}
/// Variance of the gray samples at the module centers `cells` under `map`, or `None` off
/// the frame. Samples that hit module centers rather than their edges spread most.
fn spread(gray: &[u8], w: usize, h: usize, map: &[f32; 8], cells: &[[f32; 2]]) -> Option<f64> {
    let (mut count, mut sum, mut squares) = (0f64, 0f64, 0f64);
    for &[u, v] in cells {
        let value = f64::from(crate::gray_sample::bilinear(gray, w, h, map, u, v)?);
        count += 1.;
        sum += value;
        squares += value * value;
    }
    Some(squares / count - (sum / count).powi(2))
}
/// The finder transform `t` corrected to the module centers of a blurred symbol, whose
/// thresholded ring edges place the affine fit off by a fraction of a module: steps
/// of the corrections that raise [`spread`], from coarse to fine.
fn refine(gray: &[u8], w: usize, h: usize, finder: &[f32; 6]) -> Option<[f32; 8]> {
    let mut correction = [0f32; 8];
    let mut evaluations = 0;
    let data = GRID
        .iter()
        .enumerate()
        .filter(|(_, position)| **position != 0);
    let mut cells: Vec<[f32; 2]> = data.map(|(i, _)| cell(i / 30, i % 30)).collect();
    // The modules near the bullseye first.
    cells.sort_by(|a, b| a[0].hypot(a[1]).total_cmp(&b[0].hypot(b[1])));
    for (radius, divisor) in REFINE_LEVELS {
        let cells = &cells[..cells.partition_point(|[u, v]| u.hypot(*v) <= radius)];
        let steps = REFINE_STEPS.map(|step| step / divisor);
        let mut best = spread(gray, w, h, &corrected(finder, &correction), cells)?;
        let mut improved = true;
        while improved && evaluations < REFINE_EVALUATIONS {
            improved = false;
            for (k, step) in steps.iter().enumerate() {
                for sign in [1f32, -1.] {
                    let mut trial = correction;
                    trial[k] += sign * step;
                    evaluations += 1;
                    if let Some(value) = spread(gray, w, h, &corrected(finder, &trial), cells)
                        .filter(|&value| value > best)
                    {
                        (best, correction, improved) = (value, trial, true);
                    }
                }
            }
        }
    }
    Some(corrected(finder, &correction))
}
/// The symbol, `light` on dark or dark on light, read from gray samples under the
/// refinement of `finder`. Symbols of six
/// pixels per module or more are refined on a copy of their region averaged down to
/// three to six pixels per module first: there the sharp module edges leave the spread
/// flat around the module centers, with nothing for the steps to climb.
fn gray_read(
    gray: &[u8],
    w: usize,
    h: usize,
    finder: &[f32; 6],
    light: bool,
) -> Option<crate::qr::Payload> {
    let read = |gray: &[u8], w: usize, h: usize, finder: &[f32; 6]| {
        refine(gray, w, h, finder)
            .and_then(|map| gray_matrix(gray, w, h, &map, light))
            .and_then(|matrix| maxicode::decode_matrix(&matrix))
    };
    let factor = crate::numeric::f32_usize(finder[0].hypot(finder[3]) / 3.);
    if factor >= 2 {
        let (patch, width, height, origin) = averaged_region(gray, w, h, finder, factor)?;
        let scale = crate::numeric::usize_f32(factor);
        let local = [
            finder[0] / scale,
            finder[1] / scale,
            (finder[2] - origin[0]) / scale,
            finder[3] / scale,
            finder[4] / scale,
            (finder[5] - origin[1]) / scale,
        ];
        if let Some(payload) = read(&patch, width, height, &local) {
            return Some(payload);
        }
    }
    read(gray, w, h, finder)
}
/// The region of the symbol under `finder` with a margin of two modules, as means of
/// `factor` by `factor` pixel blocks: the blocks, their columns and rows, and the
/// frame position of the first block's corner.
fn averaged_region(
    gray: &[u8],
    w: usize,
    h: usize,
    finder: &[f32; 6],
    factor: usize,
) -> Option<(Vec<u8>, usize, usize, [f32; 2])> {
    let corners =
        [[-17., -16.], [17., -16.], [17., 16.], [-17., 16.]].map(|[x, y]| point(finder, x, y));
    let bound = |axis: usize, limit: usize| {
        let low = corners
            .iter()
            .map(|c| c[axis])
            .fold(f32::INFINITY, f32::min);
        let high = corners
            .iter()
            .map(|c| c[axis])
            .fold(f32::NEG_INFINITY, f32::max);
        let low = crate::numeric::f32_usize(low.max(0.)).min(limit);
        let high = crate::numeric::f32_usize(high.max(0.).ceil()).min(limit);
        (low, high.saturating_sub(low) / factor)
    };
    let ((left, width), (top, height)) = (bound(0, w), bound(1, h));
    if width < 2 || height < 2 {
        return None;
    }
    let area = u32::try_from(factor * factor).ok()?;
    let mut patch = Vec::with_capacity(width * height);
    for row in 0..height {
        for column in 0..width {
            let (x, y) = (left + column * factor, top + row * factor);
            let sum: u32 = (y..y + factor)
                .flat_map(|y| &gray[y * w + x..y * w + x + factor])
                .map(|&v| u32::from(v))
                .sum();
            patch.push(u8::try_from((sum + area / 2) / area).ok()?);
        }
    }
    let origin = [
        crate::numeric::usize_f32(left),
        crate::numeric::usize_f32(top),
    ];
    Some((patch, width, height, origin))
}
/// The module matrix under the projective `map` from gray samples: a module is set below
/// (`light`: above) the mean of a symbol-wide cut and its six neighbors' mean, as blur
/// pulls a lone module toward its neighbors.
fn gray_matrix(gray: &[u8], w: usize, h: usize, map: &[f32; 8], light: bool) -> Option<Vec<bool>> {
    let samples = (0..990)
        .map(|i| {
            let [u, v] = cell(i / 30, i % 30);
            crate::gray_sample::bilinear(gray, w, h, map, u, v)
        })
        .collect::<Option<Vec<f32>>>()?;
    let mut sorted = samples.clone();
    sorted.sort_by(f32::total_cmp);
    let cut = f32::midpoint(sorted[99], sorted[890]);
    let value = |row: usize, col: Option<usize>| {
        col.filter(|&col| row < 33 && col < 30)
            .map(|col| samples[row * 30 + col])
    };
    Some(
        (0..990usize)
            .map(|i| {
                let (row, col) = (i / 30, i % 30);
                // Rows alternate their half-module offset: the neighbors in the adjacent
                // rows sit at columns (col - 1, col) below an even row, (col, col + 1)
                // below an odd one.
                let (left, right) = if row % 2 == 0 {
                    (col.checked_sub(1), Some(col))
                } else {
                    (Some(col), Some(col + 1))
                };
                let mut neighbors = vec![value(row, col.checked_sub(1)), value(row, Some(col + 1))];
                for adjacent in [row.checked_sub(1), Some(row + 1)].into_iter().flatten() {
                    neighbors.push(value(adjacent, left));
                    neighbors.push(value(adjacent, right));
                }
                let (sum, count) = neighbors
                    .into_iter()
                    .flatten()
                    .fold((0f32, 0f32), |(sum, count), v| (sum + v, count + 1.));
                let local = if count > 0. { sum / count } else { cut };
                (samples[i] < f32::midpoint(cut, local)) != light
            })
            .collect(),
    )
}
/// The bullseye's shape as the symmetric matrix `[a, b, d]` mapping the unit circle onto it,
/// scaled to the center's mean pitch: fitted to the first five ring edges along 32 directions,
/// so a tilt that leans the ellipse off the image axes is followed.
fn ellipse(bits: &[bool], w: usize, h: usize, c: &Center) -> Option<[f32; 3]> {
    let reach = 7. * c.sx.max(c.sy);
    // Normal equations of the conic fit x'Mx = 1 with M = [m0 m1; m1 m2].
    let mut normal = [0f64; 9];
    let mut rhs = [0f64; 3];
    let mut used = 0;
    for k in 0..32u8 {
        let (sin, cos) = (f32::from(k) * std::f32::consts::PI / 16.).sin_cos();
        let mut state = pixel(bits, w, h, c.x, c.y)?;
        if state {
            return None;
        }
        let (mut edges, mut sum, mut radius) = (0, 0., 0.25);
        while edges < 5 && radius < reach {
            let now = pixel(bits, w, h, c.x + radius * cos, c.y + radius * sin)?;
            if now != state {
                state = now;
                edges += 1;
                sum += radius;
            }
            radius += 0.25;
        }
        if edges < 5 {
            continue;
        }
        let (px, py) = (f64::from(sum * cos), f64::from(sum * sin));
        let row = [px * px, 2. * px * py, py * py];
        for (i, &ri) in row.iter().enumerate() {
            for (j, &rj) in row.iter().enumerate() {
                normal[i * 3 + j] += ri * rj;
            }
            rhs[i] += ri;
        }
        used += 1;
    }
    if used < 20 {
        return None;
    }
    let conic = solve3(normal, rhs)?;
    // Eigen-decomposition of the conic [m0 m1; m1 m2]; the shape is its inverse square root.
    let (tr, det) = (
        conic[0] + conic[2],
        conic[0] * conic[2] - conic[1] * conic[1],
    );
    if det <= 0. || tr <= 0. {
        return None;
    }
    let disc = (tr * tr / 4. - det).max(0.).sqrt();
    let (l1, l2) = (tr / 2. + disc, tr / 2. - disc);
    let angle = 0.5 * (2. * conic[1]).atan2(conic[0] - conic[2]);
    let (sin, cos) = angle.sin_cos();
    let (r1, r2) = (1. / l1.sqrt(), 1. / l2.sqrt());
    let norm = f64::from(c.sx * c.sy).sqrt() / (r1 * r2).sqrt();
    let (r1, r2) = (r1 * norm, r2 * norm);
    let shape = [
        r1 * cos * cos + r2 * sin * sin,
        (r1 - r2) * cos * sin,
        r1 * sin * sin + r2 * cos * cos,
    ];
    Some(shape.map(crate::numeric::f64_f32))
}
/// Cramer's rule for the 3 x 3 system `a x = b`.
fn solve3(a: [f64; 9], b: [f64; 3]) -> Option<[f64; 3]> {
    let det = |m: &[f64; 9]| {
        m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6])
            + m[2] * (m[3] * m[7] - m[4] * m[6])
    };
    let d = det(&a);
    if d.abs() < 1e-12 {
        return None;
    }
    let mut out = [0.; 3];
    for (k, o) in out.iter_mut().enumerate() {
        let mut m = a;
        for (i, &bi) in b.iter().enumerate() {
            m[i * 3 + k] = bi;
        }
        *o = det(&m) / d;
    }
    Some(out)
}
/// `MaxiCode` symbols in the frame. From Medium up (scanner `mode` 1 and above), small
/// bullseyes that fail the cross checks are retried on enlarged crops.
pub fn detect(
    w: usize,
    h: usize,
    regions: &mut crate::regions::Regions,
    images: &mut crate::binarization::Images<'_>,
    mode: usize,
) -> (Vec<Detection>, bool) {
    let mut near = (mode > 0).then(|| CenterIndex::new(w, h));
    let (mut results, limited) = detect_with(w, h, regions, images, near.as_mut());
    if let Some(near) = near {
        for window in enlarged_windows(near.centers, &results, w, h) {
            results.extend(enlarged_reads(images.gray(), w, h, window));
        }
    }
    (results, limited)
}
/// Ring pitch in pixels below which a bullseye window that fails the cross checks is
/// retried on an enlarged crop: there the binarized rings are one or two pixels wide.
const SMALL_PITCH: f32 = 3.;
/// Factor by which the crops around small bullseyes are enlarged.
const ENLARGE: usize = 2;
/// Most crops a frame retries enlarged.
const ENLARGED_WINDOWS: usize = 2;
/// Row windows that must fail the cross checks around one point before it is retried.
const ENLARGED_SUPPORT: usize = 8;
/// Crops around the strongest clusters of small bullseye windows that failed the cross
/// checks, away from `results`: each reaches the 15 modules (about 19 ring pitches)
/// that the symbol spans around its bullseye, with a margin.
fn enlarged_windows(
    mut near: Vec<Center>,
    results: &[Detection],
    w: usize,
    h: usize,
) -> Vec<[usize; 4]> {
    near.sort_by_key(|c| std::cmp::Reverse(c.support));
    let mut windows: Vec<[usize; 4]> = Vec::new();
    for c in near
        .into_iter()
        .take_while(|c| c.support >= ENLARGED_SUPPORT)
    {
        let reach = c.sx / 4. * 24.;
        let covered = |[x, y]: [f32; 2]| (x - c.x).abs() < reach && (y - c.y).abs() < reach;
        if windows.len() == ENLARGED_WINDOWS
            || windows.iter().any(|window| {
                covered(
                    [window[0] + window[2], window[1] + window[3]]
                        .map(|v| crate::numeric::usize_f32(v) / 2.),
                )
            })
            || results.iter().any(|d| {
                covered(
                    d.polygon
                        .iter()
                        .fold([0., 0.], |a, p| [a[0] + p[0] / 4., a[1] + p[1] / 4.]),
                )
            })
        {
            continue;
        }
        let low = |v: f32| crate::numeric::f32_usize((v - reach).max(0.));
        let high = |v: f32, limit: usize| crate::numeric::f32_usize(v + reach).min(limit);
        let window = [low(c.x), low(c.y), high(c.x, w), high(c.y, h)];
        if window[2] > window[0] + 8 && window[3] > window[1] + 8 {
            windows.push(window);
        }
    }
    windows
}
/// Reads of the crop `window` of the frame, detected enlarged [`ENLARGE`] times and
/// mapped back to frame coordinates.
fn enlarged_reads(gray: &[u8], w: usize, h: usize, window: [usize; 4]) -> Vec<Detection> {
    let [x0, y0, x1, y1] = window;
    let (large, width, height) =
        crate::resample::enlarge(gray, w, h, [x0, y0, x1 - x0, y1 - y0], ENLARGE);
    let mut regions = crate::regions::Regions::default();
    let mut images = crate::binarization::Images::new(&large, width, height);
    let (mut reads, _) = detect_with(width, height, &mut regions, &mut images, None);
    let scale = crate::numeric::usize_f32(ENLARGE);
    let origin = [x0, y0].map(crate::numeric::usize_f32);
    for read in &mut reads {
        for point in &mut read.polygon {
            *point = [origin[0] + point[0] / scale, origin[1] + point[1] / scale];
        }
    }
    reads
}
/// The corners in the frame of the symbol whose finder lies as `t` maps it.
fn outline(t: &[f32; 6]) -> [[f32; 2]; 4] {
    [
        [-14.5, -14.433_757],
        [15.5, -14.433_757],
        [15.5, 14.433_757],
        [-14.5, 14.433_757],
    ]
    .map(|[x, y]| point(t, x, y))
}
/// [`detect`] without the enlarged retries; records the small bullseye windows that
/// failed the cross checks in `near`.
fn detect_with(
    w: usize,
    h: usize,
    regions: &mut crate::regions::Regions,
    images: &mut crate::binarization::Images<'_>,
    mut near: Option<&mut CenterIndex>,
) -> (Vec<Detection>, bool) {
    let mut results: Vec<Detection> = Vec::new();
    let mut limited = false;
    let template = template();
    let gray = images.gray();
    let mut refined = Refinements::default();
    for mode in 0..4 {
        if images.is_duplicate(mode) {
            continue;
        }
        let (bits, row_cache) = images.get_with_runs(mode);
        let (centers, cut) = centers_with_rows(bits, w, h, row_cache, near.as_deref_mut());
        limited |= cut;
        limited |= centers.len() > 32;
        for c in centers.into_iter().take(32) {
            if results.iter().any(|d| {
                let center = d
                    .polygon
                    .iter()
                    .fold([0., 0.], |a, p| [a[0] + p[0] * 0.25, a[1] + p[1] * 0.25]);
                (center[0] - c.x).hypot(center[1] - c.y) < c.sx * 4.
            }) {
                continue;
            }
            let fitted = ellipse(bits, w, h, &c);
            let axes = [c.sx, 0., c.sy];
            // Shape times rotation gives any affine map of the circular finder. The fit
            // follows tilted symbols; on small ones its noisy ring edges can be a little
            // off, so the axis-aligned shape is tried after it.
            let shapes = fitted.map_or(vec![axes], |fitted| vec![fitted, axes]);
            'shapes: for [sa, sb, sd] in shapes {
                let mut candidates = Vec::new();
                for angle in 0..360 {
                    let a = crate::numeric::f64_f32(f64::from(angle)).to_radians();
                    let (sin, cos) = a.sin_cos();
                    for scale in [0.94, 0.97, 1., 1.03, 1.06] {
                        let t = [
                            (sa * cos + sb * sin) * scale,
                            (sb * cos - sa * sin) * scale,
                            c.x,
                            (sb * cos + sd * sin) * scale,
                            (sd * cos - sb * sin) * scale,
                            c.y,
                        ];
                        let error = score(bits, w, h, &t, &template);
                        if error <= 5 {
                            candidates.push((error, t));
                        }
                    }
                }
                candidates.sort_by_key(|c| c.0);
                limited |= candidates.len() > 32;
                candidates.truncate(32);
                for &(error, t) in candidates.iter().filter(|c| c.0 <= 2) {
                    regions.add(
                        "MaxiCode",
                        outline(&t),
                        1. - crate::numeric::usize_f32(error)
                            / crate::numeric::usize_f32(template.len()),
                        c.support,
                    );
                }
                // Every start as the finder has it before the first one is refined.
                for (refine, &(error, t)) in [false, true]
                    .into_iter()
                    .flat_map(|refine| candidates.iter().map(move |c| (refine, c)))
                {
                    let read = if !refine {
                        maxicode::decode_matrix(&sample(bits, w, h, &t, [0., 0.]))
                    } else if error <= 2 && refined.admit(&c, &t) {
                        gray_read(gray, w, h, &t, mode >= 2).or_else(|| {
                            if !maxicode::primary_corrects(&sample(bits, w, h, &t, [0., 0.])) {
                                return None;
                            }
                            perspective_grid().find_map(|tilt| {
                                maxicode::decode_matrix(&sample(bits, w, h, &t, tilt))
                            })
                        })
                    } else {
                        None
                    };
                    if let Some(read) = read {
                        results.push(Detection::from_payload(
                            "MaxiCode",
                            read,
                            outline(&t),
                            c.support,
                        ));
                        break 'shapes;
                    }
                }
            }
        }
    }
    (results, limited)
}

#[cfg(test)]
mod bounded_work_tests {
    use super::*;
    fn centers(bits: &[bool], w: usize, h: usize) -> (Vec<Center>, bool) {
        let rows = crate::binarization::RowOffsets::new(bits, w, h);
        centers_with_rows(bits, w, h, &rows, None)
    }
    /// Whether a texture pixel is dark.
    type Texture = fn(usize, usize) -> bool;
    fn pattern(w: usize, h: usize, dark: impl Fn(usize, usize) -> bool) -> Vec<bool> {
        (0..w * h).map(|i| dark(i % w, i / w)).collect()
    }
    /// A bullseye of 5-pixel bands (hole, then three dark and two light rings), in
    /// the pitch-normalized proportions the row and cross tests accept.
    fn draw_bullseye(bits: &mut [bool], w: usize, [cx, cy]: [usize; 2]) {
        for y in cy - 30..=cy + 30 {
            for x in cx - 30..=cx + 30 {
                let dx = crate::numeric::usize_f32(x) - crate::numeric::usize_f32(cx);
                let dy = crate::numeric::usize_f32(y) - crate::numeric::usize_f32(cy);
                let band = crate::numeric::f32_usize((dx.hypot(dy) + 2.5) / 5.);
                bits[y * w + x] = band <= 5 && band % 2 == 1;
            }
        }
    }
    #[test]
    fn ellipse_follows_a_bullseye_leaning_off_the_axes() {
        // Bands of 5 pixels, as in `draw_bullseye`, under the shape [1.3 0.4; 0.4 0.9].
        let [xx, xy, yy] = [1.3f32, 0.4, 0.9];
        let det = xx * yy - xy * xy;
        let bits = pattern(200, 200, |x, y| {
            let dx = crate::numeric::usize_f32(x) - 100.;
            let dy = crate::numeric::usize_f32(y) - 100.;
            let (u, v) = ((yy * dx - xy * dy) / det, (xx * dy - xy * dx) / det);
            let band = crate::numeric::f32_usize((u.hypot(v) + 2.5) / 5.);
            band <= 5 && band % 2 == 1
        });
        let pitch = 5. * det.sqrt();
        let center = Center {
            x: 100.,
            y: 100.,
            sx: pitch,
            sy: pitch,
            support: 1,
        };
        let shape = ellipse(&bits, 200, 200, &center).expect("fitted");
        for (got, want) in shape.iter().zip([xx, xy, yy].map(|v| v * 5.)) {
            assert!((got - want).abs() < 0.15, "{shape:?}");
        }
    }
    #[test]
    fn light_symbols_have_the_matrix_of_dark_ones() {
        let (w, h) = (240, 240);
        let modules: Vec<bool> = (0..990).map(|i| i * i % 7 < 3).collect();
        let mut dark = vec![230u8; w * h];
        for (i, _) in modules.iter().enumerate().filter(|(_, set)| **set) {
            let [x, y] = cell(i / 30, i % 30).map(|v| crate::numeric::f32_usize(v * 6. + 120.));
            for row in y - 2..=y + 2 {
                dark[row * w + x - 2..=row * w + x + 2].fill(20);
            }
        }
        let light: Vec<u8> = dark.iter().map(|v| 255 - v).collect();
        let map = [6., 0., 120., 0., 6., 120., 0., 0.];
        for (gray, is_light) in [(&dark, false), (&light, true)] {
            let read = gray_matrix(gray, w, h, &map, is_light);
            assert_eq!(read.as_ref(), Some(&modules));
        }
    }
    #[test]
    fn periodic_textures_spend_bounded_bullseye_work() {
        let (w, h) = (640, 360);
        let mut rings = vec![false; w * h];
        for cy in (31..h - 31).step_by(62) {
            for cx in (31..w - 31).step_by(62) {
                draw_bullseye(&mut rings, w, [cx, cy]);
            }
        }
        for (name, bits) in [
            ("vertical stripes", pattern(w, h, |x, _| x / 2 % 2 == 0)),
            (
                "checkerboard",
                pattern(w, h, |x, y| (x / 2 + y / 2) % 2 == 0),
            ),
            (
                "diagonal stripes",
                pattern(w, h, |x, y| (x + y) / 3 % 2 == 0),
            ),
            ("tiled bullseyes", rings),
        ] {
            crate::take_finder_work();
            let _ = centers(&bits, w, h);
            let work = crate::take_finder_work();
            // Hole walks that follow a column read about 20 million pixels on the
            // stripes; checking every run of the checkerboard about 9 million.
            assert!(work < 8 * w * h, "{name}: {work} pixel reads");
        }
    }
    #[test]
    fn a_textured_band_leaves_checks_for_a_bullseye_below_it() {
        let (w, h) = (640, 360);
        let mut bits = pattern(w, h, |x, y| y < 120 && (x / 2 + y / 2) % 2 == 0);
        draw_bullseye(&mut bits, w, [500, 300]);
        let (centers, limited) = centers(&bits, w, h);
        assert!(limited, "the checkerboard band exhausts the initial checks");
        let found = centers
            .iter()
            .any(|c| (c.x - 500.).abs() < 2. && (c.y - 300.).abs() < 2.);
        assert!(
            found,
            "bullseye below the band among {} centers",
            centers.len()
        );
    }
    #[test]
    fn bullseyes_right_of_and_inside_textures_are_checked() {
        let (w, h) = (640, 360);
        let textures: [(&str, Texture); 3] = [
            ("checkerboard", |x, y| (x / 2 + y / 2) % 2 == 0),
            ("vertical stripes", |x, _| x / 2 % 2 == 0),
            ("diagonal stripes", |x, y| (x + y) / 3 % 2 == 0),
        ];
        for (name, texture) in textures {
            for (place, covered) in [
                ("right of", (|x, _| x < 440) as fn(usize, usize) -> bool),
                ("inside", |_, _| true),
            ] {
                // The bullseye's 61-pixel box sits in a light 81-pixel box.
                let quiet = |x: usize, y: usize| x.abs_diff(500) <= 40 && y.abs_diff(200) <= 40;
                let mut bits = pattern(w, h, |x, y| covered(x, y) && !quiet(x, y) && texture(x, y));
                draw_bullseye(&mut bits, w, [500, 200]);
                let (centers, limited) = centers(&bits, w, h);
                assert!(limited, "{name}, {place}: the texture exhausts the checks");
                assert!(
                    centers
                        .iter()
                        .any(|c| (c.x - 500.).abs() < 2. && (c.y - 200.).abs() < 2.),
                    "{name}, {place}: bullseye among {} centers",
                    centers.len()
                );
            }
        }
    }
    #[test]
    fn indexed_clusters_match_first_match_linear_search() {
        let mut indexed = CenterIndex::new(320, 180);
        let mut expected: Vec<Center> = Vec::new();
        let mut seed = 52_711_u32;
        for _ in 0..5000 {
            let mut random = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                crate::numeric::f64_f32(f64::from(seed))
                    / crate::numeric::f64_f32(f64::from(u32::MAX))
            };
            let (cx, cy) = (random() * 320., random() * 180.);
            let (sx, sy) = (random() * 8. + 1., random() * 8. + 1.);
            indexed.insert(cx, cy, sx, sy);
            if let Some(old) = expected
                .iter_mut()
                .find(|p| (p.x - cx).hypot(p.y - cy) < sx.min(sy) * 1.2)
            {
                let count = crate::numeric::usize_f32(old.support);
                old.x = (old.x * count + cx) / (count + 1.);
                old.y = (old.y * count + cy) / (count + 1.);
                old.sx = (old.sx * count + sx) / (count + 1.);
                old.sy = (old.sy * count + sy) / (count + 1.);
                old.support += 1;
            } else {
                expected.push(Center {
                    x: cx,
                    y: cy,
                    sx,
                    sy,
                    support: 1,
                });
            }
        }
        assert_eq!(indexed.centers.len(), expected.len());
        for (a, b) in indexed.centers.iter().zip(expected) {
            assert_eq!(
                (a.x, a.y, a.sx, a.sy, a.support),
                (b.x, b.y, b.sx, b.sy, b.support)
            );
        }
    }
}
