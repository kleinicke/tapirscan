//! EAN-13 (with UPC-A), EAN-8 and UPC-E read from gray levels: the whole symbol is drawn
//! with blurred bars and compared with the row, so blur that merges the bars, or modules
//! under a pixel wide, do not matter as they do to a threshold.
//!
//! The guard bars alone place the symbol, for an EAN-13 also a [`path`] through its digits.
//! The digits that fit best and pass the check digit are then refined together with the
//! symbol's ends, perspective, bends, blur and bar growth. A read needs the whole symbol to
//! fit, the digits to lead every other number that passes the check, hardly any number that
//! fails it to fit better, and no other placement to fit nearly as well with another number.
//! A symbol that hardly misfits is read again in a light that changes along it, as on
//! creased or shaded packages.
use crate::multiformat::blur::{System, bell, dot, interpolate, phi, sample};
use crate::multiformat::light::{COARSE, FINE, Light};
use crate::multiformat::linear::{PARITY, UPC_PARITY, is_shortest_upce};
use crate::multiformat::numeric::{f32_usize, usize_f32};
use std::ops::{Range, RangeInclusive};
use std::sync::OnceLock;

mod path;

/// Samples per module.
const SUB: usize = 2;
/// Blurs tried for the guard bars, in modules, each only where the one before fits.
const SIGMAS: [f32; 3] = [0.75, 0.45, 1.15];
/// The most by which bars are wider or narrower than drawn, in modules.
const GROWTH: f32 = 0.5;
/// Parts of other codes and codes with wide or narrow bars imitate the short symbols: one
/// must fit with a residual below this or have less growth, and in a part of its box both and
/// no more blur than this.
const CLOSE: f32 = 0.08;
const SHORT_GROWTH: f32 = 0.35;
const SHORT_BLUR: f32 = 1.4;
/// A symbol curved by more modules than this must lead this many times as clearly: hidden
/// bars bend the fit towards other digits. So must a UPC-E of number system 1, of which there
/// are hardly any.
const BENT: f32 = 1.;
const CLEARER: f32 = 3.;
/// The greatest darkness behind a UPC-E of number system 1, between that of the ground and of
/// the bars.
const SHADE: f32 = 0.1;
/// Changes between light and dark along a symbol, in shares of its edges, most of which
/// strong blur hides and to which noise adds, and the least change that counts, in shares of
/// the contrast of the box.
const CHANGES: RangeInclusive<f32> = 0.32..=1.15;
const CHANGE: f32 = 0.05;
/// Changes along the row of a label on dark ground, in shares of the edges of its symbol.
const WHOLE: RangeInclusive<f32> = 0.8..=1.4;
/// Light modules beyond both ends that count in the fit.
const QUIET: usize = 3;
const _: () = assert!(ASTRAY <= QUIET);
/// The search for the ends of a symbol around those of a box, around those of bars between two
/// gaps, and around those of a part of a box between two light gaps (see [`parts`]).
const BOX: Search = Search {
    reach: 0.25,
    least: 0.6,
    part: false,
};
const BARS: Search = Search { least: 0.8, ..BOX };
const PART: Search = Search {
    reach: 0.1,
    least: 0.85,
    part: true,
};
/// Parts tried, their lengths in boxes, the least width of the gaps at their ends in modules,
/// and how far the light gaps lie above the darkest level.
const PARTS: usize = 3;
const LENGTHS: RangeInclusive<f32> = 0.3..=1.5;
const GAP: f32 = 7.;
const LIGHT: f32 = 0.6;
/// Placements of the guard bars tried, their least distance in modules, the largest residual
/// of the guard bars, and how many of the placements are refined.
const PLACEMENTS: usize = 12;
const APART: f32 = 2.;
const MAX_GUARDS: f32 = 0.8;
const REFINED: usize = 4;
/// Modules by which the middle guard bars may lie off the middle of the ends in a symbol
/// seen at an angle, and what each adds to the residual: without it, bars of the digits
/// replace the true ones.
const MIDDLE: usize = 4;
const ASIDE: f32 = 0.03;
/// Modules by which the digits may lie to either side of the places that a placement gives
/// them, and what the square of each module costs by which a digit lies further off than the
/// one before.
const ASTRAY: usize = 3;
const STIFF: f32 = 0.028;
/// The most of their cost in place that digits moved so may still have: thin bars seem to lie
/// a little off, too.
const WORTH: f32 = 0.9;
/// Rounds of the refinement; each but the first halves the placements left, down to two.
const ROUNDS: usize = 10;
/// The largest residual before, after the first and after a later round that can still become
/// a read: of a symbol in its box and of one in a part of it, EAN-13 first.
const HOPE: [[[f32; 3]; 2]; 2] = [
    [[0.47, 0.33, RESIDUAL], [0.42, 0.36, RESIDUAL]],
    [[0.4, 0.27, 0.22], [0.4, 0.3, 0.1]],
];
/// Steps of a refinement at most, and the share of the residual that one must save for
/// the next.
const STEPS: usize = 6;
const LEAST_GAIN: f32 = 0.02;
const DAMPING: f32 = 0.01;
/// The most that the bars of a symbol on a cylinder lie outside their even places, about
/// 2.5 times as many modules, and the most of a second bend: more would turn the modules at
/// the ends around.
const CURVE: [f32; 2] = [6., 2.];
const BLUR: RangeInclusive<f32> = 0.25..=2.5;
const TAU: f32 = 10.;
/// The largest residual of a read, and the least lead of one that fits exactly.
const RESIDUAL: f32 = 0.25;
const LEAST_LEAD: f32 = 0.005;
/// How much neighbouring gains and bases of uneven light are drawn together.
const TIES: [f32; 2] = [0.05; 2];
/// The share of the least lead from which on an EAN-13 is a doubtful read, and the largest
/// residual of one.
const DOUBTFUL: f32 = 0.5;
const DOUBTFUL_RESIDUAL: f32 = 0.1;
/// The largest residual of a symbol in uneven light before its refinement.
const UNEVEN: f32 = 0.12;
/// How much better than the read a number that fails the check may fit, in leads.
const MAX_SHORT: f32 = 0.1;
/// The misfit of the worst digit in leads and in misfits of the middle one from which on a
/// covered or shifted stretch of the row, rather than noise, has chosen it: sooner in a short
/// symbol, whose other digits leave more numbers to choose from, in a doubtful one, as a cover
/// is the same in all rows, and in one placed by a path, which bends around a cover. Then the
/// same in uneven light, which hides part of a cover.
const WORST: [[[f32; 2]; 2]; 2] = [[[0.7, 5.], [0.5, 3.]], [[0.5, 0.], [0.35, 0.]]];
/// The largest misfit of a damaged digit in leads, and of the next worst one in leads and in
/// misfits of the middle one. Two damaged digits may both be read as others.
const DAMAGED: f32 = 1.2;
const NEXT: f32 = 0.15;
const NEXT_MIDDLES: f32 = 10.;
/// Modules of a stretch that a cover may hide, and the least share of their contrast that its
/// bars must have: the check digit alone does not settle digits that nothing shows.
const BLANK: usize = 10;
const FADED: f32 = 0.1;
/// The largest misfit of the guard bars of a short symbol, which parts of longer codes and the
/// negative of a UPC-E have in part only.
const ENDS: f32 = 0.055;
/// How much larger the residual of another number at the other placement kept must be.
const RIVAL: f32 = 1.3;
/// Costs of numbers above the least within which the two cheapest are searched first.
const SPARE: f32 = 0.05;

/// Dark modules of the digits in number set A, the first in the highest bit. Set C
/// inverts them and set B mirrors set C.
const SET_A: [u8; 10] = [
    0b000_1101, 0b001_1001, 0b001_0011, 0b011_1101, 0b010_0011, 0b011_0001, 0b010_1111, 0b011_1011,
    0b011_0111, 0b000_1011,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symbol {
    Ean13,
    Ean8,
    Upce,
}

impl Symbol {
    /// Digits before the middle guard bars, or before the last ones of UPC-E.
    fn half(self) -> usize {
        match self {
            Self::Ean13 | Self::Upce => 6,
            Self::Ean8 => 4,
        }
    }
    /// Drawn digits.
    fn count(self) -> usize {
        match self {
            Self::Ean13 => 12,
            Self::Ean8 => 8,
            Self::Upce => 6,
        }
    }
    pub fn modules(self) -> usize {
        match self {
            Self::Ean13 => 95,
            Self::Ean8 => 67,
            Self::Upce => 51,
        }
    }
    pub fn bars(self) -> usize {
        match self {
            Self::Ean13 => 30,
            Self::Ean8 => 22,
            Self::Upce => 17,
        }
    }
    /// First module of digit `i`.
    fn digit(self, i: usize) -> usize {
        3 + 7 * i + if i < self.half() { 0 } else { 5 }
    }
    /// First modules, lengths and dark modules of the guard bars.
    fn guards(self) -> &'static [(usize, usize, Modules)] {
        match self {
            Self::Ean13 => &[(0, 3, 0b101), (45, 5, 0b01010), (92, 3, 0b101)],
            Self::Ean8 => &[(0, 3, 0b101), (31, 5, 0b01010), (64, 3, 0b101)],
            Self::Upce => &[(0, 3, 0b101), (45, 6, 0b10_1010)],
        }
    }
    /// Whether the number is a UPC-E of number system 1. Its first digit is in set A, like
    /// that of an EAN-13, whose left half and next bar look exactly like one.
    fn like_a_half(self, number: Number) -> bool {
        self == Self::Upce && number >> (SETS + 5) == 0
    }

    /// Whether the number is printed in this form.
    fn exists(self, number: Number) -> bool {
        self != Self::Upce || is_shortest_upce([3, 2, 1, 0].map(|i| digit(number, i)))
    }

    /// Whether both halves repeat one digit, as evenly spaced lines seem to.
    fn even(self, number: Number) -> bool {
        let half = self.half();
        let same = |mut digits: Range<usize>| {
            let first = digit(number, digits.start);
            digits.all(|i| digit(number, i) == first)
        };
        same(0..half) && (self == Self::Upce || same(half..2 * half))
    }
    /// The least lead of a read with this residual: the fewer digits a symbol has, the more
    /// often another number fits it as well by chance. `uneven` light hides more of a misfit.
    fn least_lead(self, residual: f32, uneven: bool) -> f32 {
        let [even, share] = match self {
            Self::Ean13 => [1.25, 0.4],
            Self::Ean8 => [2., 0.7],
            Self::Upce => [3., 0.7],
        };
        LEAST_LEAD + residual * if uneven { share } else { even * residual }
    }
    /// The bases of uneven light. So few modules as in a UPC-E don't tell it from other digits.
    fn bases(self) -> usize {
        if self == Self::Upce { COARSE } else { FINE }
    }

    /// The symbol drawn with each of [`SIGMAS`], once for all rows.
    fn templates(self) -> &'static [Template] {
        static TEMPLATES: [OnceLock<[Template; 3]>; 3] = [const { OnceLock::new() }; 3];
        let reader = Reader {
            symbol: self,
            dark: &[],
        };
        TEMPLATES[self as usize].get_or_init(|| SIGMAS.map(|sigma| reader.template(sigma)))
    }
    /// All digits of a number.
    fn text(self, number: Number) -> String {
        let count = self.count();
        let parity = number >> SETS;
        let is_drawn = |p: u8| Number::from(p) == parity;
        let mut digits: Vec<usize> = (0..count).rev().map(|i| digit(number, i)).collect();
        match self {
            Self::Ean13 => digits.insert(0, PARITY.into_iter().position(is_drawn).unwrap_or(0)),
            Self::Ean8 => {}
            Self::Upce => {
                let place = upce_parities().position(is_drawn).unwrap_or(0);
                digits.insert(0, place / 10);
                digits.push(place % 10);
            }
        }
        digits.iter().map(ToString::to_string).collect()
    }
}

/// How far the ends of a symbol may lie from the given ones, and its least width, in
/// shares of their distance.
#[derive(Clone, Copy)]
struct Search {
    reach: f32,
    least: f32,
    part: bool,
}

/// A read and the ends of its symbol, the first digit's first, in samples of the profile.
#[derive(Clone, Debug)]
pub struct Found {
    /// All digits with the check digit.
    pub text: String,
    pub ends: [f32; 2],
    /// Whether the digits lead clearly. If not, noise may have chosen one of them, and only
    /// other rows of the symbol that show the same number make it a read.
    pub clear: bool,
}

/// Read `symbol` from `profile` (gray levels, light high), sampled along its axis;
/// `inner` holds the sample positions of the located box ends. A clear read goes before a
/// doubtful one.
pub fn read(symbol: Symbol, profile: &[f32], inner: [f32; 2]) -> Option<Found> {
    if inner[1] <= inner[0] {
        return None;
    }
    let mut doubtful = None;
    let mut clear = |found: Option<Found>| {
        let found = found?;
        if found.clear {
            return Some(found);
        }
        doubtful.get_or_insert(found);
        None
    };
    clear(search(symbol, profile, inner, BOX))
        .or_else(|| {
            parts(symbol, profile, inner)
                .into_iter()
                .find_map(|part| clear(search(symbol, profile, part, PART)))
        })
        .or_else(|| {
            let row = on_wide_margins(symbol, profile, inner)?;
            let edges = usize_f32(2 * symbol.bars());
            let whole = WHOLE.contains(&(usize_f32(changes(&row, inner).len()) / edges));
            let part = *parts(symbol, &row, inner).first()?;
            // The ground painted light no longer tells the left half of an EAN-13.
            let found = whole.then(|| search(symbol, &row, part, PART)).flatten()?;
            clear((symbol != Symbol::Upce || found.text.starts_with('0')).then_some(found))
        })
        .or(doubtful)
}

/// Read `symbol` with its ends around `inner`, between which its bars lie.
pub fn read_between(symbol: Symbol, profile: &[f32], inner: [f32; 2]) -> Option<Found> {
    if inner[1] <= inner[0] {
        return None;
    }
    search(symbol, profile, inner, BARS)
}

/// `profile` with the dark ground beside a label as light as the label, whose margin may end
/// a module beyond the bars. `None` if both margins are wide.
fn on_wide_margins(symbol: Symbol, profile: &[f32], inner: [f32; 2]) -> Option<Vec<f32>> {
    /// Least width of the ground and most changes of level in it, in shares of the box and of
    /// its contrast: no bar is as wide, and bars blurred together are not as even.
    const GROUND: f32 = 0.12;
    const EVEN: f32 = 0.3;
    /// Share of the box beside the ground whose lightest level the margin has.
    const BESIDE: f32 = 0.15;
    let last = profile.len() - 1;
    let width = inner[1] - inner[0];
    let [low, high] =
        extremes(&profile[f32_usize(inner[0]).min(last)..=f32_usize(inner[1]).min(last)]);
    let light = |v: &f32| *v >= low + LIGHT * (high - low);
    let [shortest, beside, enough] =
        [GROUND, BESIDE, GAP / usize_f32(symbol.modules())].map(|share| f32_usize(share * width));
    let middle = f32_usize(f32::midpoint(inner[0], inner[1])).min(last);
    let mut row = profile.to_vec();
    let mut narrow = false;
    // One side, then the other in the reversed row.
    for middle in [middle, last - middle] {
        let mut to = 0;
        let mut ground = None;
        for run in row[..middle].chunk_by(|a, b| light(a) == light(b)) {
            to += run.len();
            // Without its blurred edges.
            let edge = shortest / 8;
            if !light(&run[0]) && run.len() >= shortest.max(1) {
                let [low_run, high_run] = extremes(&run[edge..run.len() - edge]);
                if high_run - low_run <= EVEN * (high - low) {
                    ground = Some(to);
                }
            }
        }
        if let Some(from) = ground {
            let margin = row[from..].iter().take_while(|v| light(v)).count();
            narrow |= margin < enough;
            let level = extremes(&row[from - 1..(from + beside).min(row.len())])[1];
            // Up to the lightest place of the margin.
            let place = (from..from + margin).max_by(|a, b| row[*a].total_cmp(&row[*b]));
            row[..=place.unwrap_or(from)].fill(level);
        }
        row.reverse();
    }
    narrow.then_some(row)
}

/// The least and the largest of `values`.
pub(crate) fn extremes(values: &[f32]) -> [f32; 2] {
    values
        .iter()
        .fold([f32::MAX, f32::MIN], |r, &v| [r[0].min(v), r[1].max(v)])
}

/// The stretches of `profile` between two light gaps, those with the widest gaps first: the
/// box `inner` can hold an add-on or other print beside the symbol, or only part of it.
fn parts(symbol: Symbol, profile: &[f32], inner: [f32; 2]) -> Vec<[f32; 2]> {
    let width = inner[1] - inner[0];
    let last = profile.len() - 1;
    let within = &profile[f32_usize(inner[0]).min(last)..=f32_usize(inner[1]).min(last)];
    let [low, high] = extremes(within);
    let margin = GAP / usize_f32(symbol.modules());
    let light = |v: &f32| *v >= low + LIGHT * (high - low);
    let mut gaps = Vec::new();
    let mut from = 0;
    for run in profile.chunk_by(|a, b| light(a) == light(b)) {
        if light(&run[0]) {
            gaps.push([from, from + run.len() - 1].map(usize_f32));
        }
        from += run.len();
    }
    let mut found = Vec::new();
    for (i, left) in gaps.iter().enumerate() {
        for right in &gaps[i + 1..] {
            let length = right[0] - left[1];
            let gap = (left[1] - left[0]).min(right[1] - right[0]) / length;
            if LENGTHS.contains(&(length / width)) && gap >= margin {
                found.push((gap, [left[1], right[0]]));
            }
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found.truncate(PARTS);
    found.into_iter().map(|(_, part)| part).collect()
}

/// Read `symbol` with its ends around `inner`.
fn search(symbol: Symbol, profile: &[f32], inner: [f32; 2], search: Search) -> Option<Found> {
    let forward: Vec<f32> = profile.iter().map(|v| 255. - v).collect();
    let backward: Vec<f32> = forward.iter().rev().copied().collect();
    let last = usize_f32(profile.len() - 1);
    let readers = [&forward, &backward].map(|dark| Reader { symbol, dark });
    let templates = symbol.templates();
    let changes = changes(&forward, inner);
    let forwards = readers[0].placements(templates, inner, search, &changes);
    // Only the guard bars of UPC-E tell the directions apart.
    let backwards = if symbol == Symbol::Upce {
        let changes: Vec<f32> = changes.iter().rev().map(|at| last - at).collect();
        readers[1].placements(
            templates,
            [last - inner[1], last - inner[0]],
            search,
            &changes,
        )
    } else {
        let mirrored = |s: State| State {
            left: last - s.right,
            right: last - s.left,
            tau: -s.tau,
            ..s
        };
        forwards
            .iter()
            .map(|&(s, template)| (mirrored(s), template))
            .collect()
    };
    let mut trials: Vec<Trial> = Vec::new();
    for (placements, reversed) in [(forwards, false), (backwards, true)] {
        let trial =
            |(state, template)| readers[usize::from(reversed)].trial(state, template, reversed);
        trials.extend(placements.into_iter().map(trial));
    }
    if symbol == Symbol::Ean13 && !search.part && shows_all(symbol, &changes, inner) {
        for (reversed, stops) in path::paths(&forward, inner, search) {
            let reader = &readers[usize::from(reversed)];
            trials.push(reader.trial(reader.through(&stops), &templates[0], reversed));
        }
    }
    let mut race = Race {
        symbol,
        part: search.part,
        last,
        readers,
        trials,
    };
    if !race.rank(REFINED, 0) {
        return None;
    }
    let found = race.refine().then(|| race.read()).flatten();
    if found.is_some() {
        return found;
    }
    for trial in &mut race.trials {
        race.readers[usize::from(trial.reversed)].relight(trial);
    }
    let near = |t: &Trial| t.light.residual < UNEVEN;
    (race.trials.iter().any(near) && race.refine())
        .then(|| race.read())
        .flatten()
}

/// The trials of a symbol from the start of a row and from its end, of which the best wins.
struct Race<'a> {
    symbol: Symbol,
    part: bool,
    /// The last place of the row.
    last: f32,
    readers: [Reader<'a>; 2],
    trials: Vec<Trial>,
}

impl Race<'_> {
    /// Keep the best trials; whether they can still become a read.
    fn rank(&mut self, kept: usize, round: usize) -> bool {
        let hope = HOPE[usize::from(self.part)][usize::from(self.symbol != Symbol::Ean13)];
        self.trials
            .sort_by(|a, b| a.light.residual.total_cmp(&b.light.residual));
        self.trials.truncate(kept);
        let best = self.trials.first();
        best.is_some_and(|t| t.light.residual <= hope[round.min(2)])
    }

    /// Refine the trials until their digits stay; whether they can still become a read.
    fn refine(&mut self) -> bool {
        for round in 0..ROUNDS {
            for trial in self.trials.iter_mut().filter(|t| !t.settled) {
                self.readers[usize::from(trial.reversed)].refine(trial);
            }
            if !self.rank((REFINED >> round).max(2), round + 1) {
                return false;
            }
            for trial in self.trials.iter_mut().filter(|t| !t.settled) {
                self.readers[usize::from(trial.reversed)].decode(trial);
            }
            if self.trials.iter().all(|t| t.settled) {
                break;
            }
        }
        true
    }

    /// The best trial, if it convinces and no other comes close with another number.
    fn read(&self) -> Option<Found> {
        let symbol = self.symbol;
        let best = self.trials.first().filter(|t| {
            let reader = &self.readers[usize::from(t.reversed)];
            t.convinces(symbol, self.part)
                && symbol.exists(t.number)
                && (symbol == Symbol::Ean13 || t.clear(symbol))
                && reader.fits_evenly(t)
                && (!symbol.like_a_half(t.number) || reader.shade_behind(t) < SHADE)
        })?;
        let other = |t: &Trial| t.number != best.number;
        let close = |t: &Trial| t.light.residual < RIVAL * best.light.residual;
        if self.trials.iter().any(|t| other(t) && close(t)) {
            return None;
        }
        let State { left, right, .. } = best.state;
        Some(Found {
            text: symbol.text(best.number),
            ends: if best.reversed {
                [self.last - left, self.last - right]
            } else {
                [left, right]
            },
            clear: best.clear(symbol),
        })
    }
}

/// Places where `row` turns lighter or darker by [`CHANGE`] of its contrast within `inner`.
fn changes(row: &[f32], inner: [f32; 2]) -> Vec<f32> {
    let end = |at: f32| f32_usize(at).min(row.len() - 1);
    let within = &row[end(inner[0])..=end(inner[1])];
    let [low, high] = extremes(within);
    let enough = CHANGE * (high - low);
    let mut changes = Vec::new();
    let (mut rising, mut extreme) = (true, row[0]);
    for (i, &v) in row.iter().enumerate() {
        let back = if rising { extreme - v } else { v - extreme };
        if back <= 0. {
            extreme = v;
        } else if back > enough {
            (rising, extreme) = (!rising, v);
            changes.push(usize_f32(i));
        }
    }
    changes
}

/// Whether the `changes` of a row between the ends `inner` of a box are about as many as the
/// edges of `symbol`.
fn shows_all(symbol: Symbol, changes: &[f32], inner: [f32; 2]) -> bool {
    const SHARES: RangeInclusive<f32> = 0.7..=1.2;
    let within = changes
        .iter()
        .filter(|&&at| at >= inner[0] && at <= inner[1]);
    SHARES.contains(&(usize_f32(within.count()) / usize_f32(2 * symbol.bars())))
}

/// Dark modules of a symbol, module `i` in bit `i`.
type Modules = u128;

fn set_a(v: usize) -> Modules {
    Modules::from(SET_A[v].reverse_bits() >> 1)
}
fn set_b(v: usize) -> Modules {
    Modules::from(!SET_A[v] & 0x7f)
}
fn set_c(v: usize) -> Modules {
    !set_a(v) & 0x7f
}

/// The modules of an EAN-13 symbol, 1 for a dark one.
#[cfg(test)]
pub(crate) fn encode(digits: &[u8; 13]) -> [f32; 95] {
    let [first, drawn @ ..] = digits.map(usize::from);
    let guards = Symbol::Ean13.guards().iter();
    let mut modules: Modules = guards.map(|(start, _, bits)| bits << start).sum();
    for (i, &v) in drawn.iter().enumerate() {
        let bits = match i {
            0..6 if PARITY[first] >> (5 - i) & 1 == 0 => set_a(v),
            0..6 => set_b(v),
            _ => set_c(v),
        };
        modules |= bits << Symbol::Ean13.digit(i);
    }
    std::array::from_fn(|i| f32::from(u8::from(modules >> i & 1 == 1)))
}

/// A blurred edge at the samples of the [`Edges::REACH`] modules before and after it.
type Edge = [f32; 2 * Edges::REACH * SUB + SUB];

/// Both edges of blurred bars.
struct Edges {
    rise: Edge,
    fall: Edge,
}

impl Edges {
    const REACH: usize = 5;
    /// Bars blurred by `sigma` modules and wider by `growth` modules than drawn.
    fn new(sigma: f32, growth: f32) -> Self {
        Self::tables(growth, |past| phi(past / sigma))
    }
    /// How those change with the logarithm of `sigma`.
    fn by_sigma(sigma: f32, growth: f32) -> Self {
        Self::tables(growth, |past| -past / sigma * bell(past / sigma))
    }
    /// How those change with `growth`.
    fn by_growth(sigma: f32, growth: f32) -> Self {
        let mut tables = Self::tables(growth, |past| bell(past / sigma) / (2. * sigma));
        for v in &mut tables.fall {
            *v = -*v;
        }
        tables
    }
    fn tables(growth: f32, value: impl Fn(f32) -> f32) -> Self {
        let table = |shift: f32| -> Edge {
            std::array::from_fn(|i| {
                value((usize_f32(i) + 0.5) / usize_f32(SUB) - usize_f32(Self::REACH) + shift)
            })
        };
        Self {
            rise: table(growth / 2.),
            fall: table(-growth / 2.),
        }
    }
    /// Darkness at the samples of modules `from..`, counted from [`QUIET`] modules
    /// before the symbol.
    fn draw(&self, bits: Modules, from: usize, out: &mut [f32]) {
        self.sum(bits, from, out, 1.);
    }
    /// The sum of the edges, and of `full` where dark modules go on.
    fn sum(&self, bits: Modules, from: usize, out: &mut [f32], full: f32) {
        // Bit `m` is module `m - REACH - 1`, the last one before those in reach of module `m`.
        let bits = bits << (QUIET + Self::REACH + 1);
        for (at, samples) in (from..).zip(out.as_chunks_mut::<SUB>().0) {
            *samples = [if bits >> at & 1 == 1 { full } else { 0. }; SUB];
        }
        // An edge between bits `at` and `at + 1` reaches modules `at - 2 * REACH..=at`.
        let mut edges = (bits ^ bits >> 1) >> from;
        while edges != 0 {
            let at = edges.trailing_zeros() as usize;
            edges &= edges - 1;
            let first = at.saturating_sub(2 * Self::REACH);
            let Some(out) = out.get_mut(first * SUB..) else {
                break;
            };
            let hidden = (first + 2 * Self::REACH - at) * SUB;
            if bits >> (from + at + 1) & 1 == 1 {
                out.iter_mut()
                    .zip(&self.rise[hidden..])
                    .for_each(|(v, e)| *v += e);
            } else {
                out.iter_mut()
                    .zip(&self.fall[hidden..])
                    .for_each(|(v, e)| *v -= e);
            }
        }
    }
}

/// The placement and look of a symbol.
#[derive(Clone, Copy)]
struct State {
    left: f32,
    right: f32,
    tau: f32,
    /// Places in modules off the even ones, by the last two shapes of [`places`].
    curve: [f32; 2],
    sigma: f32,
    growth: f32,
    /// Whether a path placed it. The guard bars alone do not tell the second bend, or more of
    /// the first than its direction on a cylinder.
    traced: bool,
}

impl State {
    /// The state moved by a share of a step, which is in modules and the logarithm of the blur.
    fn moved(self, step: &[f32; UNKNOWNS], share: f32, pitch: f32) -> Self {
        let by = |i: usize, most: f32| step[i].clamp(-most, most) * share;
        Self {
            left: self.left + by(0, 1.) * pitch,
            right: self.right + by(1, 1.) * pitch,
            tau: (self.tau + by(2, 1.5)).clamp(-TAU, TAU),
            curve: self.curved([by(3, 2.), by(4, 2.)]),
            sigma: (self.sigma * by(5, 0.4).exp()).clamp(*BLUR.start(), *BLUR.end()),
            growth: (self.growth + by(6, 0.25)).clamp(-GROWTH, GROWTH),
            ..self
        }
    }

    fn curved(self, by: [f32; 2]) -> [f32; 2] {
        let least = if self.traced { -CURVE[0] } else { 0. };
        [
            (self.curve[0] + by[0]).clamp(least, CURVE[0]),
            (self.curve[1] + by[1]).clamp(-CURVE[1], CURVE[1]),
        ]
    }

    /// The [`places`] at `t` that this state may change.
    fn moves(self, t: f32) -> [f32; 5] {
        let mut moves = places(t);
        if !self.traced {
            moves[4] = 0.;
        }
        moves
    }
}

/// The parts of the state that a step changes, in the order of its fields, then gain, base
/// and slope.
const UNKNOWNS: usize = 10;

/// The drawn digits in groups of four bits, the last lowest, and from [`SETS`] on a bit
/// for each digit in set B.
type Number = u64;
const SETS: u32 = 48;

/// Samples of a drawn digit.
type Shape = [f32; 7 * SUB];
/// Costs of the values 0 to 9 of a digit.
type Costs = [f32; 10];
/// Costs of each shift of a digit or of guard bars by up to [`ASTRAY`] modules.
type Shifts = [f32; 2 * ASTRAY + 1];
/// The two cheapest numbers.
type Two = [(f32, Number); 2];
const NONE: Two = [(f32::INFINITY, 0); 2];

fn insert(list: &mut Two, entry: (f32, Number)) {
    if entry.0 < list[0].0 {
        list[1] = list[0];
        list[0] = entry;
    } else if entry.0 < list[1].0 {
        list[1] = entry;
    }
}

/// Weights of the digits of either half of EAN-13 and EAN-8.
const WEIGHTS: [usize; 6] = [3, 1, 3, 1, 3, 1];

/// The two cheapest strings of digits of each check sum, given the costs and weights, that cost
/// less than `spare` more than the cheapest string of any digits.
fn cheapest<'a>(digits: impl Iterator<Item = (&'a Costs, usize)>, spare: f32) -> [Two; 10] {
    let mut sums = [NONE; 10];
    sums[0][0] = (0., 0);
    let mut most = spare;
    for (costs, weight) in digits {
        let mut next = [NONE; 10];
        most += least(costs);
        for (sum, list) in sums.iter().enumerate() {
            for &(cost, digits) in list.iter().filter(|e| e.0.is_finite()) {
                for ((v, digit), more) in (0..).zip(0..).zip(costs) {
                    if cost + more >= most {
                        continue;
                    }
                    let to: usize = (sum + weight * v) % 10;
                    insert(&mut next[to], (cost + more, digits << 4 | digit));
                }
            }
        }
        sums = next;
    }
    sums
}

/// Digits of UPC-E in set B, the leftmost in the highest bit, for the check digits of number
/// system 0, then for those of number system 1: the opposite ones.
fn upce_parities() -> impl Iterator<Item = u8> {
    [0, 63]
        .into_iter()
        .flat_map(|other| UPC_PARITY.map(|parity| parity ^ other))
}

/// Weights of the drawn digits in the check sum of the UPC-A number, by the last digit.
fn upce_weights(last: usize) -> [usize; 6] {
    match last {
        0..=2 => [1, 3, 3, 1, 3, 1],
        3 => [1, 3, 1, 1, 3, 0],
        4 => [1, 3, 1, 3, 3, 0],
        _ => [1, 3, 1, 3, 1, 3],
    }
}

fn least(costs: &[f32]) -> f32 {
    costs.iter().copied().fold(f32::INFINITY, f32::min)
}

/// The least cost of each digit.
fn all_least(digits: &[Costs]) -> Vec<f32> {
    digits.iter().map(|costs| least(costs)).collect()
}

/// What six digits have, from set `b` where `parity` has a bit, the first highest.
fn chosen<'a, T>(parity: u8, a: &'a [T], b: &'a [T]) -> impl Iterator<Item = &'a T> + Clone {
    let sets = a.iter().zip(b).enumerate();
    sets.map(move |(i, (a, b))| if parity >> (5 - i) & 1 == 1 { b } else { a })
}

/// The two cheapest UPC-E numbers in the sets `a` and `b` whose sets match their check digit,
/// and the least cost of any digits.
fn upce(a: &[Costs], b: &[Costs], spare: f32) -> (Two, f32) {
    let least_costs = [a, b].map(all_least);
    let [least_a, least_b] = &least_costs;
    let mut order: Vec<(f32, usize, u8)> = upce_parities()
        .zip(0..)
        .map(|(parity, k)| (chosen(parity, least_a, least_b).sum(), k, parity))
        .collect();
    order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let free = order[0].0;
    let mut best = NONE;
    for (bound, k, parity) in order {
        let (system, check) = (k / 10, k % 10);
        let sets = chosen(parity, a, b);
        let Some(ends) = sets.clone().nth(5) else {
            break;
        };
        // The last digit sets the weights of the others.
        for lasts in [0..3, 3..4, 4..5, 5..10] {
            let bound = bound - least(ends) + least(&ends[lasts.clone()]);
            let most = best[1].0.min(free + spare);
            if bound >= most {
                continue;
            }
            let weights = upce_weights(lasts.start);
            let sums = cheapest(sets.clone().take(5).zip(weights), most - bound);
            for (last, digit) in (0..).zip(0..).take(lasts.end).skip(lasts.start) {
                let sum = (3 * system + weights[5] * last + check) % 10;
                for &(cost, digits) in &sums[(10 - sum) % 10] {
                    let number = digits << 4 | digit | Number::from(parity) << SETS;
                    insert(&mut best, (cost + ends[last], number));
                }
            }
        }
    }
    (best, free)
}

/// The digits of a set, drawn in the places `digits` of a symbol.
struct Set {
    digits: Range<usize>,
    /// The first digit in each place.
    first: Vec<Shape>,
    /// What differs from the first digit in each sample, for all digits, and its squares. The
    /// digits of a set and its mirror begin and end alike, so that this is the same everywhere.
    shapes: [Costs; 7 * SUB],
    norms: Costs,
}

impl Set {
    /// The costs of all digits in place `i` that begins with `seen`.
    fn costs(&self, i: usize, seen: &[f32]) -> Costs {
        let mut rest = self.first[i - self.digits.start];
        rest.iter_mut().zip(seen).for_each(|(r, s)| *r = s - *r);
        let own: f32 = rest.iter().map(|v| v * v).sum();
        let mut products = [0.; 10];
        for (shapes, rest) in self.shapes.iter().zip(rest) {
            let sums = products.iter_mut().zip(shapes);
            sums.for_each(|(sum, shape)| *sum += shape * rest);
        }
        std::array::from_fn(|v| (own - 2. * products[v] + self.norms[v]) / usize_f32(7 * SUB))
    }
}

/// The least cost of all `parts`, neighbours of which cost [`STIFF`] to be shifted apart, and
/// the shift of each, four bits long and the last one lowest.
fn cheapest_shifts(parts: &[Shifts]) -> (f32, u64) {
    let cheaper = |a: (f32, u64), b: (f32, u64)| if b.0 < a.0 { b } else { a };
    let mut sums = [(0., 0); 2 * ASTRAY + 1];
    for costs in parts {
        let before = sums;
        sums = std::array::from_fn(|to| {
            let turned = before.iter().enumerate().map(|(from, &(sum, shifts))| {
                let turn = usize_f32(from.abs_diff(to));
                (sum + STIFF * turn * turn, shifts)
            });
            let (sum, shifts) = turned.fold((f32::INFINITY, 0), cheaper);
            (sum + costs[to], shifts << 4 | to as u64)
        });
    }
    sums.into_iter().fold((f32::INFINITY, 0), cheaper)
}

struct Reader<'a> {
    symbol: Symbol,
    dark: &'a [f32],
}

/// The sum and the squares of seen samples, and their products with the drawn ones.
type Seen = [f32; 3];

fn add(a: Seen, b: Seen) -> Seen {
    std::array::from_fn(|i| a[i] + b[i])
}

/// Drawn guard bars: the number of their samples, their mean and their variance times number.
struct Guards {
    count: f32,
    mean: f32,
    norm: f32,
}

impl Guards {
    fn new(drawn: &[f32], spans: &[Range<usize>]) -> Self {
        let picked = || spans.iter().flat_map(|span| &drawn[span.clone()]);
        let count = usize_f32(picked().count());
        let mean = picked().sum::<f32>() / count;
        let norm = picked().map(|v| (v - mean) * (v - mean)).sum();
        Self { count, mean, norm }
    }
    /// The share of the variance of the seen samples that the drawn ones leave.
    fn residual(&self, [sum, square, product]: Seen) -> f32 {
        let product = product - self.mean * sum;
        let energy = (square - sum * sum / self.count).max(1.);
        1. - product.max(0.) * product / (self.norm * energy)
    }
}

/// A symbol of unknown digits drawn with one blur: the guard bars, those at the ends alone
/// and all, and the digits.
struct Template {
    sigma: f32,
    drawn: Vec<f32>,
    ends: Guards,
    all: Guards,
    sets: [Set; 3],
}

impl Template {
    /// The residual with the middle guard bars at the best of their places, seen by `middle`,
    /// and how many modules that lies off the middle of the ends; the ends alone if they fit
    /// badly or the symbol has no middle guard bars.
    fn fit(&self, ends: Seen, middle: Option<impl Fn(usize) -> Seen>) -> (f32, f32) {
        let alone = self.ends.residual(ends);
        let Some(middle) = middle.filter(|_| alone < MAX_GUARDS) else {
            return (alone, 0.);
        };
        (0..=2 * MIDDLE)
            .map(|place| {
                let off = usize_f32(place) - usize_f32(MIDDLE);
                let residual = self.all.residual(add(ends, middle(place)));
                (residual + ASIDE * off.abs(), off)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap_or((alone, 0.))
    }
}

/// A placement being refined.
struct Trial {
    state: State,
    /// Whether the symbol runs from the end of the row to its start.
    reversed: bool,
    seen: Vec<f32>,
    light: Light,
    /// Whether the light changes along the symbol.
    uneven: bool,
    number: Number,
    /// Costs per digit by which the next number that passes the check fits worse, and the
    /// best without a check better.
    lead: f32,
    short: f32,
    /// The digits did not change in the last round.
    settled: bool,
}

impl Trial {
    /// Whether the digits lead by `share` of the least lead.
    fn leads(&self, symbol: Symbol, share: f32) -> bool {
        let bent = self.state.curve.iter().any(|by| by.abs() > BENT);
        let doubtful = bent || symbol.like_a_half(self.number);
        let clearer = if doubtful { CLEARER } else { 1. };
        self.lead > share * clearer * symbol.least_lead(self.light.residual, self.uneven)
    }

    fn clear(&self, symbol: Symbol) -> bool {
        self.leads(symbol, 1.)
    }

    /// Whether the drawn symbol explains the row, or `part` of it, and its digits lead.
    fn convinces(&self, symbol: Symbol, part: bool) -> bool {
        let residual = self.light.residual;
        let close = residual < CLOSE;
        let even = self.state.growth.abs() <= SHORT_GROWTH;
        residual < RESIDUAL
            && !symbol.even(self.number)
            && (self.clear(symbol)
                || !self.uneven && residual < DOUBTFUL_RESIDUAL && self.leads(symbol, DOUBTFUL))
            && self.short <= MAX_SHORT * self.lead
            && match (symbol, part) {
                (Symbol::Ean13, _) => true,
                (_, true) => close && even && self.state.sigma <= SHORT_BLUR,
                (_, false) => close || even,
            }
    }
}

impl Reader<'_> {
    fn samples(&self) -> usize {
        (self.symbol.modules() + 2 * QUIET) * SUB
    }

    /// The row at the samples of the symbol placed at `state`.
    fn observe(&self, state: State) -> Vec<f32> {
        let modules = usize_f32(self.symbol.modules());
        let geometry = Geometry::new(state, modules);
        let mut seen = Vec::with_capacity(self.samples() + 8);
        sample(
            self.dark,
            self.samples(),
            |i| geometry.at(place(i)),
            &mut seen,
        );
        seen
    }

    fn draw(&self, number: Number, state: State) -> Vec<f32> {
        let mut drawn = vec![0.; self.samples()];
        Edges::new(state.sigma, state.growth).draw(self.modules(number), 0, &mut drawn);
        drawn
    }

    /// The modules of a number.
    fn modules(&self, number: Number) -> Modules {
        let (half, count) = (self.symbol.half(), self.symbol.count());
        let mut bits = 0;
        for &(at, _, dark) in self.symbol.guards() {
            bits |= dark << at;
        }
        for i in 0..count {
            let v = digit(number, count - 1 - i);
            let pattern = if i >= half {
                set_c(v)
            } else if (number >> SETS >> (half - 1 - i)) & 1 == 1 {
                set_b(v)
            } else {
                set_a(v)
            };
            bits |= pattern << self.symbol.digit(i);
        }
        bits
    }

    /// The digits of the sets A to C between those of `number`.
    fn sets(&self, number: Number, sigma: f32, growth: f32) -> [Set; 3] {
        let edges = Edges::new(sigma, growth);
        let context = self.modules(number);
        let drawn = |bits: Modules, from: usize| {
            let mut drawn = [0.; 7 * SUB];
            edges.draw(bits, QUIET + from, &mut drawn);
            drawn
        };
        let (half, count) = (self.symbol.half(), self.symbol.count());
        let digits = [0..half, 0..half, half..count];
        std::array::from_fn(|k| {
            let (set, digits) = ([set_a, set_b, set_c][k], digits[k].clone());
            let alone = drawn(set(0), 0);
            let places = digits.clone().map(|i| self.symbol.digit(i));
            let all: [Shape; 10] = std::array::from_fn(|v| drawn(set(v), 0));
            let shapes = std::array::from_fn(|i| all.map(|shape| shape[i] - alone[i]));
            Set {
                first: places
                    .map(|at| drawn(context & !(0x7f << at) | set(0) << at, at))
                    .collect(),
                shapes,
                norms: std::array::from_fn(|v| shapes.iter().map(|s| s[v] * s[v]).sum()),
                digits,
            }
        })
    }

    /// The two numbers of digits from `sets` that fit `seen`, in darkness from 0 to 1, best
    /// and pass the check, and the least cost of any number.
    fn numbers(&self, seen: &[f32], sets: &[Set; 3]) -> (Two, f32) {
        let [a, b, c] = sets.each_ref().map(|set| -> Vec<Costs> {
            let costs = |i| set.costs(i, &seen[(QUIET + self.symbol.digit(i)) * SUB..]);
            set.digits.clone().map(costs).collect()
        });
        // Mostly two are close to the least cost, and then the others need no look.
        let near = self.cheapest([&a, &b, &c], SPARE);
        if near.0[1].0 < near.1 + SPARE {
            return near;
        }
        self.cheapest([&a, &b, &c], f32::INFINITY)
    }

    /// The same from the costs of the digits in each set, among the numbers that cost less than
    /// `spare` more than the least.
    fn cheapest(&self, [a, b, c]: [&[Costs]; 3], spare: f32) -> (Two, f32) {
        let half = self.symbol.half();
        if self.symbol == Symbol::Upce {
            return upce(a, b, spare);
        }
        let right = cheapest(c.iter().zip(WEIGHTS), spare);
        let [least_a, least_b, rest] = [a, b, c].map(all_least);
        let rest: f32 = rest.iter().sum();
        // First digits, which only EAN-13 has, by the least cost of any digits with their sets.
        let firsts = if self.symbol == Symbol::Ean13 { 10 } else { 1 };
        let mut order: Vec<(f32, usize)> = (0..firsts)
            .map(|first| {
                let left: f32 = chosen(PARITY[first], &least_a, &least_b).sum();
                (left + rest, first)
            })
            .collect();
        order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let free = order[0].0;
        let mut best = NONE;
        for (bound, first) in order {
            let most = best[1].0.min(free + spare);
            if bound >= most {
                break;
            }
            let left = cheapest(chosen(PARITY[first], a, b).zip(WEIGHTS), most - bound);
            for (sum, list) in left.iter().enumerate() {
                for &(cost, digits) in list.iter().filter(|e| e.0.is_finite()) {
                    for &(more, rest) in &right[(20 - sum - first) % 10] {
                        let sets = Number::from(PARITY[first]) << SETS;
                        insert(&mut best, (cost + more, digits << (4 * half) | rest | sets));
                    }
                }
            }
        }
        (best, free)
    }

    /// Samples of the guard bars, half a module around them and the quiet zones.
    fn spans(&self) -> Vec<Range<usize>> {
        let modules = self.symbol.modules();
        let guards = self.symbol.guards().iter();
        guards
            .map(|&(at, length, _)| {
                let from = if at == 0 { 0 } else { (QUIET + at) * SUB - 1 };
                let to = (QUIET + at + length) * SUB + 1;
                from..if at + length == modules {
                    self.samples()
                } else {
                    to
                }
            })
            .collect()
    }

    fn template(&self, sigma: f32) -> Template {
        let state = State {
            left: 0.,
            right: 0.,
            tau: 0.,
            curve: [0.; 2],
            sigma,
            growth: 0.,
            traced: false,
        };
        // Digits begin and end with a light and a dark module next to the guards.
        let drawn = self.draw(0, state);
        let spans = self.spans();
        let ends = [spans[0].clone(), spans[spans.len() - 1].clone()];
        Template {
            sigma,
            ends: Guards::new(&drawn, &ends),
            all: Guards::new(&drawn, &spans),
            drawn,
            sets: self.sets(0, sigma, 0.),
        }
    }

    /// Placements of the guard bars near the ends `inner`, best first, between which `changes`
    /// between light and dark are as many as in a symbol.
    fn placements<'a>(
        &self,
        templates: &'a [Template],
        inner: [f32; 2],
        Search { reach, least, part }: Search,
        changes: &[f32],
    ) -> Vec<(State, &'a Template)> {
        let bits = self.modules(0);
        let edges = usize_f32((bits ^ bits << 1).count_ones() as usize);
        let modules = usize_f32(self.symbol.modules());
        let width = inner[1] - inner[0];
        let spans = self.spans();
        let (first, last) = (&spans[0], &spans[spans.len() - 1]);
        let middle = spans[1..spans.len() - 1].first();
        let mut all = Vec::new();
        let (mut row, mut sums) = (Vec::new(), Vec::new());
        for k in 0..=f32_usize((1. + 2. * reach - least) * modules) {
            let wide = width * (least + usize_f32(k) / modules);
            let step = wide / (modules * usize_f32(SUB));
            // Left ends a sample apart, so that they share the samples.
            let from = (inner[0] - reach * width).max(inner[1] - reach * width - wide);
            let to = (inner[0] + reach * width).min(inner[1] + reach * width - wide);
            if to < from {
                continue;
            }
            let shifts = f32_usize((to - from) / step) + 1;
            let left = |shift: usize| from + usize_f32(shift) * step;
            // The changes before either end, of which there are more at each shift.
            let mut before = [0; 2];
            let mut near: Vec<bool> = (0..shifts)
                .map(|shift| {
                    let ends = [left(shift), left(shift) + wide];
                    for (before, end) in before.iter_mut().zip(ends) {
                        let more = changes[*before..].iter().take_while(|at| **at < end);
                        *before += more.count();
                    }
                    CHANGES.contains(&(usize_f32(before[1] - before[0]) / edges))
                })
                .collect();
            if !near.contains(&true) {
                continue;
            }
            row.clear();
            let place = |i| from + place(i) * step * usize_f32(SUB);
            sample(self.dark, self.samples() + shifts, place, &mut row);
            sums.clear();
            sums.push((0., 0.));
            sums.extend(row.iter().scan((0., 0.), |(sum, square), v| {
                *sum += v;
                *square += v * v;
                Some((*sum, *square))
            }));
            let seen = |span: &Range<usize>, drawn: &[f32], from: usize| -> Seen {
                let to = from + span.len();
                [
                    sums[to].0 - sums[from].0,
                    sums[to].1 - sums[from].1,
                    dot(&row[from..to], &drawn[span.clone()]),
                ]
            };
            for template in templates {
                let drawn = &template.drawn;
                for (shift, near) in near.iter_mut().enumerate().filter(|(_, near)| **near) {
                    let ends = [first, last].map(|span| seen(span, drawn, span.start + shift));
                    let middle = middle.map(|span| {
                        let from = span.start + shift - MIDDLE * SUB;
                        move |place| seen(span, drawn, from + place * SUB)
                    });
                    let (residual, tau) = template.fit(add(ends[0], ends[1]), middle);
                    *near = residual < MAX_GUARDS;
                    if *near {
                        let state = State {
                            left: left(shift),
                            right: left(shift) + wide,
                            tau,
                            curve: [0.; 2],
                            sigma: template.sigma,
                            growth: 0.,
                            traced: false,
                        };
                        all.push((residual, state, template));
                    }
                }
            }
        }
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let apart = APART * width / modules;
        // Paths add to those of a whole EAN-13, other codes imitate EAN-8, and the guard bars of
        // UPC-E alone hardly tell which fit.
        let most = match self.symbol {
            Symbol::Ean13 if part => PLACEMENTS / 2,
            Symbol::Ean13 | Symbol::Ean8 => PLACEMENTS / 4,
            Symbol::Upce => PLACEMENTS,
        };
        let mut out: Vec<(State, &Template)> = Vec::new();
        for (_, state, template) in all {
            let near = |(s, _): &(State, _)| {
                (s.left - state.left).abs() <= apart
                    && (s.right - state.right).abs() <= apart
                    && (s.tau - state.tau).abs() <= 1.
            };
            if !out.iter().any(near) {
                out.push((state, template));
                if out.len() == most {
                    break;
                }
            }
        }
        out
    }

    /// `state` moved to where the guard bars and each digit, whatever its value, fit best:
    /// wide bars, waves and an angle move the digits off the places between the guard bars.
    fn aligned(&self, state: State, template: &Template) -> State {
        let Template { drawn, sets, .. } = template;
        let seen = self.observe(state);
        let normal = Light::level(drawn, &seen, &self.spans()).normalized(&seen);
        // The middles of all parts of the symbol, and their costs at each shift.
        let mut parts: Vec<(f32, Shifts)> = Vec::new();
        let mut add = |at: usize, length: usize, cost: &dyn Fn(&[f32]) -> f32| {
            let from = (QUIET + at - ASTRAY) * SUB;
            let costs = std::array::from_fn(|shift| cost(&normal[from + shift * SUB..]));
            parts.push((usize_f32(at) + usize_f32(length) / 2., costs));
        };
        for &(at, length, _) in self.symbol.guards() {
            let drawn = &drawn[(QUIET + at) * SUB..][..length * SUB];
            add(at, length, &|seen| {
                let pairs = drawn.iter().zip(seen);
                pairs.map(|(d, s)| (s - d) * (s - d)).sum::<f32>() / usize_f32(7 * SUB)
            });
        }
        for i in 0..self.symbol.count() {
            add(self.symbol.digit(i), 7, &|seen| {
                let sets = sets.iter().filter(|set| set.digits.contains(&i));
                let costs = sets.map(|set| least(&set.costs(i, seen)));
                costs.fold(f32::INFINITY, f32::min)
            });
        }
        parts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (middles, costs): (Vec<f32>, Vec<Shifts>) = parts.into_iter().unzip();
        let (cost, shifts) = cheapest_shifts(&costs);
        if cost > WORTH * costs.iter().map(|costs| costs[ASTRAY]).sum::<f32>() {
            return state;
        }
        let offs = middles.into_iter().rev().enumerate().map(|(i, middle)| {
            let off = f32::from((shifts >> (4 * i) & 15) as u8) - usize_f32(ASTRAY);
            (middle, off)
        });
        self.shifted(state, offs)
    }

    /// The state whose modules lie at the `stops` of a path, each a module and its place.
    fn through(&self, stops: &path::Stops) -> State {
        let modules = usize_f32(self.symbol.modules());
        let [(first, from), .., (last, to)] = *stops;
        let pitch = (to - from) / (last - first);
        let even = State {
            left: from - first * pitch,
            right: from + (modules - first) * pitch,
            tau: 0.,
            curve: [0.; 2],
            sigma: SIGMAS[0],
            growth: 0.,
            traced: true,
        };
        (0..2).fold(even, |state, _| {
            let geometry = Geometry::new(state, modules);
            let pitch = (state.right - state.left) / modules;
            let off =
                |&(module, place): &(f32, f32)| (module, (place - geometry.at(module)) / pitch);
            self.shifted(state, stops.iter().map(off))
        })
    }

    /// `state` moved to where modules lie that are as far off it, in modules, as `offs` say.
    fn shifted(&self, state: State, offs: impl Iterator<Item = (f32, f32)>) -> State {
        let modules = usize_f32(self.symbol.modules());
        let mut system = System::<5>::EMPTY;
        for (module, off) in offs {
            system.add(&state.moves(module / modules), off);
        }
        let Some([left, right, tau, first, second]) = system.solve(DAMPING, 1e-3) else {
            return state;
        };
        let pitch = (state.right - state.left) / modules;
        State {
            left: state.left + left * pitch,
            right: state.right + right * pitch,
            tau: (state.tau + tau).clamp(-TAU, TAU),
            curve: state.curved([first, second]),
            ..state
        }
    }

    fn trial(&self, state: State, template: &Template, reversed: bool) -> Trial {
        let state = self.aligned(state, template);
        let seen = self.observe(state);
        let light = Light::level(&template.drawn, &seen, &self.spans());
        let mut trial = Trial {
            state,
            reversed,
            seen,
            light,
            uneven: false,
            number: 0,
            lead: 0.,
            short: 0.,
            settled: false,
        };
        self.choose(&mut trial, &template.sets);
        trial
    }

    /// How dark the seven modules behind the symbol are, without the first, which is in the
    /// blur of the last bar.
    fn shade_behind(&self, trial: &Trial) -> f32 {
        let State { left, right, .. } = trial.state;
        let pitch = (right - left) / usize_f32(self.symbol.modules());
        let end = (QUIET + self.symbol.modules()) * SUB;
        let samples = end + SUB..end + 7 * SUB;
        let count = usize_f32(samples.len());
        let last = usize_f32(self.samples() - 1);
        let dark = samples.map(|i| {
            let seen = interpolate(self.dark, left + place(i) * pitch);
            let (gain, base) = trial.light.at(usize_f32(i) / last);
            (seen - base) / gain
        });
        dark.sum::<f32>() / count
    }

    /// Whether no digit fits so much worse than the others that it may be another one, no
    /// stretch is blank, and a short symbol has its guard bars.
    fn fits_evenly(&self, trial: &Trial) -> bool {
        let drawn = self.draw(trial.number, trial.state);
        let seen = trial.light.normalized(&trial.seen);
        let misfit = |at: usize, length: usize| {
            let span = (QUIET + at) * SUB..(QUIET + at + length) * SUB;
            let pairs = seen[span.clone()].iter().zip(&drawn[span]);
            pairs.map(|(s, d)| (s - d) * (s - d)).sum::<f32>() / usize_f32(length * SUB)
        };
        let spread = |values: &[f32]| {
            let mean = values.iter().sum::<f32>() / usize_f32(values.len());
            values.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>()
        };
        let symbol = QUIET * SUB..(QUIET + self.symbol.modules()) * SUB;
        let stretches = |values| <[f32]>::windows(values, BLANK * SUB).step_by(SUB);
        let mut stretches = stretches(&seen[symbol.clone()]).zip(stretches(&drawn[symbol]));
        if stretches.any(|(seen, drawn)| spread(seen) < FADED * spread(drawn)) {
            return false;
        }
        let short = self.symbol != Symbol::Ean13;
        let mut guards = self.symbol.guards().iter();
        if short && guards.any(|&(at, length, _)| misfit(at, length) > ENDS) {
            return false;
        }
        let mut misfits: Vec<f32> = (0..self.symbol.count())
            .map(|i| misfit(self.symbol.digit(i), 7) / trial.lead)
            .collect();
        misfits.sort_by(f32::total_cmp);
        let [.., next, worst] = misfits[..] else {
            return false;
        };
        let middle = misfits[misfits.len() / 2];
        let clear = trial.clear(self.symbol);
        let sooner = short || trial.state.traced || !clear;
        let [leads, middles] = WORST[usize::from(trial.uneven)][usize::from(sooner)];
        worst <= leads
            || worst <= middles * middle
            // The best digits pass the check, but for rounding, which would fail if only the
            // damaged one were wrong. The last one of a UPC-E changes the check itself.
            || clear
                && self.symbol != Symbol::Upce
                && trial.short <= 0.001 * trial.lead
                && worst <= DAMAGED
                && next <= NEXT
                && next <= NEXT_MIDDLES * middle
    }

    /// Choose the digits that fit the state best.
    fn decode(&self, trial: &mut Trial) {
        let State { sigma, growth, .. } = trial.state;
        self.choose(trial, &self.sets(trial.number, sigma, growth));
    }

    /// Choose them from the `sets` drawn for the state.
    fn choose(&self, trial: &mut Trial, sets: &[Set; 3]) {
        let normal = trial.light.normalized(&trial.seen);
        let ([(cost, number), (next, _)], free) = self.numbers(&normal, sets);
        trial.lead = next - cost;
        trial.short = cost - free;
        trial.settled = number == trial.number;
        trial.number = number;
        trial.light = self.light(trial.uneven, number, trial.state, &trial.seen);
    }

    /// The light in which `seen` shows a number.
    fn light(&self, uneven: bool, number: Number, state: State, seen: &[f32]) -> Light {
        let drawn = self.draw(number, state);
        if uneven {
            Light::new(&drawn, seen, 0..seen.len(), TIES, self.symbol.bases())
        } else {
            Light::even(&drawn, seen)
        }
    }

    /// Choose the digits again in uneven light, which the guard bars show first.
    fn relight(&self, trial: &mut Trial) {
        let drawn = self.draw(trial.number, trial.state);
        let guards = self.spans().into_iter().flatten();
        trial.light = Light::new(&drawn, &trial.seen, guards, TIES, self.symbol.bases());
        trial.uneven = true;
        self.decode(trial);
        trial.settled = false;
    }

    /// Fit the state to the digits.
    fn refine(&self, trial: &mut Trial) {
        // `all` stops at the first step that saves little.
        (0..STEPS).all(|_| self.step(trial));
    }

    /// Move the whole state at once by a damped Gauss-Newton step; whether it saved much.
    fn step(&self, trial: &mut Trial) -> bool {
        /// Modules to either side over which the slope of the row is taken.
        const SIDE: f32 = 0.3;
        let State { sigma, growth, .. } = trial.state;
        let modules = usize_f32(self.symbol.modules());
        let pitch = (trial.state.right - trial.state.left) / modules;
        let bits = self.modules(trial.number);
        let changes = |edges: &Edges| {
            let mut changes = vec![0.; self.samples()];
            edges.sum(bits, 0, &mut changes, 0.);
            changes
        };
        let drawn = self.draw(trial.number, trial.state);
        let blurred = changes(&Edges::by_sigma(sigma, growth));
        let grown = changes(&Edges::by_growth(sigma, growth));
        let aside = |modules: f32| {
            self.observe(State {
                left: trial.state.left + modules * pitch,
                right: trial.state.right + modules * pitch,
                ..trial.state
            })
        };
        let (before, after) = (aside(-SIDE), aside(SIDE));
        let last = usize_f32(self.samples() - 1);
        let mut system = System::<UNKNOWNS>::EMPTY;
        for (i, seen) in trial.seen.iter().enumerate() {
            let t = place(i) / modules;
            let (gain, base) = trial.light.at(usize_f32(i) / last);
            let rise = (after[i] - before[i]) / (2. * SIDE);
            let [left, right, tau, first, second] = trial.state.moves(t).map(|by| -by * rise);
            let row = [
                left,
                right,
                tau,
                first,
                second,
                gain * blurred[i],
                gain * grown[i],
                gain * drawn[i],
                gain,
                gain * (2. * t - 1.),
            ];
            system.add(&row, seen - gain * drawn[i] - base);
        }
        let Some(step) = system.solve(DAMPING, 1e-3) else {
            return false;
        };
        for share in [1., 0.35] {
            let state = trial.state.moved(&step, share, pitch);
            let seen = self.observe(state);
            let light = self.light(trial.uneven, trial.number, state, &seen);
            let saved = trial.light.residual - light.residual;
            if saved > 0. {
                let much = saved > LEAST_GAIN * trial.light.residual;
                (trial.state, trial.seen, trial.light) = (state, seen, light);
                return much;
            }
        }
        false
    }
}

/// Module positions along the profile: a 1D projective map through both ends whose
/// middle module lies `tau` modules off the middle of the ends, and the curve.
#[derive(Clone, Copy)]
struct Geometry {
    left: f32,
    right: f32,
    modules: f32,
    bend: f32,
    curve: [f32; 2],
}

impl Geometry {
    fn new(state: State, modules: f32) -> Self {
        let middle = 0.5 + state.tau / modules;
        Self {
            left: state.left,
            right: state.right,
            modules,
            bend: (2. * middle - 1.) / (1. - middle),
            curve: state.curve,
        }
    }
    fn at(self, module: f32) -> f32 {
        let t = module / self.modules;
        let [.., first, second] = places(t);
        let off = (self.curve[0] * first + self.curve[1] * second) / self.modules;
        self.left + (self.right - self.left) * (t * (1. + self.bend) / (1. + self.bend * t) + off)
    }
}

/// How far the left and right end, `tau` and both bends of the curve, each a module more, move
/// the place at a share `t` of the symbol.
fn places(t: f32) -> [f32; 5] {
    let u = 2. * t - 1.;
    let within = 1. - u * u;
    [1. - t, t, within, within * u, within * (5. * u * u - 1.)]
}

/// Modules from the start of the symbol to sample `i`.
fn place(i: usize) -> f32 {
    (usize_f32(i) + 0.5) / usize_f32(SUB) - usize_f32(QUIET)
}

/// Digit `i` of a number, from its last digit.
fn digit(number: Number, i: usize) -> usize {
    usize::try_from(number >> (4 * i) & 15).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::{Symbol, encode, on_wide_margins, read};
    use crate::multiformat::numeric::usize_f32;

    const EAN13: &str = "10100011010100111010111101111010001001011001101010100001010000101000010111010010000101100110101";
    const EAN8: &str = "1010111011011110101100010011001010101000010100111010000101000100101";
    const UPCE: &str = "101001110100100110111001001101101011110011001010101";

    /// Samples per module and light modules before the symbol in the drawn rows.
    const PITCH: usize = 4;
    const BEFORE: usize = 12;

    /// The samples of `modules`, whether each is dark.
    fn drawn(modules: &str) -> Vec<bool> {
        modules.bytes().flat_map(|m| [m == b'1'; PITCH]).collect()
    }

    /// The gray levels of a row blurred by boxes that reach as many samples to either side.
    fn blurred(dark: &[bool], reaches: &[usize]) -> Vec<f32> {
        let mut row: Vec<f32> = dark.iter().map(|&d| if d { 40. } else { 210. }).collect();
        for reach in reaches {
            row = (0..row.len())
                .map(|i| {
                    let around = &row[i.saturating_sub(*reach)..(i + reach + 1).min(row.len())];
                    around.iter().sum::<f32>() / usize_f32(around.len())
                })
                .collect();
        }
        row
    }

    /// `modules` with light ground around them.
    fn on_paper(modules: &str) -> String {
        let light = "0".repeat(BEFORE);
        format!("{light}{modules}{light}")
    }

    /// The gray levels of a symbol whose bars are blurred by a box of 1.75 modules, twice.
    fn row(modules: &str) -> Vec<f32> {
        blurred(&drawn(&on_paper(modules)), &[3, 3])
    }

    /// Reads a row from a box that cuts off a module at one end and has one more at the other.
    fn text(symbol: Symbol, row: &[f32]) -> Option<String> {
        let ends = [BEFORE + 1, row.len() / PITCH - BEFORE + 1];
        let found = read(symbol, row, ends.map(|m| usize_f32(m * PITCH)))?;
        let width = usize_f32(row.len() - 2 * BEFORE * PITCH);
        assert!(((found.ends[1] - found.ends[0]).abs() - width).abs() < 4.);
        Some(found.text)
    }

    #[test]
    fn blurred_symbols_read_in_both_directions() {
        for (symbol, modules, expected) in [
            (Symbol::Ean13, EAN13, "4006381333931"),
            (Symbol::Ean8, EAN8, "73513537"),
            (Symbol::Upce, UPCE, "04252614"),
        ] {
            let mut row = row(modules);
            assert_eq!(text(symbol, &row).as_deref(), Some(expected));
            row.reverse();
            assert_eq!(text(symbol, &row).as_deref(), Some(expected));
        }
    }

    #[test]
    fn only_printed_forms_of_upce_read() {
        let printed = "101011100100011010011001001101101111010011101010101";
        assert_eq!(
            text(Symbol::Upce, &row(printed)).as_deref(),
            Some("05012349")
        );
        // The number of 01234053 has a shorter form.
        let other = "101011001100110110111101010001100011010111001010101";
        assert_eq!(text(Symbol::Upce, &row(other)), None);
    }

    #[test]
    fn a_symbol_around_a_bottle_reads() {
        let flat = row(EAN13);
        let (middle, reach) = (usize_f32(flat.len() - 1) / 2., 0.9_f32);
        // The row of a cylinder that shows 0.9 radians to either side of its middle.
        let bent: Vec<f32> = (0..flat.len())
            .map(|i| {
                let seen = (usize_f32(i) / middle - 1.) * reach.sin();
                crate::multiformat::blur::interpolate(&flat, (seen.asin() / reach + 1.) * middle)
            })
            .collect();
        let inner = [80., usize_f32(bent.len()) - 80.];
        let found = read(Symbol::Ean13, &bent, inner).map(|found| found.text);
        assert_eq!(found.as_deref(), Some("4006381333931"));
    }

    #[test]
    fn a_symbol_on_a_wavy_label_reads_in_both_directions() {
        let flat = blurred(&drawn(&on_paper(EAN13)), &[1, 1]);
        let last = usize_f32(flat.len() - 1);
        for start in 0..8 {
            // A wave along the row moves the bars by up to two modules.
            let mut wavy: Vec<f32> = (0..flat.len())
                .map(|i| {
                    let at = usize_f32(i);
                    let phase = (at / last + usize_f32(start) / 8.) * std::f32::consts::TAU;
                    let off = usize_f32(2 * PITCH) * phase.sin();
                    crate::multiformat::blur::interpolate(&flat, at + off)
                })
                .collect();
            for _ in 0..2 {
                let inner = [BEFORE * PITCH, wavy.len() - BEFORE * PITCH].map(usize_f32);
                let found = read(Symbol::Ean13, &wavy, inner).map(|found| found.text);
                assert_eq!(found.as_deref(), Some("4006381333931"), "{start}");
                wavy.reverse();
            }
        }
    }

    #[test]
    fn a_symbol_seen_at_an_angle_reads_in_both_directions() {
        for (symbol, modules, expected, share) in [
            (Symbol::Ean13, EAN13, "4006381333931", 0.15),
            (Symbol::Ean13, EAN13, "4006381333931", 0.25),
            (Symbol::Ean8, EAN8, "73513537", 0.15),
            (Symbol::Ean8, EAN8, "73513537", 0.35),
            (Symbol::Upce, UPCE, "04252614", 0.15),
            (Symbol::Upce, UPCE, "04252614", 0.35),
        ] {
            let flat = row(modules);
            let last = usize_f32(flat.len() - 1);
            // The far end of the row is drawn smaller than the near one, by this share.
            let mut row: Vec<f32> = (0..flat.len())
                .map(|i| {
                    let t = usize_f32(i) / last;
                    crate::multiformat::blur::interpolate(
                        &flat,
                        last * t * (1. - share) / (1. - share * t),
                    )
                })
                .collect();
            for _ in 0..2 {
                let inner = [60., usize_f32(row.len()) - 60.];
                let found = read(symbol, &row, inner).map(|found| found.text);
                assert_eq!(found.as_deref(), Some(expected));
                row.reverse();
            }
        }
    }

    #[test]
    fn a_symbol_partly_in_glare_reads() {
        for (symbol, modules, expected) in [
            (Symbol::Ean13, EAN13, "4006381333931"),
            (Symbol::Ean8, EAN8, "73513537"),
            (Symbol::Upce, UPCE, "04252614"),
        ] {
            let mut row = row(modules);
            let last = usize_f32(row.len() - 1);
            for (i, v) in row.iter_mut().enumerate() {
                // The contrast falls to half within the middle fifth of the row.
                let glare = (usize_f32(i) / last * 5. - 2.).clamp(0., 1.) / 2.;
                *v += (210. - *v) * glare;
            }
            assert_eq!(text(symbol, &row).as_deref(), Some(expected));
        }
    }

    #[test]
    fn a_symbol_that_fills_part_of_its_box_reads() {
        let add_on = "10110110001010010011010111101010100011010110001";
        let mut row = row(&format!("{EAN13}000000000{add_on}"));
        let mut inner = [BEFORE * PITCH, row.len() - BEFORE * PITCH].map(usize_f32);
        for _ in 0..2 {
            let found = read(Symbol::Ean13, &row, inner).map(|found| found.text);
            assert_eq!(found.as_deref(), Some("4006381333931"));
            row.reverse();
            inner = [inner[1], inner[0]].map(|x| usize_f32(row.len()) - x);
        }
    }

    #[test]
    fn a_label_with_narrow_margins_on_dark_ground_reads() {
        // Every module twice, for less blur.
        let twice = |modules: &str| modules.chars().flat_map(|m| [m; 2]).collect::<String>();
        let (symbol, ground) = (twice(EAN13), "1".repeat(30));
        let wide = "0".repeat(20);
        for (left, right) in [("000", "000"), ("000", &wide), (&wide, "000")] {
            let row = row(&format!("{ground}{left}{symbol}{right}{ground}"));
            let before = BEFORE + ground.len();
            let inner = [
                before + left.len(),
                row.len() / PITCH - before - right.len(),
            ]
            .map(|m| usize_f32(m * PITCH));
            let found = read(Symbol::Ean13, &row, inner).map(|found| found.text);
            assert_eq!(found.as_deref(), Some("4006381333931"));
            assert!(on_wide_margins(Symbol::Ean13, &row, inner).is_some());
        }
        let inner = [BEFORE * PITCH, (BEFORE + EAN13.len()) * PITCH].map(usize_f32);
        assert!(on_wide_margins(Symbol::Ean13, &row(EAN13), inner).is_none());
    }

    #[test]
    fn a_short_symbol_beside_other_print_reads() {
        let print = "1100111000110001110011";
        for (symbol, modules, expected) in [
            (Symbol::Ean8, EAN8, "73513537"),
            (Symbol::Upce, UPCE, "04252614"),
        ] {
            let row = row(&format!("{modules}000000000{print}"));
            let inner = [BEFORE * PITCH, row.len() - BEFORE * PITCH].map(usize_f32);
            let found = read(symbol, &row, inner).map(|found| found.text);
            assert_eq!(found.as_deref(), Some(expected));
        }
    }

    #[test]
    fn a_covered_symbol_reads_right_or_not_at_all() {
        for (symbol, modules, expected) in [
            (Symbol::Ean13, EAN13, "4006381333931"),
            (Symbol::Ean8, EAN8, "73513537"),
            (Symbol::Upce, UPCE, "04252614"),
        ] {
            let whole = row(modules);
            let mut found = 0;
            for from in (0..modules.len()).step_by(2) {
                let covers = [
                    (1, 125.),
                    (4, 40.),
                    (8, 210.),
                    (12, 40.),
                    (12, 125.),
                    (16, 210.),
                ];
                for (wide, level) in covers {
                    let mut row = whole.clone();
                    let covered = row.iter_mut().skip((BEFORE + from) * PITCH);
                    covered.take(wide * PITCH).for_each(|v| *v = level);
                    let inner = [BEFORE * PITCH, row.len() - BEFORE * PITCH].map(usize_f32);
                    let read = read(symbol, &row, inner).map(|found| found.text);
                    assert!(read.as_deref().is_none_or(|text| text == expected));
                    found += usize::from(wide == 1 && read.is_some());
                }
            }
            // A thin line across the bars seldom hides the number.
            assert!(4 * found > modules.len(), "{symbol:?}: {found}");
        }
    }

    #[test]
    fn a_symbol_with_a_damaged_digit_reads() {
        let whole = blurred(&drawn(&on_paper(EAN13)), &[2]);
        let inner = [BEFORE * PITCH, whole.len() - BEFORE * PITCH].map(usize_f32);
        let reads = |digit: &usize| {
            let mut row = whole.clone();
            let damaged = row.iter_mut().skip((BEFORE + 3 + 7 * digit) * PITCH);
            damaged.take(4 * PITCH).for_each(|v| *v = 125.);
            read(Symbol::Ean13, &row, inner).is_some_and(|found| found.text == "4006381333931")
        };
        // Another digit fits one of the left half too well.
        assert_eq!((0..6).filter(reads).count(), 5);
    }

    #[test]
    fn a_covered_symbol_seldom_reads_as_another() {
        let whole = blurred(&drawn(&on_paper(EAN13)), &[2]);
        let inner = [BEFORE * PITCH, whole.len() - BEFORE * PITCH].map(usize_f32);
        let covers = (0..84).flat_map(|from| [12, 16, 20].map(|wide| (from, wide)));
        let other = covers.filter(|&(from, wide)| {
            let mut row = whole.clone();
            let covered = row.iter_mut().skip((BEFORE + from) * PITCH);
            covered.take(wide * PITCH).for_each(|v| *v = 170.);
            read(Symbol::Ean13, &row, inner).is_some_and(|found| found.text != "4006381333931")
        });
        let other: Vec<_> = other.collect();
        assert!(other.len() <= 1, "{} {other:?}", other.len());
    }

    /// Reads a UPC-E whose bars are blurred by a box of 0.75 modules, from its exact ends.
    fn sharp_upce(modules: &str) -> Option<String> {
        let row = blurred(&drawn(modules), &[1]);
        let inner = [BEFORE * PITCH, row.len() - BEFORE * PITCH].map(usize_f32);
        read(Symbol::Upce, &row, inner).map(|found| found.text)
    }

    #[test]
    fn the_left_half_of_an_ean13_does_not_read_as_a_upce() {
        let upce = "101010111100111010001101011001101111010011101010101";
        let rest = "00111011011001100110111001011101001110010101";
        assert_eq!(text(Symbol::Upce, &row(upce)).as_deref(), Some("16401347"));
        let row = row(&format!("{upce}{rest}"));
        assert_eq!(text(Symbol::Ean13, &row).as_deref(), Some("7640134521090"));
        let half = [BEFORE, BEFORE + upce.len()].map(|m| usize_f32(m * PITCH));
        assert!(read(Symbol::Upce, &row, half).is_none());
    }

    #[test]
    fn a_strip_of_a_upce_does_not_read_as_another() {
        // 06934071 with one light module before it on dark ground.
        let modules = "101000010100101110111101001110100011010111011010101";
        let (dark, light) = ("1".repeat(BEFORE - 1), "0".repeat(BEFORE));
        let read = sharp_upce(&format!("{dark}0{modules}{light}"));
        assert!(read.is_none_or(|text| text == "06934071"));
    }

    #[test]
    fn the_negative_of_a_upce_with_narrow_margins_does_not_read() {
        // 07033582 and one module to either side, the dark modules light.
        let modules = "01010010001010011101111010111101011100101101110101010";
        let negative: String = modules
            .bytes()
            .map(|m| if m == b'1' { '0' } else { '1' })
            .collect();
        let light = "0".repeat(BEFORE - 1);
        assert_eq!(sharp_upce(&format!("{light}{negative}{light}")), None);
    }

    #[test]
    fn the_middle_of_an_ean13_whose_ends_fade_does_not_read_as_an_ean8() {
        let modules: String = encode(&[8, 5, 6, 4, 4, 4, 1, 7, 7, 3, 8, 6, 9])
            .map(|m| if m > 0. { '1' } else { '0' })
            .into_iter()
            .collect();
        let mut row = blurred(&drawn(&on_paper(&modules)), &[1]);
        let inner = [BEFORE + 20, BEFORE + modules.len() - 8].map(|m| usize_f32(m * PITCH));
        // The bars fade away within eight modules beyond both ends.
        for (i, v) in row.iter_mut().enumerate() {
            let beyond = (inner[0] - usize_f32(i)).max(usize_f32(i) - inner[1]);
            let left = 1. - beyond / usize_f32(8 * PITCH);
            *v = 210. - (210. - *v) * left.clamp(0., 1.);
        }
        assert!(read(Symbol::Ean8, &row, inner).is_none());
    }

    #[test]
    fn a_covered_upce_of_number_system_1_does_not_read_as_another() {
        // 11865203 with a dark stretch over its middle.
        let mut row = row("101001100101101110000101011100100110110001101010101");
        let covered = row.iter_mut().skip((BEFORE + 25) * PITCH);
        covered.take(4 * PITCH).for_each(|v| *v = 40.);
        let read = text(Symbol::Upce, &row);
        assert!(read.is_none_or(|text| text == "11865203"));
    }

    #[test]
    fn thin_bars_read() {
        let modules: String = encode(&[8, 0, 2, 6, 4, 8, 0, 3, 0, 9, 3, 8, 1])
            .map(|m| if m > 0. { '1' } else { '0' })
            .into_iter()
            .collect();
        // Every bar loses a quarter of a module at both ends.
        let wide = drawn(&on_paper(&modules));
        let mut thin = wide.clone();
        for i in 1..wide.len() - 1 {
            thin[i] = wide[i - 1] && wide[i] && wide[i + 1];
        }
        let read = text(Symbol::Ean13, &blurred(&thin, &[3, 3]));
        assert_eq!(read.as_deref(), Some("8026480309381"));
    }

    #[test]
    fn a_box_without_width_does_not_read() {
        assert!(read(Symbol::Ean13, &row(EAN13), [200., 100.]).is_none());
    }

    #[test]
    fn evenly_spaced_lines_do_not_read() {
        let four = "0100011".repeat(6);
        let six = "1010000".repeat(6);
        assert_eq!(
            text(Symbol::Ean13, &row(&format!("101{four}01010{six}101"))),
            None
        );
    }

    #[test]
    fn a_wrong_check_digit_does_not_read() {
        for (symbol, modules) in [(Symbol::Ean13, EAN13), (Symbol::Ean8, EAN8)] {
            // The last digit, its seven modules before the guard bars, becomes a 0 or a 1.
            let at = modules.len() - 10;
            let zero = "1110010";
            let other = if &modules[at..at + 7] == zero {
                "1100110"
            } else {
                zero
            };
            let wrong = format!("{}{other}101", &modules[..at]);
            assert_eq!(text(symbol, &row(&wrong)), None);
        }
    }

    #[test]
    fn rows_without_a_symbol_do_not_read() {
        let flat = vec![120.; 400];
        let stripes: Vec<f32> = (0..400)
            .map(|i| if i / 4 % 2 == 0 { 40. } else { 210. })
            .collect();
        for symbol in [Symbol::Ean13, Symbol::Ean8, Symbol::Upce] {
            assert!(read(symbol, &flat, [50., 350.]).is_none());
            assert!(read(symbol, &stripes, [50., 350.]).is_none());
        }
    }
}
