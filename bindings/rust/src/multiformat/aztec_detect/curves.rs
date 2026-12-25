//! Symbols on curved, creased or slanted surfaces.
//!
//! A flat grid through the bullseye misses the outer layers of a symbol on a bottle or on
//! crumpled paper by a module or more, and those of a large symbol even on a slightly slanted
//! one. This retry places the modules from the bullseye outwards: those of a large symbol on
//! one smooth surface, and of any symbol ring by ring, where the rings inside predict them,
//! moved to the edges between them.
use crate::Format;
use crate::multiformat::binarization::otsu_cut_or;
use crate::multiformat::clusters::distance;
use crate::multiformat::numeric::{f32_usize, usize_f32};
use crate::multiformat::qr_detect::surface::{Surface, edge_offset};
use crate::multiformat::qr_detect::{View, gray_bits, map, outline};
use crate::multiformat::{Detection, aztec};
use std::{f32::consts::SQRT_2, sync::OnceLock};

use super::Threshold;

type Point = [f32; 2];

/// Rings around the middle module that the bullseye places.
const KNOWN: usize = 4;
/// Pixels looked at between the centers of two modules.
const POINTS: usize = 5;
/// Modules to both sides along a ring whose steps and edges are averaged: at least so many, and
/// more on large rings, one for every [`RINGS_PER_NEAR`].
const NEAR: usize = 3;
const RINGS_PER_NEAR: usize = 5;
/// Edges at their expected place that count besides the ones seen.
const STIFFNESS: f32 = 3.;
/// Grids of a bullseye that are followed.
const SEEDS: usize = 10;
/// Share of the change of the steps from ring to ring that is expected to go on far around a
/// bottle. On creased paper it is mostly noise.
const TREND: f32 = 0.6;
/// Fewest modules along a side of the symbols tried on a [`Surface`], whose many edges place it
/// better than each ring alone. Smaller symbols show too few to tell a strong bend.
const SMOOTH: usize = 37;
/// Modules within which the corners of the cores of two grids are the same.
const SAME: f32 = 0.2;
/// Work of moving a surface to the edges, in modules.
const SURFACE_WORK: usize = 12_500;

/// A module of a full symbol's reference grid outside its bullseye and mode message: its index,
/// its color and its ring, the rings around the middle module counted from it.
struct Reference {
    place: usize,
    dark: bool,
    ring: usize,
}
/// The reference grid of a full symbol of side `n` by ring: lines of alternating modules through
/// the middle and every sixteen modules from it.
fn reference_grid(n: usize) -> &'static [Reference] {
    static GRIDS: [OnceLock<Vec<Reference>>; 76] = [const { OnceLock::new() }; 76];
    GRIDS[n / 2].get_or_init(|| {
        let mut points: Vec<Reference> = (0..n * n)
            .filter_map(|place| {
                let [x, y] = [place % n, place / n].map(|v| v.abs_diff(n / 2));
                let dark = match (x % 16, y % 16) {
                    (0, _) => y.is_multiple_of(2),
                    (_, 0) => x.is_multiple_of(2),
                    _ => return None,
                };
                let ring = x.max(y);
                (ring > CORE / 2).then_some(Reference { place, dark, ring })
            })
            .collect();
        points.sort_by_key(|point| point.ring);
        points
    })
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
pub(super) const CORE: usize = 15;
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
    /// Whether `other` places a symbol with the same mode message where this grid does.
    fn is_same(&self, other: &Self) -> bool {
        // The corners of the bullseye and mode message of the upright symbol.
        let corners = |grid: &Self| {
            let low = usize_f32(grid.n - CORE) / 2.;
            let high = low + usize_f32(CORE);
            let corners = [[low, low], [high, low], [high, high], [low, high]];
            [0, 1, 2, 3].map(|i| {
                let [x, y] = corners[(if grid.mirror { 4 - i } else { i } + grid.turn) % 4];
                map(&grid.t, x, y)
            })
        };
        let [here, there] = [self, other].map(corners);
        let near = SAME * distance(&here[0], &here[2]) / (usize_f32(CORE) * SQRT_2);
        (self.compact, self.descriptor) == (other.compact, other.descriptor)
            && here.iter().zip(&there).all(|(a, b)| distance(a, b) < near)
    }
    /// Decodes the symbol's modules, unless its reference grid is wrong.
    pub(super) fn decode(&self, modules: &[bool]) -> Option<crate::multiformat::qr::Payload> {
        let n = self.n;
        if !self.shows_reference(n / 2, |place| Some(modules[place])) {
            return None;
        }
        let upright = super::rotate(modules, n, self.turn, self.mirror);
        aztec::decode_consistent(&upright, n, self.compact, &self.descriptor)
    }
    /// Whether the `module`s of a full symbol's reference grid up to ring `ring` are right but
    /// for a quarter: more than error correction can repair. Up to its second line they are too
    /// few to tell.
    fn shows_reference(&self, ring: usize, module: impl Fn(usize) -> Option<bool>) -> bool {
        let points = reference_grid(self.n).iter();
        let points = points.take_while(|point| point.ring <= ring);
        let is_wrong = |point: &&Reference| module(point.place) != Some(point.dark);
        let wrong = || points.clone().filter(is_wrong).count();
        self.compact || ring < 16 || wrong() * 4 <= points.clone().count()
    }
}
pub(super) struct Seed {
    score: f32,
    grid: Grid,
}
/// Keeps `grid` among the [`SEEDS`] whose bullseyes, which `t` maps from modules around their
/// centers, show best in gray.
pub(super) fn retain(seeds: &mut Vec<Seed>, input: Threshold<'_>, t: &[f32; 8], grid: Grid) {
    let score = super::refinement::score(input.gray(), t, input.mode);
    if score.is_finite() && score <= -8. {
        seeds.push(Seed { score, grid });
        seeds.sort_by(|a, b| a.score.total_cmp(&b.score));
        seeds.truncate(SEEDS);
    }
}
/// The centers of the modules of a symbol whose bullseye the flat `grid` places, followed ring
/// by ring, unless its reference grid shows that they went astray.
fn follow(view: &View<'_>, grid: &Grid, trend_share: f32) -> Option<Vec<Point>> {
    let Grid { t, n, .. } = grid;
    let n = *n;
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
        let around = NEAR.max(ring / RINGS_PER_NEAR);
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
                let near = middle.saturating_sub(around).max(3)..=(middle + around).min(last);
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
                let near = k.saturating_sub(around)..(k + around + 1).min(len);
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
        // The first and every further line of the reference grid.
        if ring.is_multiple_of(16) && !grid.shows_reference(ring, |place| view.pixel(at[place])) {
            return None;
        }
    }
    Some(at)
}
/// The centers of the modules of a symbol whose bullseye the flat `grid` places, on the surface
/// that the edges between them show, unless its reference grid shows that it went astray.
fn smooth(view: &View<'_>, grid: &Grid) -> Option<Vec<Point>> {
    let mut surface = Surface::flat(&grid.t, grid.n);
    let center = |surface: &Surface, i: usize| {
        let [x, y] = [i % grid.n, i / grid.n].map(|v| usize_f32(v) + 0.5);
        surface.at(x, y)
    };
    surface
        .grow(view, |surface, ring| {
            grid.shows_reference(ring, |place| view.pixel(center(surface, place)))
        })
        .then(|| (0..grid.n * grid.n).map(|i| center(&surface, i)).collect())
}
/// The mean of the offsets found, with [`STIFFNESS`] of none.
fn mean<const N: usize>(offsets: &[[Option<f32>; N]]) -> f32 {
    let found = || offsets.iter().flatten().flatten();
    found().sum::<f32>() / (usize_f32(found().count()) + STIFFNESS)
}
/// The corners of a symbol from the centers of its modules: half a module beyond those of the
/// corner modules, away from the two beside them.
fn corners(at: &[Point], n: usize) -> [Point; 4] {
    outline(n, |x, y| {
        let [x, y] = [x, y].map(|v| f32_usize(v).min(n - 1));
        let [beside_x, beside_y] = [x, y].map(|v| v.clamp(1, n - 2));
        let [corner, across, along] =
            [(x, y), (beside_x, y), (x, beside_y)].map(|(x, y)| at[y * n + x]);
        [0, 1].map(|axis| 2. * corner[axis] - across[axis].midpoint(along[axis]))
    })
}
/// The symbol of one of the `seeds` on the surface that its modules show, but for those like one
/// that `failed`. Tries that read nothing use up the `budget`, of which one bullseye takes at
/// most half, so that a symbol that cannot be read leaves work for the others.
pub(super) fn recover(
    view: &View<'_>,
    seeds: &[Seed],
    support: usize,
    budget: &mut usize,
    limited: &mut bool,
    failed: &mut Vec<Grid>,
) -> Option<Detection> {
    let reserved = *budget / 2;
    for Seed { grid, .. } in seeds {
        if failed.iter().any(|other| grid.is_same(other)) {
            continue;
        }
        failed.push(*grid);
        let n = grid.n;
        for way in usize::from(n < SMOOTH)..3 {
            let work = if way == 0 { SURFACE_WORK } else { n * n };
            if *budget < reserved + work {
                *limited = true;
                continue;
            }
            *budget -= work;
            let centers = match way {
                0 => smooth(view, grid),
                1 => follow(view, grid, 0.),
                _ => follow(view, grid, TREND),
            };
            let Some(at) = centers else {
                continue;
            };
            let places: Vec<Option<usize>> = at.iter().map(|&point| view.place(point)).collect();
            let dark = |place: &Option<usize>| place.is_some_and(|i| view.image[i]);
            let bits: Vec<bool> = places.iter().map(dark).collect();
            let read = grid
                .decode(&bits)
                .or_else(|| grid.decode(&gray_bits(view.gray, n, &places, &bits)));
            if let Some(read) = read {
                *budget += work;
                let polygon = corners(&at, n);
                let format = Format::Aztec;
                return Some(Detection::from_payload(format, read, polygon, support));
            }
        }
    }
    None
}
/// Independent source-gray measurement of a corrected, otherwise unstable Rune.
pub(super) fn sample_rune(
    input: Threshold<'_>,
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
        *level = f32_usize(
            input
                .gray()
                .projected(transform, x, y)?
                .round()
                .clamp(0., 255.),
        );
        histogram[*level] += 1;
    }
    let cut = otsu_cut_or(&histogram, N * N, 128);
    let inverted = matches!(input.mode, 2 | 3 | 5 | 7);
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
        let view = View {
            image: &[],
            gray: &gray,
            size: [20, 20],
        };
        let input = Threshold { view, mode: 0 };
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

    /// Tries the grids of a symbol of which only the bullseye and the mode message are left,
    /// moved by some pixels and turned, one after the other within a budget. Returns what is
    /// left of the budget after each, and whether that was too little for one.
    fn tries<const N: usize>(mut budget: usize, places: [(f32, usize); N]) -> ([usize; N], bool) {
        use crate::multiformat::aztec_detect::{centered, upscale::tests::ROWS};
        let core = |x: usize, y: usize| {
            x.abs_diff(13).max(y.abs_diff(13)) <= CORE / 2 && ROWS[y].as_bytes()[x] == b'1'
        };
        let (gray, width) = drawn(27, core, 4., Some);
        let image: Vec<bool> = gray.iter().map(|&v| v < 128).collect();
        let view = View {
            image: &image,
            gray: &gray,
            size: [width; 2],
        };
        let input = Threshold { view, mode: 0 };
        let middle = usize_f32(width) / 2.;
        let t = [4., 0., middle, 0., 4., middle, 0., 0.];
        let modules = input.sample(CORE, &centered(&t, CORE), 0.);
        let [grid] = Grid::of(&t, &modules.expect("inside the picture"))[..] else {
            panic!("one mode message");
        };
        let (mut limited, mut failed) = (false, Vec::new());
        let left = places.map(|(moved, turned)| {
            let mut grid = grid;
            grid.t[2] += moved;
            grid.turn = (grid.turn + turned) % 4;
            let seeds = [Seed { score: 0., grid }];
            let read = recover(&view, &seeds, 1, &mut budget, &mut limited, &mut failed);
            assert!(read.is_none());
            budget
        });
        (left, limited)
    }
    /// Work of following a symbol of 27 modules once with each trend.
    const FOLLOWED: usize = 2 * 27 * 27;

    #[test]
    fn a_grid_that_read_nothing_is_not_tried_again() {
        // The grid, the one a tenth of a module beside it, the one half a module beside it and
        // the one turned by half a turn.
        let places = [(0., 0), (0.4, 0), (2., 0), (0., 2)];
        let left = [9, 9, 8, 7].map(|times| times * FOLLOWED);
        assert_eq!(tries(10 * FOLLOWED, places), (left, false));
    }

    #[test]
    fn a_symbol_that_cannot_be_read_leaves_half_of_the_budget() {
        let left = [FOLLOWED, FOLLOWED / 2];
        assert_eq!(tries(2 * FOLLOWED, [(0., 0), (2., 0)]), (left, true));
    }

    #[test]
    fn symbols_on_creased_paper_and_around_bottles_read() {
        use crate::multiformat::aztec_detect::{Policy, detect, reference_grid_tests, upscale};
        use crate::multiformat::{binarization, regions};
        let creased = |[x, y]: Point| {
            let wave = |v: f32| (v * std::f32::consts::TAU / 40.).sin();
            Some([x + wave(y), y + wave(x)])
        };
        // `bend` is the angle from the middle to the edge.
        let around = |axis: usize, side: usize, bend: f32| {
            move |mut place: Point| {
                let radius = usize_f32(side) / 2. / bend;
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
                drawn(27, compact, 6., around(0, 27, 1.15)),
                small,
                Policy::LOW,
                true,
            ),
            (
                drawn(27, compact, 4., around(1, 27, 1.15)),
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
            // Followed ring by ring, modules of two pixels go astray in a large symbol.
            (
                drawn(side, module, 2., around(0, side, 0.7)),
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
