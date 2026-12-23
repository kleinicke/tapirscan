//! EAN-13 (with UPC-A), EAN-8 and UPC-E read from gray levels: the whole symbol is drawn
//! with blurred bars and compared with the row, so blur that merges the bars, or modules
//! under a pixel wide, do not matter as they do to a threshold.
//!
//! The guard bars alone place the symbol. The digits that fit best and pass the check
//! digit are then refined together with the symbol's ends, perspective, blur and bar
//! growth. A read needs the whole symbol to fit, the digits to lead every other number
//! that passes the check, hardly any number that fails it to fit better, and no other
//! placement to fit nearly as well with another number.
use crate::blur::{System, bell, dot, interpolate, phi};
use crate::numeric::{f32_usize, usize_f32};
use std::ops::{Range, RangeInclusive};

/// Samples per module.
const SUB: usize = 2;
/// Blurs tried for the guard bars, in modules, the others only near a fit of the first.
const SIGMAS: [f32; 3] = [0.75, 0.45, 1.15];
const NEAR: f32 = 0.3;
/// The most by which bars are wider or narrower than drawn, in modules.
const GROWTH: f32 = 0.5;
/// Parts of other codes and codes with wide or narrow bars imitate the short symbols: one
/// that does not fit with a residual below this must fill its box and have less growth, and
/// none is blurred more than this in a part of its box.
const CLOSE: f32 = 0.08;
const SHORT_GROWTH: f32 = 0.3;
const SHORT_BLUR: f32 = 1.4;
/// A symbol curved by more modules than this must lead this many times as clearly: hidden
/// bars bend the fit towards other digits.
const BENT: f32 = 1.;
const CLEARER: f32 = 2.5;
/// Changes between light and dark along a symbol, in shares of its edges, most of which
/// strong blur hides and to which noise adds, and the least change that counts, in shares of
/// the contrast of the box.
const CHANGES: RangeInclusive<f32> = 0.28..=1.15;
const CHANGE: f32 = 0.05;
/// Changes along the row of a label on dark ground, in shares of the edges of its symbol.
const WHOLE: RangeInclusive<f32> = 0.8..=1.4;
/// Light modules beyond both ends that count in the fit.
const QUIET: usize = 3;
/// The search for the ends of a symbol around those of a box, and around those of a part
/// of it between two light gaps (see [`parts`]).
const BOX: Search = Search {
    reach: 0.25,
    least: 0.6,
    part: false,
};
const PART: Search = Search {
    reach: 0.1,
    least: 0.85,
    part: true,
};
/// Parts tried, their lengths in boxes, the least width of the gaps at their ends in modules,
/// and how far the light gaps lie above the darkest level.
const PARTS: usize = 2;
const LENGTHS: RangeInclusive<f32> = 0.3..=1.5;
const GAP: f32 = 7.;
const LIGHT: f32 = 0.6;
/// Placements refined, of the short symbols fewer because other codes imitate them, their
/// least distance in modules, the largest residual of the guard bars, and that of those at the
/// ends alone, which dark ground close to them raises.
const PLACEMENTS: usize = 12;
const SHORT_PLACEMENTS: usize = 6;
const APART: f32 = 0.8;
const MAX_GUARDS: f32 = 0.5;
const MAX_ENDS: f32 = 0.6;
/// Samples by which the middle guard bars may lie off the middle of the ends in a symbol
/// seen at an angle, and what each adds to the residual: without it, bars of the digits
/// replace the true ones.
const MIDDLE: usize = 8;
const ASIDE: f32 = 0.015;
/// Rounds of the refinement; each but the first halves the placements left, down to two.
const ROUNDS: usize = 10;
/// The largest residual before, after the first and after a later round that can still become
/// a read: of a symbol in its box and of one in a part of it, EAN-13 first.
const HOPE: [[[f32; 3]; 2]; 2] = [
    [[0.5, 0.35, RESIDUAL], [0.5, 0.35, 0.2]],
    [[0.4, 0.25, 0.2], [0.4, 0.3, 0.1]],
];
/// Steps of a refinement at most, and the share of the residual that one must save for
/// the next.
const STEPS: usize = 6;
const LEAST_GAIN: f32 = 0.02;
/// The most that the bars of a symbol on a cylinder lie outside their even places, about
/// 2.5 times as many modules.
const CURVE: f32 = 6.;
const BLUR: RangeInclusive<f32> = 0.25..=2.5;
const TAU: f32 = 5.;
/// The largest residual of a read, and the least lead of one that fits exactly.
const RESIDUAL: f32 = 0.25;
const LEAST_LEAD: f32 = 0.005;
/// How much better than the read a number that fails the check may fit, in leads.
const MAX_SHORT: f32 = 0.1;
/// The misfit of the worst digit in leads and in misfits of the middle one from which on a
/// covered or shifted stretch of the row, rather than noise, has chosen it: sooner in a short
/// symbol, whose other digits leave more numbers to choose from.
const WORST: f32 = 0.7;
const WORST_SHORT: f32 = 0.5;
const WORST_OF_ALL: f32 = 8.;
/// How much larger the residual of another number at the other placement kept must be.
const RIVAL: f32 = 1.3;

/// Dark modules of the digits in number set A, the first in the highest bit. Set C
/// inverts them and set B mirrors set C.
const SET_A: [u8; 10] = [
    0b000_1101, 0b001_1001, 0b001_0011, 0b011_1101, 0b010_0011, 0b011_0001, 0b010_1111, 0b011_1011,
    0b011_0111, 0b000_1011,
];
/// Digits of the left half in set B for each first digit, the leftmost in the highest bit.
const PARITY: [u8; 10] = [
    0b00_0000, 0b00_1011, 0b00_1101, 0b00_1110, 0b01_0011, 0b01_1001, 0b01_1100, 0b01_0101,
    0b01_0110, 0b01_1010,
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
    /// Placements to try, and to refine. The guard bars of UPC-E alone hardly tell which fit.
    fn placements(self) -> [usize; 2] {
        match self {
            Self::Ean13 => [PLACEMENTS; 2],
            Self::Ean8 => [SHORT_PLACEMENTS; 2],
            Self::Upce => [PLACEMENTS, SHORT_PLACEMENTS],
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
    #[must_use]
    pub fn modules(self) -> usize {
        match self {
            Self::Ean13 => 95,
            Self::Ean8 => 67,
            Self::Upce => 51,
        }
    }
    #[must_use]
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
    /// often another number fits it as well by chance.
    fn least_lead(self, residual: f32) -> f32 {
        let slope = match self {
            Self::Ean13 => 1.25,
            Self::Ean8 => 2.,
            Self::Upce => 3.,
        };
        LEAST_LEAD + slope * residual * residual
    }
    /// All digits of a number.
    fn text(self, number: Number) -> String {
        let count = self.count();
        let parity = number >> SETS;
        let set = |parities: &[u8]| parities.iter().position(|&p| Number::from(p) == parity);
        let mut digits: Vec<usize> = (0..count).rev().map(|i| digit(number, i)).collect();
        match self {
            Self::Ean13 => digits.insert(0, set(&PARITY).unwrap_or(0)),
            Self::Ean8 => {}
            Self::Upce => {
                let place = set(&UPCE_PARITY).unwrap_or(0);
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
}

/// Read `symbol` from `profile` (gray levels, light high), sampled along its axis;
/// `inner` holds the sample positions of the located box ends.
#[must_use]
pub fn read(symbol: Symbol, profile: &[f32], inner: [f32; 2]) -> Option<Found> {
    if inner[1] <= inner[0] {
        return None;
    }
    search(symbol, profile, inner, BOX)
        .or_else(|| {
            parts(symbol, profile, inner)
                .into_iter()
                .find_map(|part| search(symbol, profile, part, PART))
        })
        .or_else(|| {
            let row = on_wide_margins(symbol, profile, inner)?;
            let edges = usize_f32(2 * symbol.bars());
            let whole = WHOLE.contains(&(usize_f32(changes(&row, inner).len()) / edges));
            let part = *parts(symbol, &row, inner).first()?;
            whole.then(|| search(symbol, &row, part, PART)).flatten()
        })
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
fn extremes(values: &[f32]) -> [f32; 2] {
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
    let changes = changes(&forward, inner);
    let forwards = readers[0].placements(inner, search, &changes);
    // Only the guard bars of UPC-E tell the directions apart.
    let backwards = if symbol == Symbol::Upce {
        let changes: Vec<f32> = changes.iter().rev().map(|at| last - at).collect();
        readers[1].placements([last - inner[1], last - inner[0]], search, &changes)
    } else {
        let mirrored = |s: &State| State {
            left: last - s.right,
            right: last - s.left,
            tau: -s.tau,
            ..*s
        };
        forwards.iter().map(mirrored).collect()
    };
    let mut trials: Vec<Trial> = Vec::new();
    trials.extend(forwards.into_iter().map(|s| readers[0].trial(s, false)));
    trials.extend(backwards.into_iter().map(|s| readers[1].trial(s, true)));
    let hope = HOPE[usize::from(search.part)][usize::from(symbol != Symbol::Ean13)];
    // Keep the best trials; whether they can still become a read.
    let rank = |trials: &mut Vec<Trial>, kept: usize, round: usize| {
        trials.sort_by(|a, b| a.fit.residual.total_cmp(&b.fit.residual));
        trials.truncate(kept);
        trials
            .first()
            .is_some_and(|t| t.fit.residual <= hope[round.min(2)])
    };
    let decode = |trials: &mut [Trial]| {
        for trial in trials.iter_mut().filter(|t| !t.settled) {
            readers[usize::from(trial.reversed)].decode(trial);
        }
    };
    decode(&mut trials);
    let [_, refined] = symbol.placements();
    if !rank(&mut trials, refined, 0) {
        return None;
    }
    for round in 0..ROUNDS {
        for trial in trials.iter_mut().filter(|t| !t.settled) {
            readers[usize::from(trial.reversed)].refine(trial);
        }
        if !rank(&mut trials, (refined >> round).max(2), round + 1) {
            return None;
        }
        decode(&mut trials);
        if trials.iter().all(|t| t.settled) {
            break;
        }
    }
    let best = trials.first().filter(|t| {
        t.convinces(symbol, search.part) && readers[usize::from(t.reversed)].fits_evenly(t)
    })?;
    if trials
        .iter()
        .any(|t| t.number != best.number && t.fit.residual < RIVAL * best.fit.residual)
    {
        return None;
    }
    let State { left, right, .. } = best.state;
    Some(Found {
        text: symbol.text(best.number),
        ends: if best.reversed {
            [last - left, last - right]
        } else {
            [left, right]
        },
    })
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
    /// Places in modules off the even ones, by the cube of the distance from the middle.
    curve: f32,
    sigma: f32,
    growth: f32,
}

impl State {
    /// The state moved by a share of a step, which is in modules and the logarithm of the blur.
    fn moved(self, step: &[f32; UNKNOWNS], share: f32, pitch: f32) -> Self {
        let by = |i: usize, most: f32| step[i].clamp(-most, most) * share;
        Self {
            left: self.left + by(0, 1.) * pitch,
            right: self.right + by(1, 1.) * pitch,
            tau: (self.tau + by(2, 1.5)).clamp(-TAU, TAU),
            curve: (self.curve + by(3, 2.)).clamp(0., CURVE),
            sigma: (self.sigma * by(4, 0.4).exp()).clamp(*BLUR.start(), *BLUR.end()),
            growth: (self.growth + by(5, 0.25)).clamp(-GROWTH, GROWTH),
        }
    }
}

/// The parts of the state in the order of its fields, then gain, base and slope.
const UNKNOWNS: usize = 9;

/// The drawn digits in groups of four bits, the last lowest, and from [`SETS`] on a bit
/// for each digit in set B.
type Number = u64;
const SETS: u32 = 48;

/// Samples of a drawn digit.
type Shape = [f32; 7 * SUB];
/// Costs of the values 0 to 9 of a digit.
type Costs = [f32; 10];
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

/// The two cheapest strings of digits of each check sum, given the costs and weights.
fn cheapest<'a>(digits: impl Iterator<Item = (&'a Costs, usize)>) -> [Two; 10] {
    let mut sums = [NONE; 10];
    sums[0][0] = (0., 0);
    for (costs, weight) in digits {
        let mut next = [NONE; 10];
        for (sum, list) in sums.iter().enumerate() {
            for &(cost, digits) in list.iter().filter(|e| e.0.is_finite()) {
                for ((v, digit), more) in (0..).zip(0..).zip(costs) {
                    let to: usize = (sum + weight * v) % 10;
                    insert(&mut next[to], (cost + more, digits << 4 | digit));
                }
            }
        }
        sums = next;
    }
    sums
}

/// Digits of UPC-E in set B, the leftmost in the highest bit, for the check digits of
/// number system 0, then for those of number system 1.
const UPCE_PARITY: [u8; 20] = [
    0b11_1000, 0b11_0100, 0b11_0010, 0b11_0001, 0b10_1100, 0b10_0110, 0b10_0011, 0b10_1010,
    0b10_1001, 0b10_0101, 0b00_0111, 0b00_1011, 0b00_1101, 0b00_1110, 0b01_0011, 0b01_1001,
    0b01_1100, 0b01_0101, 0b01_0110, 0b01_1010,
];
/// Weights of the drawn digits in the check sum of the UPC-A number, by the last digit.
fn upce_weights(last: usize) -> [usize; 6] {
    match last {
        0..=2 => [1, 3, 3, 1, 3, 1],
        3 => [1, 3, 1, 1, 3, 0],
        4 => [1, 3, 1, 3, 3, 0],
        _ => [1, 3, 1, 3, 1, 3],
    }
}

fn least(costs: &Costs) -> f32 {
    costs.iter().copied().fold(f32::INFINITY, f32::min)
}

/// The costs of six digits, from set `b` where `parity` has a bit, the first highest.
fn chosen<'a>(
    parity: u8,
    a: &'a [Costs],
    b: &'a [Costs],
) -> impl Iterator<Item = &'a Costs> + Clone {
    let sets = a.iter().zip(b).enumerate();
    sets.map(move |(i, (a, b))| if parity >> (5 - i) & 1 == 1 { b } else { a })
}

/// The two cheapest UPC-E numbers in the sets `a` and `b` whose sets match their check
/// digit.
fn upce(a: &[Costs], b: &[Costs]) -> Two {
    let mut best = NONE;
    for (k, parity) in UPCE_PARITY.into_iter().enumerate() {
        let (system, check) = (k / 10, k % 10);
        let sets = chosen(parity, a, b);
        if sets.clone().map(least).sum::<f32>() >= best[1].0 {
            continue;
        }
        // The last digit sets the weights of the others.
        for lasts in [0..3, 3..4, 4..5, 5..10] {
            let weights = upce_weights(lasts.start);
            let sums = cheapest(sets.clone().take(5).zip(weights));
            for (last, digit) in (0..).zip(0..).take(lasts.end).skip(lasts.start) {
                let sum = (3 * system + weights[5] * last + check) % 10;
                for &(cost, digits) in &sums[(10 - sum) % 10] {
                    let number = digits << 4 | digit | Number::from(parity) << SETS;
                    let more = sets
                        .clone()
                        .nth(5)
                        .map_or(f32::INFINITY, |costs| costs[last]);
                    insert(&mut best, (cost + more, number));
                }
            }
        }
    }
    best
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

/// The guard bars drawn with one blur, those at the ends alone and all.
struct Template {
    sigma: f32,
    drawn: Vec<f32>,
    ends: Guards,
    all: Guards,
}

impl Template {
    /// The residual with the middle guard bars at the best of their places, seen by `middle`,
    /// and how many modules that lies off the middle of the ends; the ends alone if they fit
    /// badly or the symbol has no middle guard bars.
    fn fit(&self, ends: Seen, middle: Option<impl Fn(usize) -> Seen>) -> (f32, f32) {
        let alone = self.ends.residual(ends);
        let Some(middle) = middle.filter(|_| alone < MAX_ENDS) else {
            return (alone, 0.);
        };
        let at = |place: usize| {
            let off = usize_f32(place) - usize_f32(MIDDLE);
            let residual = self.all.residual(add(ends, middle(place)));
            (residual + ASIDE * off.abs(), off / usize_f32(SUB), place)
        };
        // Every second place, then the two beside the best of them.
        let mut best = at(1);
        for place in (3..2 * MIDDLE).step_by(2) {
            let next = at(place);
            if next.0 < best.0 {
                best = next;
            }
        }
        for next in [best.2 - 1, best.2 + 1].map(at) {
            if next.0 < best.0 {
                best = next;
            }
        }
        (best.0, best.1)
    }
}

/// A placement being refined.
struct Trial {
    state: State,
    /// Whether the symbol runs from the end of the row to its start.
    reversed: bool,
    seen: Vec<f32>,
    fit: Fit,
    number: Number,
    /// Costs per digit by which the next number that passes the check fits worse, and the
    /// best without a check better.
    lead: f32,
    short: f32,
    /// The digits did not change in the last round.
    settled: bool,
}

impl Trial {
    /// Whether the drawn symbol explains the row, or `part` of it, and its digits lead
    /// clearly.
    fn convinces(&self, symbol: Symbol, part: bool) -> bool {
        let residual = self.fit.residual;
        let clearer = if self.state.curve > BENT { CLEARER } else { 1. };
        residual < RESIDUAL
            && !symbol.even(self.number)
            && self.lead > clearer * symbol.least_lead(residual)
            && self.short <= MAX_SHORT * self.lead
            && (symbol == Symbol::Ean13
                || (!part || self.state.sigma <= SHORT_BLUR)
                    && (residual < CLOSE || !part && self.state.growth.abs() <= SHORT_GROWTH))
    }
}

impl Reader<'_> {
    fn samples(&self) -> usize {
        (self.symbol.modules() + 2 * QUIET) * SUB
    }

    /// The row at the samples of the symbol placed at `state`.
    fn observe(&self, state: State) -> Vec<f32> {
        let modules = usize_f32(self.symbol.modules());
        let geometry = Geometry::new(state.left, state.right, modules, state.tau);
        let curve = state.curve * (state.right - state.left) / modules;
        (0..self.samples())
            .map(|i| {
                let u = 2. * place(i) / modules - 1.;
                let at = geometry.at(place(i)) + curve * (u - u * u * u);
                interpolate(self.dark, at)
            })
            .collect()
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

    /// The two numbers that fit `seen`, in darkness from 0 to 1, best and pass the check,
    /// and the least cost of any number; `context` are the modules around each digit.
    fn numbers(&self, seen: &[f32], state: State, context: Modules) -> (Two, f32) {
        let half = self.symbol.half();
        let edges = Edges::new(state.sigma, state.growth);
        // The digits of a set and its mirror begin and end alike, so that what differs from
        // the first digit is the same everywhere.
        let shapes = |set: fn(usize) -> Modules, first: Modules| -> [(Shape, f32); 10] {
            let drawn = |bits: Modules| {
                let mut drawn = [0.; 7 * SUB];
                edges.draw(bits, QUIET, &mut drawn);
                drawn
            };
            let base = drawn(first);
            std::array::from_fn(|v| {
                let mut shape = drawn(set(v));
                shape.iter_mut().zip(base).for_each(|(v, b)| *v -= b);
                (shape, shape.iter().map(|v| v * v).sum())
            })
        };
        let costs = |i: usize, first: Modules, shapes: &[(Shape, f32); 10]| -> Costs {
            let at = self.symbol.digit(i);
            let mut rest = [0.; 7 * SUB];
            edges.draw(context & !(0x7f << at) | first << at, QUIET + at, &mut rest);
            for (r, s) in rest.iter_mut().zip(&seen[(QUIET + at) * SUB..]) {
                *r = s - *r;
            }
            let own: f32 = rest.iter().map(|v| v * v).sum();
            shapes.each_ref().map(|(shape, norm)| {
                let product: f32 = shape.iter().zip(&rest).map(|(a, b)| a * b).sum();
                (own - 2. * product + norm) / usize_f32(7 * SUB)
            })
        };
        let left = |set: fn(usize) -> Modules| -> Vec<Costs> {
            let shapes = shapes(set, set_a(0));
            (0..half).map(|i| costs(i, set_a(0), &shapes)).collect()
        };
        let (a, b) = (left(set_a), left(set_b));
        if self.symbol == Symbol::Upce {
            let free = UPCE_PARITY
                .map(|p| chosen(p, &a, &b).map(least).sum::<f32>())
                .into_iter()
                .fold(f32::INFINITY, f32::min);
            return (upce(&a, &b), free);
        }
        let shapes = shapes(set_c, set_c(0));
        let c: Vec<Costs> = (half..2 * half)
            .map(|i| costs(i, set_c(0), &shapes))
            .collect();
        let right = cheapest(c.iter().zip(WEIGHTS));
        let rest: f32 = c.iter().map(least).sum();
        // First digits, which only EAN-13 has, by the least cost of any digits with their sets.
        let firsts = if self.symbol == Symbol::Ean13 { 10 } else { 1 };
        let mut order: Vec<(f32, usize)> = (0..firsts)
            .map(|first| {
                let left: f32 = chosen(PARITY[first], &a, &b).map(least).sum();
                (left + rest, first)
            })
            .collect();
        order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let free = order[0].0;
        let mut best = NONE;
        for (bound, first) in order {
            if bound >= best[1].0 {
                break;
            }
            let left = cheapest(chosen(PARITY[first], &a, &b).zip(WEIGHTS));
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

    /// The guard bars at `spans` drawn with the blur `sigma`.
    fn template(&self, sigma: f32, spans: &[Range<usize>]) -> Template {
        let state = State {
            left: 0.,
            right: 0.,
            tau: 0.,
            curve: 0.,
            sigma,
            growth: 0.,
        };
        // Digits begin and end with a light and a dark module next to the guards.
        let drawn = self.draw(0, state);
        let ends = [spans[0].clone(), spans[spans.len() - 1].clone()];
        Template {
            sigma,
            ends: Guards::new(&drawn, &ends),
            all: Guards::new(&drawn, spans),
            drawn,
        }
    }

    /// Placements of the guard bars near the ends `inner`, best first, between which `changes`
    /// between light and dark are as many as in a symbol.
    fn placements(
        &self,
        inner: [f32; 2],
        Search { reach, least, .. }: Search,
        changes: &[f32],
    ) -> Vec<State> {
        let bits = self.modules(0);
        let edges = usize_f32((bits ^ bits << 1).count_ones() as usize);
        let plausible = |left: f32, right: f32| {
            let before = |end: f32| changes.partition_point(|at| *at < end);
            CHANGES.contains(&(usize_f32(before(right) - before(left)) / edges))
        };
        let modules = usize_f32(self.symbol.modules());
        let width = inner[1] - inner[0];
        let spans = self.spans();
        let (first, last) = (&spans[0], &spans[spans.len() - 1]);
        let middle = spans[1..spans.len() - 1].first();
        let templates = SIGMAS.map(|sigma| self.template(sigma, &spans));
        let mut all = Vec::new();
        let (mut row, mut sums) = (Vec::new(), Vec::new());
        for k in 0..=f32_usize((1. + 2. * reach - least) * 2. * modules) {
            let wide = width * (least + usize_f32(k) / (2. * modules));
            let step = wide / (modules * usize_f32(SUB));
            // Left ends a sample apart, so that they share the samples.
            let from = (inner[0] - reach * width).max(inner[1] - reach * width - wide);
            let to = (inner[0] + reach * width).min(inner[1] + reach * width - wide);
            if to < from {
                continue;
            }
            let shifts = f32_usize((to - from) / step) + 1;
            let left = |shift: usize| from + usize_f32(shift) * step;
            let mut near: Vec<bool> = (0..shifts)
                .map(|shift| plausible(left(shift), left(shift) + wide))
                .collect();
            if !near.contains(&true) {
                continue;
            }
            row.clear();
            row.extend(
                (0..self.samples() + shifts)
                    .map(|i| interpolate(self.dark, from + place(i) * step * usize_f32(SUB))),
            );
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
            for template in &templates {
                let drawn = &template.drawn;
                for (shift, near) in near.iter_mut().enumerate().filter(|(_, near)| **near) {
                    let ends = [first, last].map(|span| seen(span, drawn, span.start + shift));
                    let middle = middle.map(|span| {
                        let from = span.start + shift - MIDDLE;
                        move |place| seen(span, drawn, from + place)
                    });
                    let (residual, tau) = template.fit(add(ends[0], ends[1]), middle);
                    *near = residual < MAX_GUARDS + NEAR;
                    if residual < MAX_GUARDS {
                        let state = State {
                            left: left(shift),
                            right: left(shift) + wide,
                            tau,
                            curve: 0.,
                            sigma: template.sigma,
                            growth: 0.,
                        };
                        all.push((residual, state));
                    }
                }
            }
        }
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let apart = APART * width / modules;
        let mut out: Vec<State> = Vec::new();
        for (_, state) in all {
            let near = |s: &State| {
                (s.left - state.left).abs() <= apart
                    && (s.right - state.right).abs() <= apart
                    && (s.tau - state.tau).abs() <= 1.
            };
            if !out.iter().any(near) {
                out.push(state);
                if out.len() == self.symbol.placements()[0] {
                    break;
                }
            }
        }
        out
    }

    fn trial(&self, state: State, reversed: bool) -> Trial {
        let seen = self.observe(state);
        let fit = Fit::levels(&self.draw(0, state), &seen, &self.spans());
        Trial {
            state,
            reversed,
            seen,
            fit,
            number: 0,
            lead: 0.,
            short: 0.,
            settled: false,
        }
    }

    /// Whether no digit fits so much worse than the others that it may be another one.
    fn fits_evenly(&self, trial: &Trial) -> bool {
        let drawn = self.draw(trial.number, trial.state);
        let seen = trial.fit.normalized(&trial.seen);
        let mut misfits: Vec<f32> = (0..self.symbol.count())
            .map(|i| {
                let from = (QUIET + self.symbol.digit(i)) * SUB;
                let digit = from..from + 7 * SUB;
                let pairs = seen[digit.clone()].iter().zip(&drawn[digit]);
                pairs.map(|(s, d)| (s - d) * (s - d)).sum::<f32>() / usize_f32(7 * SUB)
            })
            .collect();
        misfits.sort_by(f32::total_cmp);
        let worst = misfits[misfits.len() - 1];
        let most = if self.symbol == Symbol::Ean13 {
            WORST
        } else {
            WORST_SHORT
        };
        worst <= most * trial.lead || worst <= WORST_OF_ALL * misfits[misfits.len() / 2]
    }

    /// Choose the digits that fit the state best.
    fn decode(&self, trial: &mut Trial) {
        let context = self.modules(trial.number);
        let normal = trial.fit.normalized(&trial.seen);
        let ([(cost, number), (next, _)], free) = self.numbers(&normal, trial.state, context);
        trial.lead = next - cost;
        trial.short = cost - free;
        trial.settled = number == trial.number;
        trial.number = number;
        trial.fit = Fit::new(&self.draw(number, trial.state), &trial.seen);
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
        const DAMPING: f32 = 0.01;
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
        let Fit {
            gain, base, slope, ..
        } = trial.fit;
        let mut system = System::<UNKNOWNS>::EMPTY;
        for (i, seen) in trial.seen.iter().enumerate() {
            let t = place(i) / modules;
            let u = 2. * t - 1.;
            let rise = (after[i] - before[i]) / (2. * SIDE);
            let row = [
                (t - 1.) * rise,
                -t * rise,
                (u * u - 1.) * rise,
                (u * u * u - u) * rise,
                gain * blurred[i],
                gain * grown[i],
                gain * drawn[i],
                gain,
                gain * u,
            ];
            system.add(&row, seen - gain * drawn[i] - base - slope * usize_f32(i));
        }
        let Some(step) = system.solve(DAMPING, 1e-3) else {
            return false;
        };
        for share in [1., 0.35] {
            let state = trial.state.moved(&step, share, pitch);
            let seen = self.observe(state);
            let fit = Fit::new(&self.draw(trial.number, state), &seen);
            let saved = trial.fit.residual - fit.residual;
            if saved > 0. {
                let much = saved > LEAST_GAIN * trial.fit.residual;
                (trial.state, trial.seen, trial.fit) = (state, seen, fit);
                return much;
            }
        }
        false
    }
}

/// Module positions along the profile: a 1D projective map through both ends whose
/// middle module lies `tau` modules off the middle of the ends.
#[derive(Clone, Copy)]
struct Geometry {
    left: f32,
    right: f32,
    modules: f32,
    bend: f32,
}

impl Geometry {
    fn new(left: f32, right: f32, modules: f32, tau: f32) -> Self {
        let middle = 0.5 + tau / modules;
        Self {
            left,
            right,
            modules,
            bend: (2. * middle - 1.) / (1. - middle),
        }
    }
    fn at(self, module: f32) -> f32 {
        let t = module / self.modules;
        self.left + (self.right - self.left) * t * (1. + self.bend) / (1. + self.bend * t)
    }
}

/// Modules from the start of the symbol to sample `i`.
fn place(i: usize) -> f32 {
    (usize_f32(i) + 0.5) / usize_f32(SUB) - usize_f32(QUIET)
}

/// Digit `i` of a number, from its last digit.
fn digit(number: Number, i: usize) -> usize {
    usize::try_from(number >> (4 * i) & 15).unwrap_or(0)
}

/// A drawn row scaled to a seen one: `seen = gain * drawn + base + slope * sample`.
#[derive(Clone, Copy)]
struct Fit {
    /// Share of the variance of the seen row left by the drawn one.
    residual: f32,
    gain: f32,
    base: f32,
    slope: f32,
}

impl Fit {
    fn new(drawn: &[f32], seen: &[f32]) -> Self {
        let n = usize_f32(seen.len());
        let centre = (n - 1.) / 2.;
        let places = n * (n * n - 1.) / 12.;
        let mut sums = [0_f32; 7];
        for (i, (&d, &s)) in drawn.iter().zip(seen).enumerate() {
            let x = usize_f32(i) - centre;
            for (sum, term) in sums
                .iter_mut()
                .zip([d, s, d * d, s * s, d * s, d * x, s * x])
            {
                *sum += term;
            }
        }
        let [d, s, dd, ss, ds, dx, sx] = sums;
        // Both without their mean and trend.
        let cross = ds - d * s / n - dx * sx / places;
        let drawn = (dd - d * d / n - dx * dx / places).max(1e-3);
        let seen = (ss - s * s / n - sx * sx / places).max(1e-3);
        let gain = (cross / drawn).max(1e-3);
        let slope = (sx - gain * dx) / places;
        Self {
            residual: 1. - cross.max(0.) * cross / (drawn * seen),
            gain,
            base: (s - gain * d) / n - slope * centre,
            slope,
        }
    }
    /// The gain and base from the samples of `spans` alone.
    fn levels(drawn: &[f32], seen: &[f32], spans: &[Range<usize>]) -> Self {
        let pick = |row: &[f32]| -> Vec<f32> {
            spans
                .iter()
                .flat_map(|s| &row[s.clone()])
                .copied()
                .collect()
        };
        let (drawn, seen) = (pick(drawn), pick(seen));
        let n = usize_f32(drawn.len());
        let (d, s) = (drawn.iter().sum::<f32>(), seen.iter().sum::<f32>());
        let gain = (dot(&drawn, &seen) - d * s / n) / (dot(&drawn, &drawn) - d * d / n);
        let gain = gain.max(1.);
        let base = (s - gain * d) / n;
        Self {
            residual: 1.,
            gain,
            base,
            slope: 0.,
        }
    }
    fn normalized(&self, seen: &[f32]) -> Vec<f32> {
        seen.iter()
            .enumerate()
            .map(|(i, v)| (v - self.base - self.slope * usize_f32(i)) / self.gain)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Symbol, on_wide_margins, read};
    use crate::numeric::usize_f32;

    const EAN13: &str = "10100011010100111010111101111010001001011001101010100001010000101000010111010010000101100110101";
    const EAN8: &str = "1010111011011110101100010011001010101000010100111010000101000100101";
    const UPCE: &str = "101001110100100110111001001101101011110011001010101";

    /// Samples per module and light modules before the symbol in the drawn rows.
    const PITCH: usize = 4;
    const BEFORE: usize = 12;

    /// The gray levels of a symbol whose bars are blurred by a box of 1.75 modules, twice.
    fn row(modules: &str) -> Vec<f32> {
        let light = || std::iter::repeat_n(b'0', BEFORE);
        let sharp: Vec<f32> = light()
            .chain(modules.bytes())
            .chain(light())
            .flat_map(|m| [if m == b'1' { 40. } else { 210. }; PITCH])
            .collect();
        let blur = |row: &[f32]| -> Vec<f32> {
            (0..row.len())
                .map(|i| {
                    let around = &row[i.saturating_sub(3)..(i + 4).min(row.len())];
                    around.iter().sum::<f32>() / usize_f32(around.len())
                })
                .collect()
        };
        blur(&blur(&sharp))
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
    fn a_symbol_around_a_bottle_reads() {
        let flat = row(EAN13);
        let (middle, reach) = (usize_f32(flat.len() - 1) / 2., 0.9_f32);
        // The row of a cylinder that shows 0.9 radians to either side of its middle.
        let bent: Vec<f32> = (0..flat.len())
            .map(|i| {
                let seen = (usize_f32(i) / middle - 1.) * reach.sin();
                crate::blur::interpolate(&flat, (seen.asin() / reach + 1.) * middle)
            })
            .collect();
        let inner = [80., usize_f32(bent.len()) - 80.];
        let found = read(Symbol::Ean13, &bent, inner).map(|found| found.text);
        assert_eq!(found.as_deref(), Some("4006381333931"));
    }

    #[test]
    fn a_symbol_seen_at_an_angle_reads_in_both_directions() {
        for (symbol, modules, expected) in [
            (Symbol::Ean13, EAN13, "4006381333931"),
            (Symbol::Ean8, EAN8, "73513537"),
            (Symbol::Upce, UPCE, "04252614"),
        ] {
            let flat = row(modules);
            let last = usize_f32(flat.len() - 1);
            // The far end of the row is drawn smaller than the near one.
            let mut row: Vec<f32> = (0..flat.len())
                .map(|i| {
                    let t = usize_f32(i) / last;
                    crate::blur::interpolate(&flat, last * t * 0.85 / (1. - 0.15 * t))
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
                for (wide, level) in [(1, 125.), (4, 40.), (8, 210.), (12, 40.), (16, 210.)] {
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
