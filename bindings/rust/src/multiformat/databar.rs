//! Independent GS1 `DataBar` Omnidirectional width/rank decoder.
//! Standard group/finder tables are referenced from Zint's BSD-licensed encoder;
//! composition enumeration and decoding here are project-owned.

use crate::Format;
use crate::multiformat::databar_tables::{OMNI_FINDERS as FINDERS, OMNI_WEIGHTS as WEIGHTS};
use crate::multiformat::linear::{MIN_MODULE, Read};
use crate::multiformat::syntax::Syntax;
use crate::multiformat::{Detection, regions};
use std::array::from_fn;
use std::sync::OnceLock;

mod characters;
mod place;
pub(crate) use characters::{
    Character, Characters, check_sum, gtin, gtin_check, match_finder, weights,
};
pub use place::ScanLine;
pub(crate) use place::{Place, bar_bounds, common_slant, outline, taller_slant};

/// The characters outside of the finders and those inside of them.
pub(crate) fn characters() -> &'static [Characters; 2] {
    static CHARACTERS: OnceLock<[Characters; 2]> = OnceLock::new();
    CHARACTERS.get_or_init(|| {
        let outside = [
            (12, 8, [161, 1]),
            (10, 6, [80, 10]),
            (8, 4, [31, 34]),
            (6, 3, [10, 70]),
            (4, 1, [1, 126]),
        ];
        let inside = [
            (5, 2, [4, 84]),
            (7, 4, [20, 35]),
            (9, 6, [48, 10]),
            (11, 8, [81, 1]),
        ];
        [
            Characters::new([8, 16], &outside, 1, 1),
            Characters::new([8, 15], &inside, 0, 0),
        ]
    })
}

/// Accepted module width of a half's two characters relative to its finder's.
/// A wider `DataBar` Expanded character (17 modules) read as one of 16 or 15
/// modules gives about 1.1, while a perspective gradient cancels out because
/// the characters lie on opposite sides of the finder.
const HALF_PITCH: std::ops::Range<f32> = 0.9..1.08;
/// The same for a half around a bottle, whose ends bend away.
const BENT_PITCH: std::ops::Range<f32> = 0.8..1.08;
/// Largest errors of the finder and of the characters of a [`flattened`] half: it is fitted
/// to what it is compared with.
const FLATTENED_ERRORS: [f32; 2] = [0.07, 0.11];
/// Largest difference between the logarithms of the module gradients of two
/// stacked halves, which lie in one perspective, when one of them was seen on
/// no more than [`WEAK_SUPPORT`] rows.
const HALF_SLOPE_DIFFERENCE: f32 = 0.1;
const WEAK_SUPPORT: usize = 2;

/// One half of a symbol. The right one is printed right to left.
struct Half {
    right: bool,
    finder: usize,
    value: u64,
    check_sum: usize,
    error: f32,
    /// Module width of the inner character over that of the outer one.
    slope: f32,
}

impl Half {
    /// The left or right half whose guard starts at the run `s`, and the run after its other
    /// guard.
    fn at(runs: &[f32], s: usize, right: bool) -> Option<(Self, usize)> {
        let end = s + if right { 25 } else { 23 };
        let r = runs.get(s..end)?;
        // The guard bars are checked before the costlier finder match.
        let finder = if right { &r[10..15] } else { &r[9..14] };
        let module = finder.iter().sum::<f32>() / 15.;
        let guard = |run: f32| (run - module).abs() <= module * 0.65;
        if !guard(r[0]) || !guard(r[r.len() - 1]) || right && !guard(r[1]) {
            return None;
        }
        let mut half = *r[1 + usize::from(right)..].first_chunk()?;
        if right {
            half.reverse();
        }
        Some((Self::new(&half, right)?, end))
    }

    /// The half of these runs: its outer character, its finder and its inner character, which
    /// is printed the other way round.
    fn new(r: &[f32; 21], right: bool) -> Option<Self> {
        let [outer, finder, inner] = [&r[..8], &r[8..13], &r[13..]].map(|r| r.iter().sum::<f32>());
        let pitch = (outer + inner) * 15. / (31. * finder);
        let slope = inner / 15. / (outer / 16.);
        let flat = || {
            // All finders end with two single modules, which hold as much with spread ink.
            let singles = (r[11] + r[12]) * 15. / finder;
            if !BENT_PITCH.contains(&pitch)
                || !(1.2..2.8).contains(&singles)
                || finder < 15. * MIN_MODULE
            {
                return None;
            }
            let (runs, found) = flattened(r)?;
            Self::read(&runs, right, found, slope, FLATTENED_ERRORS)
        };
        // The fit makes too much of the noise in the edges of some halves.
        let plain = || {
            let found = match_finder(&r[8..], &FINDERS, false)?;
            Self::read(r, right, found, slope, [0.15, f32::INFINITY])
        };
        flat().or_else(|| HALF_PITCH.contains(&pitch).then(plain)?)
    }

    fn read(
        r: &[f32; 21],
        right: bool,
        (finder, finder_error): (usize, f32),
        slope: f32,
        errors: [f32; 2],
    ) -> Option<Self> {
        if finder_error >= errors[0] {
            return None;
        }
        let [outside, inside] = characters();
        let outer: Character<8> = outside.read(r)?;
        let inner: Character<8> = inside.read(&from_fn::<_, 8, _>(|i| r[20 - i]))?;
        if outer.error.max(inner.error) >= errors[1] {
            return None;
        }
        let weights = &WEIGHTS[2 * usize::from(right)..];
        Some(Self {
            right,
            finder,
            value: outer.value as u64 * 1597 + inner.value as u64,
            check_sum: check_sum(&outer.widths, &weights[0])
                + check_sum(&inner.widths, &weights[1]),
            error: (finder_error + outer.error + inner.error) / 3.,
            slope,
        })
    }
}

/// The runs of a half in modules, as if printed flat and without spread ink, and its finder with
/// its error. The characters and the finder have known widths, which tells how the module changes
/// along the half, and the runs of the finder tell how much ink has spread into every second one.
fn flattened(r: &[f32; 21]) -> Option<([f32; 21], (usize, f32))> {
    // Modules up to the ends of the characters and of the finder.
    const ENDS: [f32; 4] = [0., 16., 31., 46.];
    let mut edges = [0.; 22];
    for (i, run) in r.iter().enumerate() {
        edges[i + 1] = edges[i] + run;
    }
    // The cubic through the ends, by divided differences.
    let x = [0, 8, 13, 21].map(|i| edges[i]);
    let first: [f32; 3] = from_fn(|i| (ENDS[i + 1] - ENDS[i]) / (x[i + 1] - x[i]));
    let second: [f32; 2] = from_fn(|i| (first[i + 1] - first[i]) / (x[i + 2] - x[i]));
    let third = (second[1] - second[0]) / (x[3] - x[0]);
    let modules = edges.map(|at| at * (first[0] + (at - x[1]) * (second[0] + (at - x[2]) * third)));
    let runs: [f32; 21] = from_fn(|i| modules[i + 1] - modules[i]);
    let sign = |i: usize| if i.is_multiple_of(2) { 1. } else { -1. };
    let alternating = |widths: [f32; 5]| -> f32 { (0..5).map(|i| sign(i) * widths[i]).sum() };
    let finder: [f32; 5] = from_fn(|i| runs[8 + i]);
    let fits = FINDERS.iter().enumerate().map(|(i, pattern)| {
        let pattern = pattern.map(f32::from);
        let module = (75. - alternating(finder)) / (75. - alternating(pattern));
        let spread = 15. * (1. - module);
        let off = |i: usize| (finder[i] - pattern[i] * module - sign(i) * spread).abs();
        (i, (0..5).map(off).sum::<f32>() / 15., module)
    });
    let (finder, error, module) = fits.min_by(|a, b| a.1.total_cmp(&b.1))?;
    let spread = 15. * (1. - module);
    let runs = from_fn(|i| runs[i] - sign(i) * spread);
    (spread.abs() <= 0.8 * module && runs.iter().all(|&run| run > 0.05))
        .then_some((runs, (finder, error)))
}

/// The finders of a symbol, as one number, for the sum of its weighted widths.
fn finders(check_sum: usize) -> usize {
    let mut finders = check_sum % 79;
    finders += usize::from(finders >= 8);
    finders + usize::from(finders >= 72)
}

/// The text of the symbol of two halves, and whether it is linked to a component of a GS1
/// Composite, if the halves belong together.
fn text(left: &Half, right: &Half) -> Option<(String, bool)> {
    const LINKED: u64 = 10_000_000_000_000;
    let value = left.value * 4_537_077 + right.value;
    (finders(left.check_sum + right.check_sum) == left.finder * 9 + right.finder
        && value < 2 * LINKED)
        .then(|| (gtin(value % LINKED), value >= LINKED))
}

/// The single-row symbol whose first bar is the run `s`.
#[inline]
pub fn decode(runs: &[f32], s: usize) -> Option<Read> {
    let r = runs.get(s..s + 45)?;
    // The guard and end runs are checked before the costlier finder matches.
    let module = r[9..14].iter().sum::<f32>() / 15.;
    if [r[0], r[43], r[44]]
        .iter()
        .any(|run| (run - module).abs() > module)
    {
        return None;
    }
    let left = Half::new(&from_fn(|i| r[1 + i]), false)?;
    let right = Half::new(&from_fn(|i| r[42 - i]), true)?;
    let (text, linked) = text(&left, &right)?;
    let error = f32::midpoint(left.error, right.error);
    Some(Read {
        syntax: Syntax::Gs1,
        linked,
        ..Read::new(Format::DataBar, text, [s, s + 45], error)
    })
}

struct Group {
    half: Half,
    /// Printed dark on light.
    dark: bool,
    place: Place,
}

/// The halves of stacked symbols.
#[derive(Default)]
pub struct Stacked {
    groups: Vec<Group>,
}

impl Stacked {
    pub fn observe(&mut self, line: ScanLine<'_>) {
        for s in 0..line.runs.len() {
            let dark = s.is_multiple_of(2) == line.first_black;
            if !dark && !line.light {
                continue;
            }
            for right in [false, true] {
                let Some((half, end)) = Half::at(line.runs, s, right) else {
                    continue;
                };
                let place = Place::new(&line, s, end);
                let known = self.groups.iter_mut().any(|group| {
                    let known = &group.half;
                    (known.right, known.value, known.finder) == (right, half.value, half.finder)
                        && group.dark == dark
                        && group.place.join(&place, line.step * 3.)
                });
                if !known && self.groups.len() < 4096 {
                    self.groups.push(Group { half, dark, place });
                }
            }
        }
    }

    /// The text of the symbol of a left and a right half, whether it is linked, and whether it
    /// is mirrored: its left half's row lies above the right half's, below when read in reverse
    /// (upside down), and the other way round mirrored.
    fn pair(left: &Group, right: &Group, step: f32) -> Option<(String, bool, bool)> {
        let (a, b) = (&left.place, &right.place);
        let [a_width, b_width] = [a, b].map(|place| place.hi - place.lo);
        // Lines at a slant to the rows meet the lower row further along.
        let below = (b.top + b.bottom - a.top - a.bottom) / 2.;
        let shift = -below * taller_slant(a, b);
        let overlap = a.hi.min(b.hi + shift) - a.lo.max(b.lo + shift);
        let width = a_width.min(b_width);
        let gap = a.top.max(b.top) - a.bottom.min(b.bottom);
        if a.reverse != b.reverse
            || left.dark != right.dark
            || overlap < width * 0.75
            || (a_width / b_width - 1.).abs() > 0.25
            || !(-step..=width / 2. + 2. * step).contains(&gap)
            || (a.support.min(b.support) <= WEAK_SUPPORT
                && (left.half.slope * right.half.slope).ln().abs() > HALF_SLOPE_DIFFERENCE)
        {
            return None;
        }
        let (text, linked) = text(&left.half, &right.half)?;
        Some((text, linked, (below > 0.) == a.reverse))
    }

    /// The strongest halves whose middle, along and across the lines, is no part of a symbol that
    /// `is_read`.
    pub(crate) fn alone(&self, is_read: impl Fn([f32; 2]) -> bool) -> Vec<Place> {
        /// More are other print that looks like halves.
        const MOST: usize = 8;
        let places = self.groups.iter().map(|group| group.place);
        let mut alone: Vec<Place> = places.filter(|place| !is_read(place.middle())).collect();
        alone.sort_by_key(|place| std::cmp::Reverse(place.support));
        alone.truncate(MOST);
        alone
    }

    pub fn finish(&self, step: f32) -> Vec<Detection> {
        let seen = self.groups.iter().filter(|group| group.place.support >= 2);
        let (rights, lefts): (Vec<_>, Vec<_>) = seen.partition(|group| group.half.right);
        let pairs = lefts
            .iter()
            .flat_map(|&a| rights.iter().map(move |&b| [a, b]));
        let mut symbols: Vec<_> = pairs
            .filter_map(|[a, b]| Some(([a, b], Self::pair(a, b, step)?)))
            .collect();
        // Mirrored pairs are taken only when no pair reads upright: a mirrored
        // image mirrors every symbol in it, while in a dense field of upright
        // symbols the left half of one can match the right half of the symbol
        // above it by checksum alone.
        if symbols.iter().any(|(_, (.., mirrored))| !mirrored) {
            symbols.retain(|(_, (.., mirrored))| !mirrored);
        }
        // Between equal symbols, each half belongs to the nearest one; dark symbols come first, as
        // their halves can also pass for light ones.
        let apart = |[a, b]: [&Group; 2]| (a.place.middle()[1] - b.place.middle()[1]).abs();
        symbols.sort_by(|&(first, _), &(second, _)| {
            let distance = || apart(first).total_cmp(&apart(second));
            second[0].dark.cmp(&first[0].dark).then_with(distance)
        });
        let mut used: Vec<&Group> = Vec::new();
        let mut out: Vec<Detection> = Vec::new();
        for ([a, b], (text, linked, _)) in symbols {
            let is_used = |half: &&Group| std::ptr::eq(*half, a) || std::ptr::eq(*half, b);
            if used.iter().any(is_used) {
                continue;
            }
            used.extend([a, b]);
            let polygon = outline(&[a.place, b.place], step);
            let center = regions::center(&polygon);
            let known = |read: &Detection| {
                (read.text == text || !a.dark) && regions::box_holds(&read.polygon, center, 0.)
            };
            if out.iter().any(known) {
                continue;
            }
            let support = a.place.support + b.place.support;
            let error = f32::midpoint(a.half.error, b.half.error);
            out.push(Detection {
                assembled_rows: true,
                linked,
                syntax: Syntax::Gs1,
                ..Detection::new(Format::DataBar, text, polygon, support, error)
            });
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn characters_of(values: [usize; 4]) -> [[u8; 8]; 4] {
        from_fn(|i| characters()[i % 2].all().nth(values[i]).unwrap())
    }

    /// The finders of a symbol of these characters, as one number.
    pub(crate) fn finders_of(values: [usize; 4]) -> usize {
        let characters = characters_of(values);
        let sums = characters.iter().zip(&WEIGHTS);
        let sums = sums.map(|(widths, weights)| check_sum(widths, weights));
        finders(sums.sum())
    }

    /// The elements in modules of the left and the right half of a symbol of these
    /// characters, each between its guards and from a bar on.
    pub(crate) fn halves_of(values: [usize; 4]) -> [Vec<u8>; 2] {
        let finders = finders_of(values);
        let [a, b, c, d] = characters_of(values);
        let turned = |widths: &[u8]| widths.iter().rev().copied().collect::<Vec<_>>();
        let [left, right] = [finders / 9, finders % 9].map(|i| &FINDERS[i]);
        [
            [&[1][..], &a, left, &turned(&b), &[1]].concat(),
            [&[1, 1][..], &d, &turned(right), &turned(&c), &[1, 1]].concat(),
        ]
    }

    /// The runs of a half or a symbol at four pixels per module, with its outer and inner
    /// characters, at these places, stretched by the given factors.
    fn stretched(widths: &[u8], parts: [&[[usize; 2]]; 2], factors: [f32; 2]) -> Vec<f32> {
        let factor = |i: usize| {
            let part = parts
                .iter()
                .position(|part| part.iter().any(|&[from, to]| (from..to).contains(&i)));
            part.map_or(1., |part| factors[part])
        };
        let runs = widths.iter().enumerate();
        runs.map(|(i, &width)| f32::from(width) * 4. * factor(i))
            .collect()
    }

    #[test]
    fn characters_have_all_values() {
        assert_eq!(
            characters().each_ref().map(|kind| kind.all::<8>().count()),
            [2841, 1597]
        );
    }

    #[test]
    fn characters_are_at_the_pitch_of_the_finder() {
        let [left, right] = halves_of([100, 200, 300, 400]);
        let row = [&left[..22], &right[2..]].concat();
        for (factors, reads) in [
            ([1., 1.], true),
            // Perspective narrows one side of the finder and widens the other.
            ([0.88, 1.12], true),
            // Two 17-module DataBar Expanded characters around a similar finder.
            ([17. / 16., 17. / 15.], false),
            // Both ends bend away, more than is accepted in the second case.
            ([0.82, 0.82], true),
            ([0.77, 0.77], false),
        ] {
            let half = stretched(&left, [&[[1, 9]], &[[14, 22]]], factors);
            assert_eq!(Half::at(&half, 0, false).is_some(), reads, "{factors:?}");
            let row = stretched(&row, [&[[1, 9], [35, 43]], &[[14, 30]]], factors);
            assert_eq!(decode(&row, 0).is_some(), reads, "{factors:?}");
        }
    }

    #[test]
    fn bent_halves_of_spread_ink_read() {
        for values in [
            [100, 200, 300, 400],
            [2840, 1596, 0, 0],
            [1500, 7, 900, 1300],
        ] {
            for (right, widths) in [false, true].into_iter().zip(halves_of(values)) {
                let half = |spread: f32, turns: [f32; 2]| {
                    // The edges in modules, then around a bottle seen between two turns.
                    let mut edges = vec![0.; widths.len() + 1];
                    for (i, &width) in widths.iter().enumerate() {
                        edges[i + 1] = edges[i] + f32::from(width);
                    }
                    let length = edges[widths.len()];
                    let place = |(i, edge): (usize, f32)| {
                        let edge = edge + if i % 2 == 0 { -spread } else { spread } / 2.;
                        let turn = turns[0] + (turns[1] - turns[0]) * edge / length;
                        10_000. * turn.to_radians().sin()
                    };
                    let places: Vec<f32> = edges.into_iter().enumerate().map(place).collect();
                    let runs: Vec<f32> = places.windows(2).map(|pair| pair[1] - pair[0]).collect();
                    Half::at(&runs, 0, right).map(|(half, _)| half.value)
                };
                let flat = half(0., [-1., 1.]);
                assert!(flat.is_some());
                for (spread, turns) in [
                    (-0.5, [-1., 1.]),
                    (0.5, [-1., 1.]),
                    (0., [-50., 50.]),
                    (0.3, [0., 60.]),
                    (0.3, [10., 62.]),
                ] {
                    assert_eq!(half(spread, turns), flat, "{right} {spread} {turns:?}");
                }
            }
        }
    }

    /// A left or right half with a check sum that fits the finders 0 and 1.
    fn group(right: bool, slope: f32, place: Place) -> Group {
        let half = Half {
            right,
            value: 100,
            check_sum: usize::from(right),
            finder: usize::from(right),
            error: 0.,
            slope,
        };
        Group {
            half,
            dark: true,
            place,
        }
    }
    /// A place 100 pixels wide.
    fn place(top: f32, height: f32, support: usize, reverse: bool) -> Place {
        Place::upright([0., 100.], [top, top + height], support, reverse)
    }

    #[test]
    fn weakly_seen_stacked_halves_must_share_one_gradient() {
        let reads = |support, slope| {
            let groups = vec![
                group(false, 1., place(0., 4., support, false)),
                group(true, slope, place(10., 4., support, false)),
            ];
            Stacked { groups }.finish(1.).len()
        };
        assert_eq!(reads(WEAK_SUPPORT, 1.), 1);
        assert_eq!(reads(WEAK_SUPPORT, 1.2), 0);
        assert_eq!(reads(WEAK_SUPPORT + 1, 1.2), 1);
    }

    #[test]
    fn stacked_halves_far_apart_belong_to_two_symbols() {
        let reads = |gap: f32| {
            let groups = vec![
                group(false, 1., place(0., 60., 9, false)),
                group(true, 1., place(60. + gap, 60., 9, false)),
            ];
            Stacked { groups }.finish(1.).len()
        };
        assert_eq!(reads(6.), 1);
        assert_eq!(reads(70.), 0);
    }

    #[test]
    fn stacked_halves_pair_mirrored_only_without_upright_pairs() {
        // The tops of the reads' outlines, for the tops of left and right halves.
        let reads = |lefts: &[f32], rights: &[f32], reverse| {
            let groups = [(false, lefts), (true, rights)].into_iter();
            let groups = groups.flat_map(|(right, tops)| {
                tops.iter()
                    .map(move |&top| group(right, 1., place(top, 4., 3, reverse)))
            });
            let groups = groups.collect();
            let reads = Stacked { groups }.finish(1.);
            reads
                .iter()
                .map(|read| read.polygon[0][1])
                .collect::<Vec<_>>()
        };
        // Upright, upside down, and mirrored either way when alone.
        assert_eq!(reads(&[0.], &[10.], false), [-0.5]);
        assert_eq!(reads(&[10.], &[0.], true), [-0.5]);
        assert_eq!(reads(&[10.], &[0.], false), [-0.5]);
        assert_eq!(reads(&[0.], &[10.], true), [-0.5]);
        // A left half between the right half of its own symbol and that of the
        // symbol above pairs only with its own.
        assert_eq!(reads(&[10.], &[0., 20.], false), [9.5]);
        assert_eq!(reads(&[10.], &[0., 20.], true), [-0.5]);
        // Nor does a mirrored pair elsewhere read beside an upright one.
        assert_eq!(reads(&[0., 1010.], &[10., 1000.], false), [-0.5]);
    }

    #[test]
    fn slanted_halves_pair_and_outline_along_the_bars() {
        // Rows tilted by twenty-five degrees against the lines: each line meets
        // them further along the lower it lies.
        let slant = 25_f32.to_radians().tan();
        let slanted = |top: f32| {
            let at = |y: f32| [y * slant, 100. + y * slant];
            Place {
                first: at(top),
                last: at(top + 40.),
                lo: at(top)[0],
                hi: at(top + 40.)[1],
                ..place(top, 40., 9, false)
            }
        };
        // Unshifted, the rows overlap along the lines by less than three quarters.
        let [upper, lower] = [slanted(0.), slanted(85.)];
        assert!(upper.hi - lower.lo < 0.75 * (upper.hi - upper.lo));
        let groups = vec![group(false, 1., upper), group(true, 1., lower)];
        let reads = Stacked { groups }.finish(2.);
        assert_eq!(reads.len(), 1);
        let p = reads[0].polygon;
        for i in 0..4 {
            let [x, y] = [p[(i + 1) % 4][0] - p[i][0], p[(i + 1) % 4][1] - p[i][1]];
            // Each edge runs along the bars or across them, within the half
            // degree that the slant is shrunk toward upright.
            assert!(
                (x - y * slant).abs() < 1e-2 * x.hypot(y)
                    || (x * slant + y).abs() < 1e-2 * x.hypot(y)
            );
        }
    }
}
