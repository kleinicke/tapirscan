//! Micro QR proposals from single finders. A Micro QR symbol has one finder, so
//! each finder that no decoded symbol claims is tried in its eight orientations:
//! the format bits beside it name the symbol size, the timing and separator
//! modules rank the orientations, and the Micro QR decoder's Reed-Solomon check
//! validates the sampled grid. Symbols that no flat grid of a threshold image reads are
//! read from the gray levels: `micro_gray` undoes blur, `micro_grown` follows uneven labels.
use super::gray_finders::GrayFinder;
use super::{
    Finder, View, claimed, distance, map, micro_gray, micro_grown, outer, outline, sample,
};
use crate::Format;
use crate::multiformat::numeric::usize_f32;
use crate::multiformat::sampling::Gray;
use crate::multiformat::{Detection, binarization, micro_qr, qr, regions};

/// Grid decodes per detection pass.
const ATTEMPTS: usize = 64;
/// Finder quads whose orientations are scored; a finder's central and outer quads count
/// separately. Each quad checks the format and timing modules of eight orientations at every
/// turn and scale correction, so this bounds a pass over texture with hundreds of finder-like
/// squares.
const SCORED_QUADS: usize = 256;
/// Grid decodes per finder, best-ranked orientations first.
const FINDER_CANDIDATES: usize = 4;
/// Module-size corrections of the finder estimate.
const SCALES: [f32; 5] = [1., 0.94, 1.06, 0.88, 1.12];
/// Rotations, in radians, of the finder's orientation estimate, which a center
/// square a few pixels across gives only to several degrees.
const TURNS: [f32; 5] = [0., -0.07, 0.07, -0.14, 0.14];
/// Sampling offsets, in modules, of the grids tried per orientation.
const OFFSETS: [f32; 3] = [0., -0.2, 0.2];

/// Work of the Micro QR search in one detection pass, shared by its threshold modes.
#[derive(Default)]
pub(super) struct Budget {
    /// Grid decodes, at most [`ATTEMPTS`].
    attempts: usize,
    /// Scored finder quads, at most [`SCORED_QUADS`].
    scored: usize,
    /// Finders followed on uneven labels.
    followed: Vec<Finder>,
}

struct Candidate {
    score: usize,
    transform: [f32; 8],
    symbol: usize,
    mask: usize,
    /// Localization evidence when the orientation fails to decode: exact format
    /// bits and at most a tenth of the timing and separator modules wrong.
    localization: Option<f32>,
}

/// The step `x`, `y` turned by `angle` radians and `scale` times as long.
fn turned([x, y]: [f32; 2], angle: f32, scale: f32) -> [f32; 2] {
    let (sin, cos) = angle.sin_cos();
    [(x * cos - y * sin) * scale, (x * sin + y * cos) * scale]
}

/// Module-to-image transform with the finder center `center` at module (3.5, 3.5) and the
/// steps of a module `u` along row 0 and `v` along column 0.
fn transform(center: [f32; 2], [u, v]: [[f32; 2]; 2]) -> [f32; 8] {
    let [x, y] = [0, 1].map(|k| center[k] - 3.5 * (u[k] + v[k]));
    [u[0], v[0], x, u[1], v[1], y, 0., 0.]
}

/// Whether the module at (`x`, `y`) of `grid` is dark, `None` outside the frame.
fn module(view: &View<'_>, grid: &[f32; 8], x: usize, y: usize) -> Option<bool> {
    view.pixel(map(grid, usize_f32(x) + 0.5, usize_f32(y) + 0.5))
}

/// Wrong modules of the timing pattern along row 0 (`axis` 0) or column 0.
fn timing_errors(view: &View<'_>, grid: &[f32; 8], size: usize, axis: usize) -> usize {
    let wrong = |&i: &usize| {
        let (x, y) = if axis == 0 { (i, 0) } else { (0, i) };
        module(view, grid, x, y) != Some(i % 2 == 0)
    };
    (8..size).filter(wrong).count()
}

/// Pitch and direction of each axis fitted to its timing pattern. The finder
/// fixes the origin; over 11 to 17 modules a few percent of scale or a degree of
/// angle moves the far modules by half a module. A coarse search over scale and
/// angle is followed by a fine one around its result; each takes the mean of
/// its best-fitting (angle, scale) pairs.
fn refine(view: &View<'_>, grid: &[f32; 8], size: usize) -> [f32; 8] {
    let center = map(grid, 3.5, 3.5);
    let mut axes = [[grid[0], grid[3]], [grid[1], grid[4]]];
    for (angle_unit, scale_unit, steps) in [(0.035, 0.04, (2_i16, 3_i16)), (0.012, 0.015, (1, 1))] {
        for axis in 0..2 {
            let base = axes[axis];
            let mut least = usize::MAX;
            let (mut angles, mut scales, mut count) = (0., 0., 0.);
            for scale in (-steps.1..=steps.1).map(|k| 1. + scale_unit * f32::from(k)) {
                for angle in (-steps.0..=steps.0).map(|k| f32::from(k) * angle_unit) {
                    axes[axis] = turned(base, angle, scale);
                    let wrong = timing_errors(view, &transform(center, axes), size, axis);
                    if wrong < least {
                        (least, angles, scales, count) = (wrong, 0., 0., 0.);
                    }
                    if wrong == least {
                        angles += angle;
                        scales += scale;
                        count += 1.;
                    }
                }
            }
            axes[axis] = turned(base, angles / count, scales / count);
        }
    }
    transform(center, axes)
}

/// The orientation's format reading, if close to a format word, ranked by format
/// bit errors and wrong timing/separator modules.
fn candidate(view: &View<'_>, grid: [f32; 8]) -> Option<Candidate> {
    let mut word = 0_u16;
    for i in 0..15 {
        let (x, y) = micro_qr::format_position(i);
        word = (word << 1) | u16::from(module(view, &grid, x, y)?);
    }
    let (symbol, mask, errors) = micro_qr::read_format(word)?;
    if errors > 2 {
        return None;
    }
    let size = micro_qr::size(symbol);
    let mut wrong = timing_errors(view, &grid, size, 0) + timing_errors(view, &grid, size, 1);
    for i in 0..8 {
        wrong += usize::from(module(view, &grid, i, 7)?);
        wrong += usize::from(module(view, &grid, 7, i)?);
    }
    // A quarter of the timing and separator modules may be wrong.
    let checked = 2 * (size - 8) + 16;
    (wrong * 4 <= checked).then_some(Candidate {
        score: 2 * usize::try_from(errors).unwrap_or(15) + wrong,
        transform: grid,
        symbol,
        mask,
        localization: (errors == 0 && wrong * 10 <= checked)
            .then(|| 1. - usize_f32(wrong) / usize_f32(checked)),
    })
}

/// The read of a symbol of side `n` sampled on the grid `t`.
fn detection(read: qr::Payload, n: usize, t: &[f32; 8], support: usize) -> Detection {
    let polygon = outline(n, |x, y| map(t, x, y));
    Detection::from_payload(Format::MicroQrCode, read, polygon, support)
}

/// The symbol with the `finder` on a flat grid of the threshold image, or its place in
/// `regions` if it is well localized but does not decode.
fn decode_finder(
    view: &View<'_>,
    finder: &Finder,
    budget: &mut Budget,
    limited: &mut bool,
    regions: &mut regions::Regions,
) -> Option<Detection> {
    let mut region: Option<(f32, [[f32; 2]; 4])> = None;
    // The outer ring gives a longer orientation and scale baseline.
    let [w, h] = view.size;
    for is_outer in [false, true] {
        let (span, quad) = if is_outer {
            (7., outer::quad(view.image, w, h, finder))
        } else {
            (3., finder.quad)
        };
        let Some(quad) = quad else {
            break;
        };
        if budget.scored >= SCORED_QUADS {
            *limited = true;
            break;
        }
        budget.scored += 1;
        // Each orientation with its best similarity correction.
        let orientations = (0..8).filter_map(|i| {
            let [ax, ay, bx, by, x, y] = outer::frame(quad, i / 2, i % 2 == 1, span);
            let corrections = TURNS
                .iter()
                .flat_map(|&turn| SCALES.map(|scale| (turn, scale)));
            let fitted = corrections.filter_map(|(turn, scale)| {
                let axes = [[ax, ay], [bx, by]].map(|axis| turned(axis, turn, scale));
                candidate(view, transform([x, y], axes))
            });
            fitted.min_by_key(|c| c.score)
        });
        let mut candidates: Vec<Candidate> = orientations.collect();
        candidates.sort_by_key(|c| c.score);
        for c in candidates.iter().take(FINDER_CANDIDATES) {
            let n = micro_qr::size(c.symbol);
            if let Some(score) = c.localization
                && region.is_none_or(|(best, _)| score > best)
            {
                region = Some((score, outline(n, |x, y| map(&c.transform, x, y))));
            }
            // The finder's grid first; the timing-fitted one only when it fails.
            let mut refined = None;
            for offset in [None].into_iter().chain(OFFSETS.map(Some)) {
                if budget.attempts >= ATTEMPTS {
                    *limited = true;
                    return None;
                }
                budget.attempts += 1;
                let t = if offset.is_none() {
                    &c.transform
                } else {
                    refined.get_or_insert_with(|| refine(view, &c.transform, n))
                };
                let read = sample(view.image, w, h, n, t, offset.unwrap_or(0.))
                    .and_then(|grid| micro_qr::decode_matrix(&grid, n, c.symbol, c.mask));
                if let Some(read) = read {
                    return Some(detection(read, n, t, finder.support));
                }
            }
        }
    }
    if let Some((score, polygon)) = region {
        regions.add(Format::MicroQrCode, polygon, score, finder.support);
    }
    None
}

/// The Micro QR symbol with the `finder` that the gray levels of an `image` show.
pub fn decode_gray(image: Gray<'_>, finder: &GrayFinder) -> Option<Detection> {
    let grid = micro_gray::finder_grid(image, &finder.grid, [0.; 2])?;
    if let Some((read, grid, n)) = micro_gray::decode_blurred(image, &grid) {
        return Some(detection(read, n, &grid, 3));
    }
    decode_uneven(image, &grid, 3)
}

/// The symbol with a finder on `grid`, on a label that is not flat or partly covered.
fn decode_uneven(image: Gray<'_>, grid: &[f32; 8], support: usize) -> Option<Detection> {
    let (read, polygon) = micro_grown::read(image, grid)?;
    Some(Detection::from_payload(
        Format::MicroQrCode,
        read,
        polygon,
        support,
    ))
}

/// Micro QR symbols of the frame, and whether a work limit cut the search. Finders are tried by
/// support, in the global and the local threshold and their inverses.
pub fn detect(
    size: [usize; 2],
    images: &mut binarization::Images<'_>,
    regions: &mut regions::Regions,
) -> (Vec<Detection>, bool) {
    let (mut results, mut used) = (Vec::new(), Vec::new());
    let mut budget = Budget::default();
    let mut limited = false;
    for mode in 0..4 {
        // Once a symbol is read, the inverses are skipped.
        if images.is_duplicate(mode) || (mode >= 2 && !results.is_empty()) {
            continue;
        }
        let (finders, capped) = (*images.finders(mode)).clone();
        regions.limited |= capped;
        let gray = images.gray();
        let image = images.get(mode);
        let view = View { image, gray, size };
        limited |= recover(
            &view,
            &finders,
            &mut results,
            &mut used,
            &mut budget,
            regions,
        );
    }
    (results, limited)
}

/// Tries every finder that no read claims; returns whether the decode or scoring budget cut
/// the search.
fn recover(
    view: &View<'_>,
    finders: &[Finder],
    results: &mut Vec<Detection>,
    used: &mut Vec<Finder>,
    budget: &mut Budget,
    regions: &mut regions::Regions,
) -> bool {
    let mut limited = false;
    for finder in finders {
        let place = [finder.x, finder.y];
        if claimed(finder, used)
            || results
                .iter()
                .any(|read| regions::inside(&read.polygon, place))
        {
            continue;
        }
        let mut read = decode_finder(view, finder, budget, &mut limited, regions);
        if let (None, false, Some(quad)) = (&read, limited, finder.quad)
            && !budget
                .followed
                .iter()
                .any(|prior| distance(finder, prior) < finder.module)
        {
            budget.followed.push(finder.clone());
            let [ax, ay, bx, by, x, y] = outer::frame(quad, 0, false, 3.);
            let grid = transform([x, y], [[ax, ay], [bx, by]]);
            let gray = Gray::new(view.gray, view.size[0], view.size[1]);
            read = decode_uneven(gray, &grid, finder.support);
        }
        if let Some(read) = read {
            results.push(read);
            used.push(finder.clone());
        }
        if budget.attempts >= ATTEMPTS {
            break;
        }
    }
    limited
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::{Budget, SCORED_QUADS, View, recover};
    use crate::multiformat::regions;

    /// A frame of `count` isolated finder patterns with two-pixel modules.
    fn finder_grid(count: usize) -> (Vec<bool>, usize, usize) {
        let (columns, cell) = (25, 23);
        let (width, height) = (columns * cell, count.div_ceil(columns) * cell + 8);
        let mut bits = vec![false; width * height];
        for i in 0..count {
            let (left, top) = ((i % columns) * cell + 4, (i / columns) * cell + 4);
            for y in 0..14 {
                for x in 0..14 {
                    let (a, b) = (x / 2, y / 2);
                    bits[(top + y) * width + left + x] = a == 0
                        || a == 6
                        || b == 0
                        || b == 6
                        || ((2..=4).contains(&a) && (2..=4).contains(&b));
                }
            }
        }
        (bits, width, height)
    }

    fn run(count: usize, modes: usize) -> (bool, Budget, usize) {
        let (bits, w, h) = finder_grid(count);
        let (finders, _) = super::super::finders(&bits, w, h);
        let with_quads = finders.iter().filter(|f| f.quad.is_some()).count();
        let mut budget = Budget::default();
        let mut results = Vec::new();
        let gray: Vec<u8> = bits
            .iter()
            .map(|&dark| if dark { 0 } else { 255 })
            .collect();
        let mut limited = false;
        for _ in 0..modes {
            let view = View {
                image: &bits,
                gray: &gray,
                size: [w, h],
            };
            limited |= recover(
                &view,
                &finders,
                &mut results,
                &mut Vec::new(),
                &mut budget,
                &mut regions::Regions::default(),
            );
        }
        assert!(results.is_empty());
        (limited, budget, with_quads)
    }

    #[test]
    fn finder_heavy_frames_report_the_scoring_cut() {
        let (limited, budget, with_quads) = run(500, 1);
        assert!(with_quads > SCORED_QUADS);
        assert!(limited);
        assert_eq!(budget.scored, SCORED_QUADS);
        assert_eq!(budget.attempts, 0);
    }

    #[test]
    fn few_finders_are_scored_without_a_cut() {
        let (limited, budget, with_quads) = run(40, 1);
        assert!(with_quads > 0);
        assert!(!limited);
        assert!(budget.scored >= with_quads && budget.scored <= 2 * with_quads);
    }

    #[test]
    fn a_finder_is_followed_in_one_threshold_mode() {
        let (_, budget, with_quads) = run(20, 3);
        assert!(budget.scored > with_quads);
        assert_eq!(budget.followed.len(), with_quads);
    }
}
