//! `MaxiCode` circular finder localization and affine hexagonal-grid sampling.

use crate::Format;
use crate::multiformat::blur::System;
use crate::multiformat::clusters::{Clusters, distance};
use crate::multiformat::maxicode_tables::{GRID, MARKERS};
use crate::multiformat::numeric::{f32_usize, usize_f32};
use crate::multiformat::sampling::Gray;
use crate::multiformat::{
    Detection, DetectorMode, binarization, count_finder_work, finder_budget, maxicode, module_fit,
    qr, qr_detect, regions, resample,
};
/// A bullseye: its center, the pitches of its rings along the image axes and the number of rows
/// that found it.
struct Center {
    x: f32,
    y: f32,
    sx: f32,
    sy: f32,
    support: usize,
}
/// A binarized frame.
#[derive(Clone, Copy)]
struct Bits<'a> {
    dark: &'a [bool],
    w: usize,
    h: usize,
}
impl Bits<'_> {
    /// Whether the pixel at `[x, y]` is dark, `None` outside the frame.
    fn at(self, [x, y]: [f32; 2]) -> Option<bool> {
        (x >= 0. && y >= 0. && x < usize_f32(self.w) && y < usize_f32(self.h))
            .then(|| self.dark[f32_usize(y) * self.w + f32_usize(x)])
    }
}
/// The pitch of the rings of a bullseye and the width of its hole in pitches, from the twelve
/// `edges` of the eleven runs across it, or `None` if the runs are no rings.
fn ring_pitch(edges: &[usize]) -> Option<(f32, f32)> {
    let mut widths: [f32; 11] = std::array::from_fn(|k| usize_f32(edges[k + 1] - edges[k]));
    // The outer ring can touch a data hexagon on one side; the other side then gives its
    // width. Under blur it can touch data on both sides; there the inner dark rings do.
    let inner = (widths[2] + widths[4] + widths[6] + widths[8]) / 4.;
    if widths[0].min(widths[10]) > inner * 1.5 {
        (widths[0], widths[10]) = (inner, inner);
    }
    let outer = widths[0].min(widths[10]);
    if widths[0].max(widths[10]) > outer * 1.5 {
        (widths[0], widths[10]) = (outer, outer);
    }
    let pitch = widths.iter().sum::<f32>() / 9.;
    let hole = widths[5] / pitch;
    widths[5] = pitch;
    let rings = widths
        .iter()
        .all(|ring| (ring / pitch - 0.78453).abs() <= 0.58);
    (pitch >= 1. && (0.6..=3.).contains(&hole) && rings).then_some((pitch, hole))
}
/// The center, pitch and hole ([`ring_pitch`]) of the bullseye with `[x, y]` in its hole, along
/// the row or the column there. `maximum` exceeds every hole or ring that the caller accepts:
/// longer runs aren't followed through a striped or flat image.
fn cross(
    image: Bits<'_>,
    [x, y]: [usize; 2],
    vertical: bool,
    maximum: usize,
) -> Option<(f32, f32, f32)> {
    let (at, limit) = if vertical { (y, image.h) } else { (x, image.w) };
    let dark = |i: usize| {
        count_finder_work(1);
        image.dark[if vertical {
            i * image.w + x
        } else {
            y * image.w + i
        }]
    };
    if dark(at) {
        return None;
    }
    let mut edges = [at; 12];
    for ring in 0..6 {
        let black = ring % 2 == 1;
        let (left, right) = (edges[6 - ring], edges[5 + ring]);
        let before = (0..left).rev().take(maximum);
        let before = before.take_while(|&i| dark(i) == black).count();
        let after = (right..limit).take(maximum);
        let after = after.take_while(|&i| dark(i) == black).count();
        // The outer ring may run on into data.
        if ring < 5 && before.max(after) == maximum {
            return None;
        }
        edges[5 - ring] = left - before;
        edges[6 + ring] = right + after;
    }
    let (pitch, hole) = ring_pitch(&edges)?;
    Some((usize_f32(edges[5] + edges[6]) * 0.5, pitch, hole))
}
/// Walk bound for a cross whose pitch is at most `pitch`: a longer hole or ring
/// is more than three pitches wide and cannot be accepted.
fn walk_limit(pitch: f32) -> usize {
    f32_usize((pitch * 3.).ceil()) + 1
}
/// The largest [`asymmetry`] of a row through a bullseye.
const MAX_ASYMMETRY: usize = 8;
/// How far the rings on both sides of the hole of the row window starting at run
/// `i` differ, in quarter pitches up to 16: concentric rings are mirror-symmetric
/// about the hole, a window of noise runs is not.
fn asymmetry(offsets: &[usize], i: usize, pitch: f32) -> usize {
    let width = |k: usize| offsets[i + k + 1] - offsets[i + k];
    let difference: usize = (1..5).map(|k| width(5 - k).abs_diff(width(5 + k))).sum();
    f32_usize((usize_f32(difference) / pitch * 4.).round()).min(16)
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
fn crossed(image: Bits<'_>, [x, y]: [usize; 2], pitch: f32) -> Option<[f32; 4]> {
    // A row through the hole spans at least 0.9 of the bullseye diameter, so the
    // vertical pitch of an accepted (at most 2:1 elliptic) bullseye stays below 3 row
    // pitches, and its hole below 3 of its own pitches.
    let (cy, sy, tall) = cross(image, [x, y], true, walk_limit(pitch * 3.))?;
    // Accepted horizontal pitches are at most twice the vertical one.
    let (cx, sx, wide) = cross(image, [x, f32_usize(cy)], false, walk_limit(sy * 2.))?;
    let center = [cx, cy, sx, sy];
    ((0.5..=2.).contains(&(sx / sy)) && ringed(image, center, (wide + tall) / 4.)).then_some(center)
}
/// The pitch of the bullseye that the eleven runs from run `i` on cross, if they can.
fn row_pitch(offsets: &[usize], i: usize) -> Option<f32> {
    let edges = &offsets[i..i + 12];
    // The pitch is at most a ninth of the window, and no ring wider than 1.37 pitches.
    let widest = usize_f32(edges[11] - edges[0]) / 6.5;
    if (1..10).any(|k| k != 5 && usize_f32(edges[k + 1] - edges[k]) > widest) {
        return None;
    }
    let (pitch, _) = ring_pitch(edges)?;
    (asymmetry(offsets, i, pitch) <= MAX_ASYMMETRY).then_some(pitch)
}
/// Returns the centers by support and whether the check budget cut any row short. Adds the
/// places of small bullseyes that only a row shows to `near`.
fn centers_with_rows(
    image: Bits<'_>,
    row_cache: &binarization::RowOffsets,
    near: &mut Clusters<3>,
) -> (Vec<Center>, bool) {
    let Bits { dark, w, h } = image;
    let mut found = Clusters::new(w, h);
    let step = finder_budget::step_for(SCANNED_ROWS, w, h);
    // A check costs one unit per scanned row, which keeps the accounting exact in integers,
    // except where the frame's area sets the row step (frames more than four times wider
    // than tall): there the checks per column shrink with the share of rows scanned, so
    // wide frames get the checks of a square frame of their area.
    let rows = h.div_ceil(step);
    let share = CHECKS_PER_COLUMN / 2 * w;
    let mut windows = finder_budget::Windows {
        available: share * rows,
        share,
        charge: h.min(SCANNED_ROWS).max(rows),
        follow: 10,
        span: (0, 10),
        ..Default::default()
    };
    for y in (0..h).step_by(step) {
        // Check the windows whose rings end soonest and are most symmetric about the hole.
        windows.scan(
            y,
            &dark[y * w..(y + 1) * w],
            row_cache,
            row_pitch,
            |offsets, i, pitch| {
                finder_budget::around(offsets, i, i + 10, 8) + asymmetry(offsets, i, pitch)
            },
        );
        let offsets = &windows.offsets;
        for &(i, pitch) in &windows.passed {
            let x = usize::midpoint(offsets[i + 5], offsets[i + 6]);
            if let Some(center) = crossed(image, [x, y], pitch) {
                let radius = center[2].min(center[3]) * 1.2;
                found.insert(center, radius, |old| distance(old, &center) < radius);
            } else if pitch < SMALL_PITCH {
                let place = [usize_f32(x), usize_f32(y), pitch];
                let radius = pitch * 4.8;
                near.insert(place, radius, |old| distance(old, &place) < radius);
            }
        }
    }
    let center = |([x, y, sx, sy], support): ([f32; 4], usize)| Center {
        x,
        y,
        sx,
        sy,
        support,
    };
    let mut centers: Vec<Center> = found.means.into_iter().map(center).collect();
    centers.sort_by_key(|c| std::cmp::Reverse(c.support));
    (centers, windows.limited)
}
/// Whether the rings of the `[x, y, x pitch, y pitch]` bullseye with a hole of radius `hole`
/// show along 16 rays too, with at most 20 wrong samples: stripes and other periodic textures
/// pass the row and cross tests at almost every position.
fn ringed(image: Bits<'_>, [cx, cy, sx, sy]: [f32; 4], hole: f32) -> bool {
    let mut errors = 0;
    (0..96u8).all(|sample| {
        let (sin, cos) = (f32::from(sample / 6) * std::f32::consts::TAU / 16.).sin_cos();
        let ring = sample % 6;
        let radius = if ring == 0 {
            0.2
        } else {
            hole + (f32::from(ring) - 0.5) * (4.5 - hole) / 5.
        };
        count_finder_work(1);
        let dark = image.at([cx + sx * cos * radius, cy + sy * sin * radius]);
        errors += usize::from(dark != Some(ring % 2 == 1));
        errors <= 20
    })
}
/// Where the affine transform `t` puts the module coordinates `[x, y]`.
fn point(t: &[f32; 6], [x, y]: [f32; 2]) -> [f32; 2] {
    [t[0] * x + t[1] * y + t[2], t[3] * x + t[4] * y + t[5]]
}
/// The center of module `i` in modules from the bullseye. Odd rows lie half a module to the
/// right.
fn cell(i: usize) -> [f32; 2] {
    let (row, col) = (i / 30, i % 30);
    [
        usize_f32(col) - 14. + usize_f32(row % 2) * 0.5,
        (usize_f32(row) - 16.) * 0.866_025_4,
    ]
}
/// The modules around the bullseye that hold no data, and whether each is dark.
fn template() -> Vec<([f32; 2], bool)> {
    let fixed = GRID
        .iter()
        .enumerate()
        .filter(|(_, position)| **position == 0);
    fixed
        .map(|(i, _)| (cell(i), i / 30, i % 30))
        // Odd rows have no last module.
        .filter(|&([x, y], row, col)| !(row % 2 == 1 && col == 29) && x.hypot(y) > 4.7)
        .map(|(place, row, col)| (place, MARKERS.contains(&(row, col))))
        .collect()
}
/// The 30 x 33 module matrix under the finder transform `t`.
fn sample(image: Bits<'_>, t: &[f32; 6]) -> Vec<bool> {
    (0..990)
        .map(|i| image.at(point(t, cell(i))) == Some(true))
        .collect()
}
/// The number of modules of the `template` that `t` misses, or `None` above five.
fn score(image: Bits<'_>, t: &[f32; 6], template: &[([f32; 2], bool)]) -> Option<usize> {
    let mut errors = 0;
    let fits = template.iter().all(|&(place, dark)| {
        errors += usize::from(image.at(point(t, place)) != Some(dark));
        errors <= 5
    });
    fits.then_some(errors)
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
/// Pixels per module from which [`refine`] samples two places of each module, and those in modules.
const LARGE_PITCH: f32 = 6.;
const LARGE_SPOT: [[f32; 2]; 2] = [[-0.15; 2], [0.15; 2]];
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
/// Variance of the gray samples at the module centers `cells` under `map`, each the mean of a
/// `spot` around it, or `None` off the frame. Samples that hit module centers rather than their
/// edges spread most.
fn spread(image: Gray<'_>, map: &[f32; 8], cells: &[[f32; 2]], spot: &[[f32; 2]]) -> Option<f64> {
    let (mut count, mut sum, mut squares) = (0f64, 0f64, 0f64);
    let share = 1. / usize_f32(spot.len());
    for &[u, v] in cells {
        let mut value = 0.;
        for [x, y] in spot {
            value += image.projected(map, u + x, v + y)?;
        }
        let value = f64::from(value * share);
        count += 1.;
        sum += value;
        squares += value * value;
    }
    Some(squares / count - (sum / count).powi(2))
}
/// The finder transform `t` corrected to the module centers of a blurred symbol, whose
/// thresholded ring edges place the affine fit off by a fraction of a module: steps
/// of the corrections that raise [`spread`], from coarse to fine. The inside of large sharp modules
/// is flat: one sample there does not tell which way the edges are nearer.
fn refine(image: Gray<'_>, finder: &[f32; 6]) -> Option<[f32; 8]> {
    let mut correction = [0f32; 8];
    let mut evaluations = 0;
    let data = GRID
        .iter()
        .enumerate()
        .filter(|(_, position)| **position != 0);
    let mut cells: Vec<[f32; 2]> = data.map(|(i, _)| cell(i)).collect();
    // The modules near the bullseye first.
    cells.sort_by(|a, b| a[0].hypot(a[1]).total_cmp(&b[0].hypot(b[1])));
    let is_large = finder[0].hypot(finder[3]) >= LARGE_PITCH;
    let spot = if is_large {
        &LARGE_SPOT[..]
    } else {
        &[[0.; 2]]
    };
    for (radius, divisor) in REFINE_LEVELS {
        let cells = &cells[..cells.partition_point(|[u, v]| u.hypot(*v) <= radius)];
        let steps = REFINE_STEPS.map(|step| step / divisor);
        let mut best = spread(image, &corrected(finder, &correction), cells, spot)?;
        let mut improved = true;
        while improved && evaluations < REFINE_EVALUATIONS {
            improved = false;
            for (k, step) in steps.iter().enumerate() {
                for sign in [1f32, -1.] {
                    let mut trial = correction;
                    trial[k] += sign * step;
                    evaluations += 1;
                    if let Some(value) = spread(image, &corrected(finder, &trial), cells, spot)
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
/// The symbol, `light` on dark or dark on light, read from gray samples under the refinement of
/// `finder`.
fn gray_read(image: Gray<'_>, finder: &[f32; 6], light: bool) -> Option<qr::Payload> {
    let map = refine(image, finder)?;
    maxicode::decode_matrix(&gray_matrix(image, &map, light)?)
}
/// The module matrix under the projective `map` from gray samples: a module is set below
/// (`light`: above) the mean of a symbol-wide cut and its six neighbors' mean, as blur
/// pulls a lone module toward its neighbors.
fn gray_matrix(image: Gray<'_>, map: &[f32; 8], light: bool) -> Option<Vec<bool>> {
    let samples = (0..990)
        .map(|i| {
            let [u, v] = cell(i);
            image.projected(map, u, v)
        })
        .collect::<Option<Vec<f32>>>()?;
    let mut sorted = samples.clone();
    sorted.sort_by(f32::total_cmp);
    let cut = f32::midpoint(sorted[99], sorted[890]);
    let set = (0..990usize).map(|i| {
        let (row, col) = (i / 30, i % 30);
        // The neighbors in the rows above and below, which lie half a module off.
        let right = col + row % 2;
        let left = right.wrapping_sub(1);
        let (above, below) = (row.wrapping_sub(1), row + 1);
        let (sum, count) = [
            (row, col.wrapping_sub(1)),
            (row, col + 1),
            (above, left),
            (above, right),
            (below, left),
            (below, right),
        ]
        .into_iter()
        .filter(|&(row, col)| row < 33 && col < 30)
        .fold((0f32, 0f32), |(sum, count), (row, col)| {
            (sum + samples[row * 30 + col], count + 1.)
        });
        (samples[i] < f32::midpoint(cut, sum / count)) != light
    });
    Some(set.collect())
}
/// The largest [`scatter`] of a bullseye: that of runs that are no rings is about 0.5.
const SCATTER: f32 = 0.33;
/// The bullseye's shape as the symmetric matrix `[a, b, d]` mapping the unit circle onto it,
/// scaled to the center's mean pitch: fitted to the first five ring edges along 32 directions,
/// so a tilt that leans the ellipse off the image axes is followed. `None` if they are no rings.
fn ellipse(image: Bits<'_>, c: &Center) -> Option<[f32; 3]> {
    if image.at([c.x, c.y])? {
        return None;
    }
    let reach = 7. * c.sx.max(c.sy);
    let pitch = (c.sx * c.sy).sqrt();
    // The conic fit x'Mx = 1 with M = [m0 m1; m1 m2] to the mean edge of each ray, in pitches.
    let mut system = System::<3>::EMPTY;
    let mut rays: Vec<([f32; 2], [f32; 5])> = Vec::new();
    for k in 0..32u8 {
        let (sin, cos) = (f32::from(k) * std::f32::consts::PI / 16.).sin_cos();
        let (mut count, mut edges, mut radius) = (0, [0.; 5], 0.25);
        while count < 5 && radius < reach {
            // The rings alternate from the light hole on.
            if image.at([c.x + radius * cos, c.y + radius * sin])? == (count % 2 == 0) {
                edges[count] = radius;
                count += 1;
            }
            radius += 0.25;
        }
        if count == 5 {
            let mean = edges.iter().sum::<f32>() / (5. * pitch);
            let (x, y) = (mean * cos, mean * sin);
            system.add(&[x * x, 2. * x * y, y * y], 1.);
            rays.push(([cos, sin], edges));
        }
    }
    if rays.len() < 20 {
        return None;
    }
    let [m0, m1, m2] = system.solve(0., 0.)?;
    let det = m0 * m2 - m1 * m1;
    if det <= 0. || m0 <= 0. {
        return None;
    }
    // The inverse square root of M, scaled to the determinant sx sy.
    let root = det.sqrt();
    let scale = pitch / (root * (m0 + m2 + 2. * root)).sqrt();
    let shape = [m2 + root, -m1, m0 + root].map(|value| value * scale);
    (scatter(rays, shape) <= SCATTER).then_some(shape)
}
/// How far the ring edges on `rays`, each a direction and its edges, scatter around the
/// ellipses of `shape`, in modules.
fn scatter(mut rays: Vec<([f32; 2], [f32; 5])>, [a, b, d]: [f32; 3]) -> f32 {
    // Seen without the tilt, a ring lies at the same distance on all rays.
    for ([x, y], edges) in &mut rays {
        let long = (d * *x - b * *y).hypot(a * *y - b * *x) / (a * d - b * b);
        *edges = edges.map(|edge| edge * long);
    }
    let count = usize_f32(rays.len());
    let ring = |ring: usize| {
        let edges = || rays.iter().map(|(_, edges)| edges[ring]);
        let mean = edges().sum::<f32>() / count;
        (edges().map(|edge| (edge - mean).powi(2)).sum::<f32>() / count).sqrt()
    };
    (0..5).map(ring).sum::<f32>() / 5.
}
/// The corners in the frame of the symbol whose finder lies as `t` maps it.
fn outline(t: &[f32; 6]) -> [[f32; 2]; 4] {
    module_fit::rectangle([-14.5, -14.433_757, 15.5, 14.433_757]).map(|corner| point(t, corner))
}
/// Ring pitch in pixels below which a bullseye that only a row shows is looked for again on an
/// enlarged crop: its rings are one or two pixels wide.
const SMALL_PITCH: f32 = 3.;
/// Most crops of a frame that are enlarged.
const ENLARGED_CROPS: usize = 2;
/// Rows that must show a bullseye before its crop is enlarged.
const ENLARGED_SUPPORT: usize = 8;
/// `MaxiCode` symbols in the frame, and whether a work limit cut the search. From Medium up
/// (scanner mode 1 and above), crops around small bullseyes are searched at twice their size.
pub fn detect(
    images: &mut binarization::Images<'_>,
    regions: &mut regions::Regions,
    mode: DetectorMode,
) -> (Vec<Detection>, bool) {
    let [w, h] = images.size();
    let mut near = Clusters::new(w, h);
    let is_close = mode == DetectorMode::CloseMaxiCode;
    let (mut results, limited) = find(images, regions, &mut near, is_close);
    let mut near = near.means;
    near.retain(|(_, support)| mode.scanner() > 0 && *support >= ENLARGED_SUPPORT);
    near.sort_by_key(|(_, support)| std::cmp::Reverse(*support));
    let mut searched: Vec<[f32; 2]> = Vec::new();
    for ([x, y, pitch], _) in near {
        // A symbol spans 15 modules, about 19 pitches, to each side of its bullseye.
        let reach = pitch * 24.;
        let reads = results.iter().map(|read| regions::center(&read.polygon));
        let mut known = reads.chain(searched.iter().copied());
        if searched.len() == ENLARGED_CROPS
            || known.any(|[a, b]| (a - x).abs() < reach && (b - y).abs() < reach)
        {
            continue;
        }
        searched.push([x, y]);
        let [left, top] = [x, y].map(|center| f32_usize((center - reach).max(0.)));
        let width = f32_usize(x + reach).min(w) - left;
        let height = f32_usize(y + reach).min(h) - top;
        let crop = [left, top, width, height];
        let (large, width, height) = resample::enlarge(images.gray(), w, h, crop, 2);
        let mut large = binarization::Images::new(&large, width, height);
        let unused = &mut regions::Regions::default();
        let near = &mut Clusters::new(width, height);
        let (reads, _) = find(&mut large, unused, near, is_close);
        let [left, top] = [left, top].map(usize_f32);
        results.extend(reads.into_iter().map(|read| Detection {
            polygon: read.polygon.map(|[x, y]| [left + x / 2., top + y / 2.]),
            ..read
        }));
    }
    (results, limited)
}
/// The symbols of [`detect`] without enlarged crops. Adds the places of small bullseyes that
/// only a row shows to `near`. They are looked for in the shared binary images or, if `is_close`,
/// in one of dark pixels whose threshold follows the gray levels so closely that it parts rings
/// which blur or a shadow joins in the shared ones.
fn find(
    images: &mut binarization::Images<'_>,
    regions: &mut regions::Regions,
    near: &mut Clusters<3>,
    is_close: bool,
) -> (Vec<Detection>, bool) {
    let [w, h] = images.size();
    let mut results: Vec<Detection> = Vec::new();
    let mut limited = false;
    let template = template();
    let gray = Gray::new(images.gray(), w, h);
    let mut refined = Refinements::default();
    let close = is_close.then(|| {
        let dark = qr_detect::below_mean::<4>(images.gray(), w, h, 3);
        let rows = binarization::RowOffsets::new(&dark, w, h);
        (dark, rows)
    });
    let modes = if is_close { 1 } else { 4 };
    for mode in 0..modes {
        if images.is_duplicate(mode) {
            continue;
        }
        let (dark, row_cache) = match &close {
            Some((dark, rows)) => (&dark[..], rows),
            None => images.get_with_runs(mode),
        };
        let image = Bits { dark, w, h };
        let (centers, cut) = centers_with_rows(image, row_cache, near);
        limited |= cut || centers.len() > 32;
        for c in centers.into_iter().take(32) {
            let read = |d: &Detection| {
                let [x, y] = regions::center(&d.polygon);
                (x - c.x).hypot(y - c.y) < c.sx * 4.
            };
            if results.iter().any(read) {
                continue;
            }
            let Some(fitted) = ellipse(image, &c) else {
                continue;
            };
            // The fit follows tilted symbols; on small ones its noisy ring edges can be a
            // little off, so the axis-aligned shape is tried after it.
            for shape in [fitted, [c.sx, 0., c.sy]] {
                let (starts, cut) = starts(image, &c, shape, &template);
                limited |= cut;
                for (error, t) in starts.iter().filter(|start| start.0 <= 2) {
                    let score = 1. - usize_f32(*error) / usize_f32(template.len());
                    regions.add(Format::MaxiCode, outline(t), score, c.support);
                }
                // Every start as the finder has it before the first one is refined.
                let plain = |(_, t): &(usize, [f32; 6])| {
                    Some((maxicode::decode_matrix(&sample(image, t))?, *t))
                };
                let read = starts.iter().find_map(plain).or_else(|| {
                    let mut starts = starts.iter().filter(|start| start.0 <= 2);
                    starts.find_map(|(_, t)| {
                        let read = refined.admit(&c, t).then(|| gray_read(gray, t, mode >= 2));
                        Some((read??, *t))
                    })
                });
                if let Some((read, t)) = read {
                    results.push(Detection::from_payload(
                        Format::MaxiCode,
                        read,
                        outline(&t),
                        c.support,
                    ));
                    break;
                }
            }
        }
    }
    (results, limited)
}
/// The affine maps of the circular finder at `center`, `shape` times a rotation and a scale, under
/// which the `template` fits: the best 32 with their errors, and whether there are more.
fn starts(
    image: Bits<'_>,
    center: &Center,
    [a, b, d]: [f32; 3],
    template: &[([f32; 2], bool)],
) -> (Vec<(usize, [f32; 6])>, bool) {
    let mut starts = Vec::new();
    for angle in 0..360u16 {
        let (sin, cos) = f32::from(angle).to_radians().sin_cos();
        for scale in [0.94, 0.97, 1., 1.03, 1.06] {
            let t = [
                (a * cos + b * sin) * scale,
                (b * cos - a * sin) * scale,
                center.x,
                (b * cos + d * sin) * scale,
                (d * cos - b * sin) * scale,
                center.y,
            ];
            starts.extend(score(image, &t, template).map(|error| (error, t)));
        }
    }
    starts.sort_by_key(|start| start.0);
    let more = starts.len() > 32;
    starts.truncate(32);
    (starts, more)
}

#[cfg(test)]
mod bounded_work_tests {
    use super::*;
    use crate::multiformat::sampling::pictures::{blurred, drawn};
    use crate::multiformat::{formats, take_finder_work};
    use crate::scanner::{ScanOptions, Scanner};
    use crate::types::EanAddOnPolicy;
    fn centers(bits: &[bool], w: usize, h: usize) -> (Vec<Center>, bool) {
        let rows = binarization::RowOffsets::new(bits, w, h);
        let image = Bits { dark: bits, w, h };
        centers_with_rows(image, &rows, &mut Clusters::new(w, h))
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
                let dx = usize_f32(x) - usize_f32(cx);
                let dy = usize_f32(y) - usize_f32(cy);
                let band = f32_usize((dx.hypot(dy) + 2.5) / 5.);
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
            let dx = usize_f32(x) - 100.;
            let dy = usize_f32(y) - 100.;
            let (u, v) = ((yy * dx - xy * dy) / det, (xx * dy - xy * dx) / det);
            let band = f32_usize((u.hypot(v) + 2.5) / 5.);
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
        let image = Bits {
            dark: &bits,
            w: 200,
            h: 200,
        };
        let shape = ellipse(image, &center).expect("fitted");
        for (got, want) in shape.iter().zip([xx, xy, yy].map(|v| v * 5.)) {
            assert!((got - want).abs() < 0.15, "{shape:?}");
        }
    }
    #[test]
    fn square_rings_are_no_bullseye() {
        let bits = pattern(200, 200, |x, y| {
            let band = (x.abs_diff(100).max(y.abs_diff(100)) + 2) / 5;
            band <= 5 && band % 2 == 1
        });
        let center = Center {
            x: 100.,
            y: 100.,
            sx: 5.,
            sy: 5.,
            support: 1,
        };
        let image = Bits {
            dark: &bits,
            w: 200,
            h: 200,
        };
        assert_eq!(ellipse(image, &center), None);
    }
    /// A white image of this `side` with a symbol of `module` pixels per module around `center`.
    fn render(module: f32, center: f32, side: usize) -> Vec<u8> {
        let matrix = maxicode::tests::matrix();
        drawn([side; 2], |x, y| {
            let [x, y] = [x, y].map(|v| (v - center) / module);
            let radius = x.hypot(y);
            let is_dark = if radius < 4.7 {
                // Three rings around the light middle, all as wide.
                (0.58..4.4).contains(&radius)
                    && f32_usize((radius - 0.58) / 0.764).is_multiple_of(2)
            } else {
                let row = f32_usize((y / 0.866_025_4 + 16.5).max(0.)).min(32);
                let near = (row * 30..990).take(30).map(|i| (i, cell(i)));
                let mut near = near.filter(|(_, [u, v])| (x - u).hypot(y - v) < 0.5);
                near.next().is_some_and(|(i, _)| matrix[i])
            };
            if is_dark { 30. } else { 225. }
        })
    }
    #[test]
    #[cfg_attr(not(feature = "mode-medium"), ignore = "scans in Medium, the default")]
    fn blurred_symbols_read() {
        // Rings of 3, 4.6 and 7.6 pixels blurred by a standard deviation of 2, 3.5 and 4.5. The
        // last frame is halved.
        for (module, blur, center, side) in [
            (4., 8, 72., 144),
            (6., 24, 108., 216),
            (10., 40, 300., 1100),
        ] {
            let gray = blurred(render(module, center, side), side, blur);
            let scan = Scanner::default().scan_formats_typed_with_addons(
                Gray::new(&gray, side, side),
                ScanOptions::default(),
                formats::MAXI_CODE,
                EanAddOnPolicy::Ignore,
            );
            let [read] = &scan.barcodes[..] else {
                panic!("{} reads in {side}", scan.barcodes.len());
            };
            assert_eq!(read.text, "1\x1d276\x1d001\x1d");
            for i in 0..2 {
                let middle = read.polygon.iter().map(|corner| corner[i]).sum::<f64>() / 4.;
                assert!(
                    (middle - f64::from(center)).abs() < 6.,
                    "{middle} in {side}"
                );
            }
        }
    }
    #[test]
    fn light_symbols_have_the_matrix_of_dark_ones() {
        let (w, h) = (240, 240);
        let modules: Vec<bool> = (0..990).map(|i| i * i % 7 < 3).collect();
        let mut dark = vec![230u8; w * h];
        for (i, _) in modules.iter().enumerate().filter(|(_, set)| **set) {
            let [x, y] = cell(i).map(|v| f32_usize(v * 6. + 120.));
            for row in y - 2..=y + 2 {
                dark[row * w + x - 2..=row * w + x + 2].fill(20);
            }
        }
        let light: Vec<u8> = dark.iter().map(|v| 255 - v).collect();
        let map = [6., 0., 120., 0., 6., 120., 0., 0.];
        for (gray, is_light) in [(&dark, false), (&light, true)] {
            let read = gray_matrix(Gray::new(gray, w, h), &map, is_light);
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
            take_finder_work();
            let _ = centers(&bits, w, h);
            let work = take_finder_work();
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
}
