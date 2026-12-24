//! Symbols on curved, creased or slanted surfaces.
//!
//! A flat grid through the bullseye misses the outer layers of a symbol on a bottle or on
//! crumpled paper by a module or more. This retry places the modules ring by ring from the
//! bullseye outwards: where the rings inside predict them, moved to the edges between them.
use crate::Format;
use crate::multiformat::binarization::otsu_cut_or;
use crate::multiformat::numeric::{f32_usize, usize_f32};
use crate::multiformat::qr_detect::{View, gray_bits, map, surface::edge_offset};
use crate::multiformat::sampling::Gray;
use crate::multiformat::{Detection, aztec};

type Point = [f32; 2];

/// Rings around the middle module that the bullseye places.
const KNOWN: usize = 4;
/// Pixels looked at between the centers of two modules.
const POINTS: usize = 5;
/// Modules to both sides along a ring whose steps and edges are averaged.
const NEAR: usize = 3;
/// Edges at their expected place that count besides the ones seen.
const STIFFNESS: f32 = 3.;
/// Grids of a bullseye that are followed.
const SEEDS: usize = 2;
/// Shares of the change of the steps from ring to ring that are expected to go on: none on
/// creased paper, where it is mostly noise, and most of it far around a bottle.
const TRENDS: [f32; 2] = [0., 0.6];

/// Source pixels remain in the original image coordinate system.
#[derive(Clone, Copy)]
pub(super) struct Input<'a> {
    pub image: Gray<'a>,
    pub mode: usize,
}
/// A flat grid whose mode message is valid.
#[derive(Clone, Copy)]
pub(super) struct Grid {
    pub t: [f32; 8],
    pub n: usize,
    pub turn: usize,
    pub mirror: bool,
    pub compact: bool,
    pub descriptor: aztec::Mode,
}
/// Side of the square of modules that a bullseye and the mode message around it take.
const CORE: usize = 15;
impl Grid {
    /// The grids around the bullseye that `t` maps from modules around its center whose mode
    /// messages its [`CORE`] spells.
    pub(super) fn of(t: &[f32; 8], core: &[bool]) -> Vec<Self> {
        let mut grids = Vec::new();
        for (mirror, turn) in (0..8).map(|i| (i >= 4, i % 4)) {
            let is_valid = |compact| aztec::orientation_valid(core, CORE, compact, turn, mirror);
            if !is_valid(true) && !is_valid(false) {
                continue;
            }
            let core = super::rotate(core, CORE, turn, mirror);
            for compact in [true, false] {
                let Some(descriptor) = aztec::read_mode(&core, CORE, compact) else {
                    continue;
                };
                let base = descriptor.layers * 4 + if compact { 11 } else { 14 };
                let n = aztec::symbol_dimension(base, compact);
                grids.push(Self {
                    t: super::centered(t, n),
                    n,
                    turn,
                    mirror,
                    compact,
                    descriptor,
                });
            }
        }
        grids
    }
    /// Decodes the symbol's modules, unless more than a quarter of a full symbol's reference
    /// grid is wrong: more than error correction can repair.
    pub(super) fn decode(&self, modules: &[bool]) -> Option<crate::multiformat::qr::Payload> {
        let n = self.n;
        if !self.compact {
            let points = super::reference_points(n);
            let is_wrong = |&&(x, y, dark, _): &&(f32, f32, bool, usize)| {
                modules[f32_usize(y) * n + f32_usize(x)] != dark
            };
            if points.iter().filter(is_wrong).count() * 4 > points.len() {
                return None;
            }
        }
        let upright = super::rotate(modules, n, self.turn, self.mirror);
        aztec::decode_consistent(&upright, n, self.compact, &self.descriptor)
    }
}
pub(super) struct Seed {
    score: f32,
    grid: Grid,
}
/// Keeps `grid` among the [`SEEDS`] whose bullseyes, which `t` maps from modules around their
/// centers, show best in gray.
pub(super) fn retain(seeds: &mut Vec<Seed>, input: Input<'_>, t: &[f32; 8], grid: Grid) {
    let score = super::refinement::score(input.image, t, input.mode);
    if score.is_finite() && score <= -8. {
        seeds.push(Seed { score, grid });
        seeds.sort_by(|a, b| a.score.total_cmp(&b.score));
        seeds.truncate(SEEDS);
    }
}
/// The centers of the `n` x `n` modules of a symbol whose bullseye the flat grid `t` places.
fn follow(view: &View<'_>, t: &[f32; 8], n: usize, trend_share: f32) -> Vec<Point> {
    let mut at: Vec<Point> = (0..n * n)
        .map(|i| map(t, usize_f32(i % n) + 0.5, usize_f32(i / n) + 0.5))
        .collect();
    let half = n / 2;
    // Module `k` along one of the four sides of a ring, of which every corner has two.
    let index = |side: usize, ring: usize, k: usize| {
        let (across, along) = ([half - ring, half + ring][side % 2], half - ring + k);
        if side < 2 {
            across * n + along
        } else {
            along * n + across
        }
    };
    let add = |a: Point, b: Point, share: f32| [a[0] + share * b[0], a[1] + share * b[1]];
    let from = |a: Point, b: Point| add(b, a, -1.);
    for ring in KNOWN + 1..=half {
        let len = 2 * ring + 1;
        // The steps to the ring from the one inside it, as the rings before had them near by
        // and as they changed from ring to ring along the whole side.
        let last = len - 6;
        let place = |side: usize, back: usize, k: usize| at[index(side, ring - back, k + 1 - back)];
        let trends: Vec<Point> = (0..4)
            .map(|side| {
                (3..=last).fold([0.; 2], |sum, k| {
                    let step = from(place(side, 3, k), place(side, 1, k));
                    let before = from(place(side, 4, k), place(side, 2, k));
                    add(sum, from(before, step), trend_share / usize_f32(last - 2))
                })
            })
            .collect();
        let steps: Vec<Point> = (0..4 * len)
            .map(|i| {
                let side = i / len;
                let middle = (i % len).saturating_sub(1).clamp(3, last);
                let near = middle.saturating_sub(NEAR).max(3)..=(middle + NEAR).min(last);
                let share = 0.5 / usize_f32(near.clone().count());
                near.fold(trends[side], |sum, k| {
                    add(sum, from(place(side, 3, k), place(side, 1, k)), share)
                })
            })
            .collect();
        for side in 0..4 {
            for k in 1..len - 1 {
                at[index(side, ring, k)] =
                    add(at[index(side, ring - 1, k - 1)], steps[side * len + k], 1.);
            }
        }
        for (side, k) in [(0, 0), (0, len - 1), (1, 0), (1, len - 1)] {
            // The fourth corner of the square with the modules beside and inside it.
            let (beside, inside) = if k == 0 { (1, 0) } else { (k - 1, k - 2) };
            let other = index(2 + k / (len - 1), ring, [1, len - 2][side]);
            let step = from(at[index(side, ring - 1, inside)], at[other]);
            at[index(side, ring, k)] = add(at[index(side, ring, beside)], step, 1.);
        }
        let mut moves = Vec::with_capacity(4 * len);
        for side in 0..4 {
            let place = |k: usize| at[index(side, ring, k)];
            let offset = |a: Point, b: Point| edge_offset(view, a, b, POINTS);
            // The edges to the rings inside and outside, and those along the ring.
            let across: Vec<[Option<f32>; 2]> = (0..len)
                .map(|k| {
                    let step = steps[side * len + k];
                    let has_inside = (1..len - 1).contains(&k);
                    let inside = has_inside.then(|| at[index(side, ring - 1, k - 1)]);
                    let outside = (ring < half).then(|| add(place(k), step, 1.));
                    [
                        inside.and_then(|inside| offset(inside, place(k))),
                        outside.and_then(|outside| offset(place(k), outside)),
                    ]
                })
                .collect();
            let along: Vec<[Option<f32>; 1]> =
                (1..len).map(|k| [offset(place(k - 1), place(k))]).collect();
            for k in 0..len {
                let near = k.saturating_sub(NEAR)..(k + NEAR + 1).min(len);
                let side_step = from(place(k.min(len - 2)), place((k + 1).min(len - 1)));
                let along = mean(&along[near.start..near.end.min(len - 1)]);
                let step = add([0.; 2], steps[side * len + k], mean(&across[near]));
                // A corner takes the mean of its two sides.
                let share = if k % (len - 1) == 0 { 0.5 } else { 1. };
                moves.push((index(side, ring, k), add(step, side_step, along), share));
            }
        }
        for (module, step, share) in moves {
            at[module] = add(at[module], step, share);
        }
    }
    at
}
/// The mean of the offsets found, with [`STIFFNESS`] of none.
fn mean<const N: usize>(offsets: &[[Option<f32>; N]]) -> f32 {
    let found = || offsets.iter().flatten().flatten();
    found().sum::<f32>() / (usize_f32(found().count()) + STIFFNESS)
}
/// The corners of a symbol from the centers of its modules: half a module beyond the center
/// of the corner module, away from the ones beside and inside it.
fn outline(at: &[Point], n: usize) -> [Point; 4] {
    let last = n * n - 1;
    [
        (0, 1, n),
        (n - 1, n - 2, 2 * n - 1),
        (last, last - 1, last - n),
        (last + 1 - n, last + 2 - n, last + 1 - 2 * n),
    ]
    .map(|(corner, beside, inside)| {
        [0, 1].map(|axis| 2. * at[corner][axis] - at[beside][axis].midpoint(at[inside][axis]))
    })
}
/// The symbol of one of the `seeds` on the surface that its modules show.
pub(super) fn recover(
    view: &View<'_>,
    seeds: &[Seed],
    support: usize,
    budget: &mut usize,
    limited: &mut bool,
) -> Option<Detection> {
    let tries = TRENDS
        .iter()
        .flat_map(|&trend| seeds.iter().map(move |seed| (seed.grid, trend)));
    for (grid, trend) in tries {
        let Grid { t, n, .. } = grid;
        if *budget < n * n {
            *limited = true;
            continue;
        }
        *budget -= n * n;
        let at = follow(view, &t, n, trend);
        let places: Vec<Option<usize>> = at.iter().map(|&point| view.place(point)).collect();
        let dark = |place: &Option<usize>| place.is_some_and(|i| view.image[i]);
        let bits: Vec<bool> = places.iter().map(dark).collect();
        let read = grid
            .decode(&bits)
            .or_else(|| grid.decode(&gray_bits(view.gray, n, &places, &bits)));
        if let Some(read) = read {
            let polygon = outline(&at, n);
            return Some(Detection::from_payload(
                Format::Aztec,
                read,
                polygon,
                support,
            ));
        }
    }
    None
}
/// Independent source-gray measurement of a corrected, otherwise unstable Rune.
pub(super) fn sample_rune(
    Input { image, mode }: Input<'_>,
    transform: &[f32; 8],
    budget: &mut usize,
    limited: &mut bool,
) -> Option<Vec<bool>> {
    const N: usize = 11;
    if *budget < N * N {
        *limited = true;
        return None;
    }
    *budget -= N * N;
    let mut histogram = [0_usize; 256];
    let mut levels = [0; N * N];
    for (i, level) in levels.iter_mut().enumerate() {
        let [x, y] = [i % N, i / N].map(|v| usize_f32(v) + 0.5);
        *level = f32_usize(image.projected(transform, x, y)?.round().clamp(0., 255.));
        histogram[*level] += 1;
    }
    let cut = otsu_cut_or(&histogram, N * N, 128);
    let inverted = matches!(mode, 2 | 3 | 5 | 7);
    Some(
        levels
            .iter()
            .map(|&level| (level <= cut) != inverted)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rune_is_sampled_only_within_the_budget() {
        let gray = vec![255; 20 * 20];
        let input = Input {
            image: Gray::new(&gray, 20, 20),
            mode: 0,
        };
        let upright = [1., 0., 0., 0., 1., 0., 0., 0.];
        for (mut budget, left, is_limited) in [(120, 120, true), (121, 0, false)] {
            let mut limited = false;
            let modules = sample_rune(input, &upright, &mut budget, &mut limited);
            assert_eq!(modules, (!is_limited).then(|| vec![false; 121]));
            assert_eq!((budget, limited), (left, is_limited));
        }
    }

    /// The symbol of `side` modules of `module` pixels whose place in modules from its middle
    /// `flat` gives for a place in the picture, if the symbol's surface shows there.
    fn drawn(
        side: usize,
        dark: impl Fn(usize, usize) -> bool,
        module: f32,
        flat: impl Fn(Point) -> Option<Point>,
    ) -> (Vec<u8>, usize) {
        let half = usize_f32(side) / 2.;
        let width = f32_usize(module * (usize_f32(side) + 12.));
        let middle = usize_f32(width) / 2.;
        let is_dark = |x: f32, y: f32| {
            flat([x, y].map(|v| (v - middle) / module)).is_some_and(|place| {
                let [x, y] = place.map(|v| v + half);
                let inside = |v: f32| (0. ..2. * half).contains(&v);
                inside(x) && inside(y) && dark(f32_usize(x), f32_usize(y))
            })
        };
        let pixels = (0..width * width)
            .map(|i| {
                let (x, y) = (usize_f32(i % width), usize_f32(i / width));
                let part = |k: usize| (usize_f32(k) + 0.5) / 4.;
                let count = (0..16)
                    .filter(|k| is_dark(x + part(k % 4), y + part(k / 4)))
                    .count();
                u8::try_from(220 - 10 * count).expect("at most 220")
            })
            .collect();
        (pixels, width)
    }

    #[test]
    fn symbols_on_creased_paper_and_around_bottles_read() {
        use crate::multiformat::aztec_detect::{Policy, detect, reference_grid_tests, upscale};
        use crate::multiformat::{binarization, regions};
        let creased = |[x, y]: Point| {
            let wave = |v: f32| (v * std::f32::consts::TAU / 40.).sin();
            Some([x + wave(y), y + wave(x)])
        };
        let around = |axis: usize, side: usize| {
            move |mut place: Point| {
                let radius = usize_f32(side) / 2. / 1.15;
                let height = place[axis] / radius;
                place[axis] = radius * height.asin();
                (height.abs() < 1.).then_some(place)
            }
        };
        let compact = |x: usize, y: usize| upscale::tests::ROWS[y].as_bytes()[x] == b'1';
        let (side, module) = (reference_grid_tests::SIDE, reference_grid_tests::module);
        let small = upscale::tests::TEXT;
        let full = reference_grid_tests::text();
        for ((gray, width), text, policy, is_read) in [
            (drawn(27, compact, 3., creased), small, Policy::LOW, true),
            (
                drawn(27, compact, 6., creased),
                small,
                Policy::STANDARD,
                true,
            ),
            (
                drawn(27, compact, 6., around(0, 27)),
                small,
                Policy::LOW,
                true,
            ),
            (
                drawn(27, compact, 4., around(1, 27)),
                small,
                Policy::STANDARD,
                true,
            ),
            (
                drawn(side, module, 4., creased),
                &full,
                Policy::STANDARD,
                true,
            ),
            // The budget for followed modules is a firm limit.
            (
                drawn(27, compact, 6., creased),
                small,
                Policy {
                    curve: 27 * 27 - 1,
                    ..Policy::STANDARD
                },
                false,
            ),
        ] {
            let mut images = binarization::Images::new(&gray, width, width);
            let mut found = regions::Regions::default();
            let (reads, limited) = detect(width, width, &mut found, &gray, &mut images, policy, 0);
            assert_eq!(
                reads.iter().any(|read| read.text == text),
                is_read,
                "{width}"
            );
            assert!(is_read || (reads.is_empty() && limited));
        }
    }
}
