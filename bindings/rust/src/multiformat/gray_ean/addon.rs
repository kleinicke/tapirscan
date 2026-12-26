//! The add-on of two or five digits behind an EAN or UPC symbol that is read. The fit of that
//! symbol tells where the modules behind it lie, how far the edges of bars are spread and how
//! dark bars are. So the gray levels behind it are compared with those that each add-on would
//! give there.
use super::{
    Costs, Edges, Geometry, Light, Modules, Number, QUIET, Reader, SETS, SUB, Set, State, Symbol,
    TAU, Trial, cheapest, chosen, digit, place, set_a, set_b, spread, upce_parities,
};
use crate::Format;
use crate::multiformat::blur::sample;
use crate::multiformat::ground::on_paper;
use crate::multiformat::linear::PARITY;
use crate::multiformat::numeric::{usize_f32, usize_f64};
use std::array::from_fn;
use std::iter::once;
use std::ops::{Range, RangeInclusive};

/// The sets of the digits of a five-digit add-on for each value of its check. Bit 4 stands for
/// the first digit and is 1 for set B.
const EAN5_PARITY: [u8; 10] = [24, 20, 18, 17, 12, 6, 3, 10, 9, 5];
/// Quarters of a module between the symbol and its add-on.
const GAPS: RangeInclusive<usize> = 18..=64;
/// Modules of a row beyond both ends of the symbol: the widest gap, five digits and the light
/// behind them are 66 modules wide, and wider where they are nearer than the symbol.
const REACH: f64 = 80.;
/// Modules of the light behind an add-on that may lie outside the picture. With 2, the first two
/// digits of five that the picture cuts off read as an add-on of two.
const OUTSIDE: f32 = 1.5;
/// How light the paper behind the symbol is follows from the symbol, which counts as much as 10
/// modules, and from the add-on itself. If the symbol counts less, other bars pass as an add-on
/// in uneven light; if it counts more, an add-on in a shadow is not read.
const PAPER: f32 = 10.;
/// The limits below are for a misfit that is 0 where the row shows exactly what an add-on would
/// give and 1 where it shows as little of it as blank paper.
///
/// Digits are looked for only where the guard bars fit this well, which saves most of the work.
const GUARD: f32 = 0.7;
/// The worst digit must fit, not only all of them in the mean, as the mean hardly shows that one
/// digit is cut off or covered. In a blurred row other bars look more like digits, so this is the
/// limit for the misfit times the blur in modules. Less blur than `SHARP` counts as `SHARP`.
const PART: f32 = 0.18;
const SHARP: f32 = 0.6;
/// The second best add-on must fit so many times worse than the best, or a damaged one reads as
/// another.
const LEAD: f32 = 1.7;
/// Steps by which an add-on is moved until it fits best, in modules, and the most rounds with
/// each. The longest search in 1,192 drawn pictures took 35.
const STEPS: [f32; 2] = [0.12, 0.06];
const ROUNDS: usize = 40;

/// An add-on: how many digits it has, and these and their sets as those of a symbol.
#[derive(Clone, Copy, PartialEq)]
struct AddOn {
    count: usize,
    number: Number,
}

/// Where an add-on lies: how many modules its middle is off the place right behind the symbol,
/// its ends are off those around the middle, and its middle is off the one between the ends; and
/// how much of the symbol's bend ends with the symbol, 0 or 1.
type Place = [f32; 4];

/// Modules before digit `i` of an add-on, and to where its last digit ends.
const fn before(i: usize) -> usize {
    4 + 9 * i
}
const fn width(count: usize) -> usize {
    before(count) - 2
}

/// The sample where `module` of an add-on begins.
const fn first(module: usize) -> usize {
    (QUIET + module) * SUB
}

/// The bars that every add-on of `count` digits has: `1011`, and `01` between digits.
fn frame(count: usize) -> Modules {
    (1..count).fold(0b1101, |bits, i| bits | 1 << (before(i) - 1))
}

impl AddOn {
    fn modules(self) -> Modules {
        (0..self.count).fold(frame(self.count), |bits, i| {
            let from_last = self.count - 1 - i;
            let is_b = self.number >> SETS >> from_last & 1 == 1;
            let set = if is_b { set_b } else { set_a };
            bits | set(digit(self.number, from_last)) << before(i)
        })
    }

    fn text(self) -> String {
        let digits = (0..self.count).rev().map(|i| digit(self.number, i));
        digits.map(|v| v.to_string()).collect()
    }
}

/// The sum of the squares of what `seen` differs from `drawn`.
fn off(seen: &[f32], drawn: &[f32]) -> f32 {
    seen.iter().zip(drawn).map(|(s, d)| (s - d) * (s - d)).sum()
}

/// A row of gray levels in the direction in which the symbol reads, with the fit of the symbol.
struct Row {
    dark: Vec<f32>,
    symbol: Geometry,
    edges: Edges,
    /// How light the paper is at the end of the symbol, and how much lighter each module.
    paper: [f32; 2],
    /// The part of that light that bars take away.
    contrast: f32,
    /// In modules, at least [`SHARP`].
    blur: f32,
}

impl Row {
    /// The fit of `number` to `dark`, whose bars lie about between the samples `inner`.
    fn new(symbol: Symbol, number: Number, dark: &[f32], inner: [f32; 2]) -> Option<Self> {
        /// Steps of the first tilts, a module apart in the middle, and the first bends, without
        /// which the fit of a symbol around a can may stop too early.
        const TILTS: usize = 20;
        const BENDS: [f32; 2] = [0., 2.];
        let last = usize_f32(dark.len() - 1);
        let mut rows = [dark.to_vec(), dark.to_vec()];
        rows[1].reverse();
        let readers = rows.each_ref().map(|dark| Reader { symbol, dark });
        let start = State {
            left: inner[0],
            right: inner[1],
            tau: 0.,
            curve: [0.; 2],
            sigma: 0.6,
            growth: 0.,
            // The second bend that this would fit is not sure enough to go on behind the symbol.
            traced: false,
        };
        let drawn = readers[0].draw(number, start);
        let trial = |(step, bend, reversed): (usize, f32, bool)| {
            let [left, right] = if reversed {
                [last - inner[1], last - inner[0]]
            } else {
                inner
            };
            let tau = TAU * (2. * usize_f32(step) / usize_f32(TILTS) - 1.);
            let state = State {
                left,
                right,
                tau,
                curve: [bend, 0.],
                ..start
            };
            let seen = readers[usize::from(reversed)].observe(state);
            Trial {
                state,
                reversed,
                light: Light::even(&drawn, &seen),
                seen,
                uneven: false,
                number,
                lead: 0.,
                short: 0.,
                settled: false,
            }
        };
        let mut best = (0..=TILTS)
            .flat_map(|step| BENDS.map(|bend| (step, bend)))
            .flat_map(|(step, bend)| [false, true].map(|reversed| (step, bend, reversed)))
            .map(trial)
            .min_by(|a, b| a.light.residual.total_cmp(&b.light.residual))?;
        let reader = &readers[usize::from(best.reversed)];
        reader.refine(&mut best);
        let State { sigma, growth, .. } = best.state;
        let modules = usize_f32(symbol.modules());
        let (gain, base) = best.light.at(0.5);
        // Behind the symbol the light is expected to change half as fast as in its second half.
        // As fast is wrong beside a spot of light or a shadow, no change in light that falls evenly.
        let light = reader.light(true, number, best.state, &best.seen);
        let [middle, end] = [0.5, 1.].map(|t| light.at(t).1);
        Some(Self {
            symbol: Geometry::new(best.state, modules),
            edges: Edges::new(sigma, growth),
            paper: [
                255. - end,
                (middle - end) / (modules + usize_f32(2 * QUIET)),
            ],
            contrast: gain / (255. - base),
            blur: sigma.max(SHARP),
            dark: reader.dark.to_vec(),
        })
    }

    /// By how many modules a place so many modules behind the symbol moves if the bend of the
    /// symbol goes on there.
    fn bend(&self, behind: f32) -> f32 {
        let share = behind / self.symbol.modules;
        self.symbol.curve[0] * share * share * (12. + 8. * share)
    }

    /// The sample so many modules behind the symbol. A label around a can bends on there, and
    /// one on a bottle with flat sides goes on `straight`.
    fn at(&self, behind: f32, straight: f32) -> f32 {
        let Geometry { left, right, .. } = self.symbol;
        let pitch = (right - left) / self.symbol.modules;
        self.symbol.at(self.symbol.modules + behind) + pitch * straight * self.bend(behind)
    }

    /// How dark the row is where an add-on would lie: 0 for paper and 1 for ink. This needs the
    /// light of the paper there. The symbol tells what to expect, and the samples `known`, whose
    /// darkness must be as `drawn`, correct this level and its slope.
    fn seen(&self, drawn: &[f32], known: &[Range<usize>], at: Place) -> Option<Vec<f32>> {
        let half = usize_f32(drawn.len() / SUB - 2 * QUIET) / 2.;
        let [aside, wider, bent, straight] = at;
        let module = |i| {
            let off = place(i) / half - 1.;
            place(i) + aside + wider * off + bent * (1.5 * off * off - 0.5)
        };
        let mut seen = Vec::with_capacity(drawn.len());
        sample(
            &self.dark,
            drawn.len(),
            |i| self.at(module(i), straight),
            &mut seen,
        );
        let paper = |i| self.paper[0] + self.paper[1] * module(i);
        let across = |i| 2. * usize_f32(i) / usize_f32(drawn.len() - 1) - 1.;
        // As if the paper at both ends were seen as light as the symbol tells.
        let weight = PAPER * usize_f32(SUB);
        let mut sums = [weight, 0., weight, 0., 0.];
        for i in known.iter().cloned().flatten() {
            let light = 1. - self.contrast * drawn[i];
            let [one, other] = [light, light * across(i)];
            let more = 255. - seen[i] - light * paper(i);
            let terms = [
                one * one,
                one * other,
                other * other,
                one * more,
                other * more,
            ];
            sums.iter_mut()
                .zip(terms)
                .for_each(|(sum, term)| *sum += term);
        }
        let [aa, ab, bb, a, b] = sums;
        let whole = aa * bb - ab * ab;
        let [more, rise] = [(a * bb - b * ab) / whole, (b * aa - a * ab) / whole];
        for (i, seen) in seen.iter_mut().enumerate() {
            let paper = paper(i) + more + rise * across(i);
            if paper < 1. {
                return None;
            }
            *seen = (1. - (255. - *seen) / paper) / self.contrast;
        }
        Some(seen)
    }

    /// The add-ons of `count` digits that fit best at one of the places tried.
    fn likely(&self, count: usize) -> Vec<(AddOn, Place)> {
        let bits = frame(count);
        let mut drawn = vec![0.; first(width(count) + QUIET)];
        self.edges.draw(bits, 0, &mut drawn);
        // Where no digit is.
        let ends = (1..count).map(|i| first(before(i))).chain([drawn.len()]);
        let frame: Vec<_> = once(0..first(before(0)))
            .chain((1..).zip(ends).map(|(i, end)| first(before(i) - 2)..end))
            .collect();
        let sets = [set_a, set_b].map(|set| Set::new(&self.edges, set, bits, 0..count, before));
        let gaps = GAPS.map(|quarters| usize_f32(quarters) / 4.);
        let last = usize_f32(self.dark.len() - 1);
        let whole = usize_f32(width(count) + QUIET);
        // Whether the bend goes on hardly matters where it moves the end behind a usual gap by less
        // than a module.
        let bends = self.bend(9. + whole) > 1.;
        let ways = if bends { &[0., 1.][..] } else { &[0.] };
        // The digits lie closer together or further apart than the fit of the symbol tells.
        let widths = [-1.2, 0., 1.2];
        let places = gaps.flat_map(|gap| ways.iter().map(move |&straight| (gap, straight)));
        let mut found: Vec<(f32, (AddOn, Place))> = Vec::new();
        for (gap, straight) in places {
            for wider in widths {
                let at = [gap + wider, wider, 0., straight];
                if self.at(gap + 2. * wider + whole - OUTSIDE, straight) > last {
                    continue;
                }
                let Some(seen) = self.seen(&drawn, &frame, at) else {
                    continue;
                };
                let misfit = |part: &Range<usize>| off(&seen[part.clone()], &drawn[part.clone()]);
                if misfit(&frame[0]) > GUARD * spread(&drawn[frame[0].clone()]) {
                    continue;
                }
                let rest: f32 = frame.iter().map(misfit).sum();
                let [a, b] = sets.each_ref().map(|set| -> Vec<Costs> {
                    (0..count)
                        .map(|i| set.costs(i, &seen[first(before(i))..]))
                        .collect()
                });
                let mut add = |cost: f32, digits: Number, parity: u8| {
                    let number = digits | Number::from(parity) << SETS;
                    let misfit = rest + cost * usize_f32(7 * SUB);
                    found.push((misfit, (AddOn { count, number }, at)));
                };
                if count == 2 {
                    for value in 0..100_u8 {
                        let (digits, parity) = ([value / 10, value % 10], value % 4);
                        let costs = chosen(parity << 4, &a, &b).zip(digits);
                        let cost = costs.map(|(costs, v)| costs[usize::from(v)]).sum();
                        add(cost, Number::from(digits[0] << 4 | digits[1]), parity);
                    }
                } else {
                    for (check, parity) in EAN5_PARITY.into_iter().enumerate() {
                        let digits = chosen(parity << 1, &a, &b).zip([3, 9, 3, 9, 3]);
                        for (cost, number) in cheapest(digits, f32::INFINITY)[check] {
                            add(cost, number, parity);
                        }
                    }
                }
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        // The second one is what the first must beat when both are moved to where they fit.
        let mut best: Vec<(AddOn, Place)> = Vec::new();
        for (_, new) in found {
            if best.len() < 2 && best.iter().all(|b| b.0 != new.0) {
                best.push(new);
            }
        }
        best
    }

    /// The part of the variation of `add_on` that this row does not show, with its bars moved
    /// until it is least, in the mean and for the digit with the most.
    fn misfit(&self, add_on: AddOn, mut at: Place) -> [f32; 2] {
        let AddOn { count, .. } = add_on;
        let mut drawn = vec![0.; first(width(count) + QUIET)];
        self.edges.draw(add_on.modules(), 0, &mut drawn);
        let whole = 0..drawn.len();
        let known = [whole.clone()];
        let each = spread(&drawn) / usize_f32(drawn.len());
        let share = |seen: &[f32], part: Range<usize>| {
            off(&seen[part.clone()], &drawn[part.clone()]) / usize_f32(part.len()) / each
        };
        let misfit = |at| {
            let seen = self.seen(&drawn, &known, at);
            seen.map_or(1., |seen| share(&seen, whole.clone()))
        };
        let mut least = misfit(at);
        // A bend of their own is seen along five digits only.
        let ways = if count == 2 { 2 } else { 3 };
        for step in STEPS {
            for _ in 0..ROUNDS {
                let mut moved = false;
                for (way, step) in (0..ways).flat_map(|way| [(way, step), (way, -step)]) {
                    let to = from_fn(|i| if i == way { at[i] + step } else { at[i] });
                    let new = misfit(to);
                    if new < least {
                        (at, least, moved) = (to, new, true);
                    }
                }
                if !moved {
                    break;
                }
            }
        }
        let starts = (0..count).map(|i| first(before(i)));
        let ends: Vec<_> = once(0)
            .chain(starts)
            .chain([first(width(count)), drawn.len()])
            .collect();
        let worst = self.seen(&drawn, &known, at).map_or(1., |seen| {
            let parts = ends.windows(2).map(|ends| share(&seen, ends[0]..ends[1]));
            parts.fold(0., f32::max)
        });
        [least, worst]
    }

    /// The digits of the add-on that is behind the symbol beyond doubt.
    fn read(&self) -> Option<String> {
        let mut found: Vec<_> = [2, 5]
            .into_iter()
            .flat_map(|count| self.likely(count))
            .map(|(add_on, at)| (self.misfit(add_on, at), add_on))
            .collect();
        found.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
        let [([misfit, worst], best), ([next, _], _), ..] = found[..] else {
            return None;
        };
        (worst * self.blur <= PART && next >= LEAD * misfit).then(|| best.text())
    }
}

/// The add-on behind the symbol of `format` that shows `text`. `row` gives the gray levels of a
/// row with so many lengths of the symbol beyond both its ends, and between which samples its
/// bars lie.
pub(crate) fn read(
    format: Format,
    text: &str,
    row: impl FnOnce(f64) -> Option<(Vec<f32>, [f32; 2])>,
) -> Option<String> {
    let (symbol, number) = symbol(format, text)?;
    let (gray, inner) = row(REACH / usize_f64(symbol.modules()))?;
    let mut dark: Vec<f32> = gray.iter().map(|v| 255. - v).collect();
    Row::new(symbol, number, &dark, inner)?.read().or_else(|| {
        // A label on dark ground ends the row as the edge of the picture does.
        let [left, right] = on_paper(&mut dark, inner);
        if left.is_none() && right.is_none() {
            return None;
        }
        let start = left.map_or(0, |paper| paper.start);
        let end = right.map_or(dark.len(), |paper| paper.end);
        let inner = inner.map(|end| end - usize_f32(start));
        Row::new(symbol, number, &dark[start..end], inner)?.read()
    })
}

/// The symbol that shows `text`, and its digits.
fn symbol(format: Format, text: &str) -> Option<(Symbol, Number)> {
    let digits: Vec<u8> = text.bytes().map(|b| b & 15).collect();
    let (symbol, sets, digits) = match (format, &digits[..]) {
        (Format::Ean13, [first, rest @ ..]) => {
            (Symbol::Ean13, *PARITY.get(usize::from(*first))?, rest)
        }
        (Format::Upca, all) => (Symbol::Ean13, 0, all),
        (Format::Ean8, all) => (Symbol::Ean8, 0, all),
        (Format::Upce, [system, rest @ .., check]) => (
            Symbol::Upce,
            upce_parities().nth(usize::from(10 * system + check))?,
            rest,
        ),
        _ => return None,
    };
    let number = digits.iter().fold(0, |sum, &d| sum << 4 | Number::from(d));
    let number = number | Number::from(sets) << SETS;
    (digits.len() == symbol.count()).then_some((symbol, number))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::numeric::f32_usize;

    const EAN13: &str = "10100011010100111010111101111010001001011001101010100001010000101000010111010010000101100110101";
    const UPCA: &str = "10100011010011001001001101111010100011011000101010101000010001001001000111010011100101001110101";
    const EAN8: &str = "1010111011011110101100010011001010101000010100111010000101000100101";
    const UPCE: &str = "101001110100100110111001001101101011110011001010101";
    const TWO: &str = "10110011001010010011";
    const FIVE: &str = "10110110001010011001010011011010111101010011101";

    /// Samples per module, and light modules before the symbol.
    const PITCH: usize = 4;
    const BEFORE: usize = 10;

    /// The gray levels of a row that shows `modules` blurred by a box of 1.75 modules, twice, on
    /// paper as light as `paper` tells for each module.
    fn row(modules: &str, paper: impl Fn(f32) -> f32) -> Vec<f32> {
        let bars = modules.bytes().map(|m| if m == b'1' { 0.25 } else { 1. });
        let mut row: Vec<f32> = bars.flat_map(|light| [light; PITCH]).collect();
        for _ in 0..2 {
            row = (0..row.len())
                .map(|i| {
                    let around = &row[i.saturating_sub(3)..(i + 4).min(row.len())];
                    around.iter().sum::<f32>() / usize_f32(around.len())
                })
                .collect();
        }
        let shaded = row.into_iter().enumerate();
        shaded
            .map(|(i, light)| light * paper(usize_f32(i / PITCH)))
            .collect()
    }

    /// A symbol with `gap` light modules and `behind` after it, and as many light ones around.
    fn label(symbol: &str, gap: usize, behind: &str) -> String {
        let [around, gap] = [BEFORE, gap].map(|n| "0".repeat(n));
        format!("{around}{symbol}{gap}{behind}{around}")
    }

    /// Reads the add-on of the EAN-13 in `row`.
    fn add_on(row: &[f32]) -> Option<String> {
        let ends = [BEFORE, BEFORE + EAN13.len()].map(|m| usize_f32(m * PITCH));
        read(Format::Ean13, "4006381333931", |_| {
            Some((row.to_vec(), ends))
        })
    }

    #[test]
    fn add_ons_of_every_format_read_in_both_directions() {
        for (format, text, symbol) in [
            (Format::Ean13, "4006381333931", EAN13),
            (Format::Upca, "012345678905", UPCA),
            (Format::Ean8, "73513537", EAN8),
            (Format::Upce, "04252614", UPCE),
        ] {
            for (behind, expected) in [(TWO, "12"), (FIVE, "51234")] {
                let mut row = row(&label(symbol, 7, behind), |_| 210.);
                // The outline cuts off a module at one end and has one more at the other.
                let mut ends =
                    [BEFORE + 1, BEFORE + symbol.len() + 1].map(|m| usize_f32(m * PITCH));
                for _ in 0..2 {
                    let read = read(format, text, |_| Some((row.clone(), ends)));
                    assert_eq!(read.as_deref(), Some(expected), "{format}");
                    row.reverse();
                    ends = [ends[1], ends[0]].map(|end| usize_f32(row.len() - 1) - end);
                }
            }
        }
    }

    #[test]
    fn add_ons_read_at_all_documented_gaps_and_in_falling_light() {
        for gap in [5, 10, 16] {
            let label = label(EAN13, gap, FIVE);
            // From 220 before the symbol to 110 behind the add-on.
            let share = |module| module / usize_f32(label.len());
            let row = row(&label, |module| 220. - 110. * share(module));
            assert_eq!(add_on(&row).as_deref(), Some("51234"), "{gap}");
        }
        for gap in [3, 18] {
            assert_eq!(
                add_on(&row(&label(EAN13, gap, FIVE), |_| 210.)),
                None,
                "{gap}"
            );
        }
    }

    #[test]
    fn an_add_on_tilted_away_reads() {
        // Its last module is less than half as wide as the first one of the symbol.
        let flat = row(&label(EAN13, 9, TWO), |_| 210.);
        let last = usize_f32(flat.len() - 1);
        let tilt = 0.6;
        let near = |share: f32| share / (1. + tilt * (1. - share));
        let tilted: Vec<f32> = (0..flat.len())
            .map(|i| flat[f32_usize(near(usize_f32(i) / last) * last)])
            .collect();
        let end = |module: usize| {
            let share = usize_f32(module * PITCH) / last;
            share * (1. + tilt) / (1. + tilt * share) * last
        };
        let ends = [end(BEFORE), end(BEFORE + EAN13.len())];
        let read = read(Format::Ean13, "4006381333931", |_| Some((tilted, ends)));
        assert_eq!(read.as_deref(), Some("12"));
    }

    #[test]
    fn add_ons_behind_a_bent_symbol_read_whether_the_bend_goes_on_or_not() {
        let flat = row(&label(EAN13, 9, TWO), |_| 210.);
        let end = usize_f32(EAN13.len());
        // Where a module lies: the ones at the ends of the symbol are narrower than in its middle.
        let place = |module: f32, straight: bool| {
            let behind = (module / end - 1.).max(-module / end).max(0.);
            let u = 2. * module / end - 1.;
            let bent = 3. * u * (1. - u * u);
            let on = 3. * behind * behind * (12. + 8. * behind);
            module + bent + if straight { on.copysign(u) } else { 0. }
        };
        for straight in [false, true] {
            let modules = (0..flat.len()).map(|i| usize_f32(i) / 4. - usize_f32(BEFORE));
            let places: Vec<f32> = modules.map(|module| place(module, straight)).collect();
            let bent: Vec<f32> = (0..flat.len())
                .map(|i| usize_f32(i) / 4. - usize_f32(BEFORE))
                .map(|at| {
                    flat[places
                        .partition_point(|&place| place < at)
                        .min(flat.len() - 1)]
                })
                .collect();
            assert_eq!(add_on(&bent).as_deref(), Some("12"), "{straight}");
        }
    }

    #[test]
    fn other_bars_behind_a_symbol_are_no_add_on() {
        for behind in [
            "",
            // Behind the guard of an add-on.
            "1011011100100101101011",
            // The add-on 51234 with its last digit in the other set.
            "10110110001010011001010011011010111101010100011",
            // Its first digits alone, with the bar that separates the third one.
            &FIVE[..22],
            &FIVE[..31],
            EAN8,
        ] {
            assert_eq!(
                add_on(&row(&label(EAN13, 9, behind), |_| 210.)),
                None,
                "{behind}"
            );
        }
    }

    #[test]
    fn rows_without_the_symbol_read_nothing() {
        let [ink, blank] = [0., 210.].map(|v| vec![v; (2 * BEFORE + EAN13.len()) * PITCH]);
        let inverted = row(&label(EAN13, 9, TWO), |_| 210.)
            .iter()
            .map(|v| 255. - v)
            .collect();
        for row in [ink, blank, inverted] {
            assert_eq!(add_on(&row), None);
        }
    }

    #[test]
    fn an_add_on_must_lie_in_the_picture_and_on_the_label_with_half_the_light_behind_it() {
        for (behind, digits) in [(TWO, "12"), (FIVE, "51234")] {
            let whole = row(&label(EAN13, 9, behind), |_| 210.);
            for (light, expected) in [(2, Some(digits)), (1, None)] {
                let mut cut = whole[..whole.len() - (BEFORE - light) * PITCH].to_vec();
                assert_eq!(add_on(&cut).as_deref(), expected, "{light}");
                cut.extend([30.; 30 * PITCH]);
                assert_eq!(
                    add_on(&cut).as_deref(),
                    expected,
                    "{light} before dark ground"
                );
            }
        }
    }
}
