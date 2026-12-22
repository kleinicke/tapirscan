//! EAN-13 (with UPC-A), EAN-8 and UPC-E read from gray levels: the whole symbol is drawn
//! with blurred bars and compared with the row, so blur that merges the bars, or modules
//! under a pixel wide, do not matter as they do to a threshold.
//!
//! The guard bars alone place the symbol. The digits that fit best and pass the check
//! digit are then refined together with the symbol's ends, perspective, blur and bar
//! growth. A read needs the whole symbol to fit, the digits to lead every other number
//! that passes the check, hardly any number that fails it to fit better, and no other
//! placement to fit nearly as well with another number.
use crate::gray_linear::{Geometry, dot, interpolate, phi};
use crate::numeric::{f32_usize, usize_f32};
use std::ops::Range;

/// Samples per module.
const SUB: usize = 2;
/// Blurs tried for the guard bars, in modules, the others only near a fit of the first.
const SIGMAS: [f32; 3] = [0.75, 0.45, 1.15];
const NEAR: f32 = 0.3;
/// The most by which bars are wider or narrower than drawn, in modules.
const GROWTH: f32 = 0.5;
/// The most for the short symbols, which other codes imitate with wide or narrow bars.
const SHORT_GROWTH: f32 = 0.3;
/// Light modules beyond both ends that count in the fit.
const QUIET: usize = 3;
/// Ends searched around those of the box, in shares of the symbol, and the least width.
const REACH: f32 = 0.25;
const MIN_WIDTH: f32 = 0.6;
/// Placements refined, their least distance in modules, and the largest residual of
/// the guard bars.
const PLACEMENTS: usize = 6;
const APART: f32 = 0.8;
const MAX_GUARDS: f32 = 0.5;
/// Placements left after each round of the refinement; the last rounds keep the last.
const KEPT: [usize; 10] = [6, 3, 2, 2, 2, 2, 2, 2, 2, 2];
/// Steps of the refinement in modules.
const STEPS: [f32; 3] = [0.5, 0.25, 0.12];
/// How much better than the read a number that fails the check may fit, in leads.
const MAX_SHORT: f32 = 0.1;
/// How much larger the residual of another number at the other placement kept must be.
const RIVAL: f32 = 1.5;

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
    /// Drawn digits.
    fn count(self) -> usize {
        match self {
            Self::Ean13 => 12,
            Self::Ean8 => 8,
            Self::Upce => 6,
        }
    }
    fn modules(self) -> usize {
        match self {
            Self::Ean13 => 95,
            Self::Ean8 => 67,
            Self::Upce => 51,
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
    /// The largest residual of a read, and its least lead: without a residual, and more
    /// for each part of one.
    fn limits(self) -> (f32, f32, f32) {
        match self {
            Self::Ean13 => (0.25, 0.005, 0.1),
            Self::Ean8 => (0.2, 0.005, 0.2),
            Self::Upce => (0.25, 0.005, 0.3),
        }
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
    let forward: Vec<f32> = profile.iter().map(|v| 255. - v).collect();
    let backward: Vec<f32> = forward.iter().rev().copied().collect();
    let last = usize_f32(profile.len() - 1);
    let readers = [&forward, &backward].map(|dark| Reader { symbol, dark });
    let forwards = readers[0].placements(inner);
    // Only the guard bars of UPC-E tell the directions apart.
    let backwards = if symbol == Symbol::Upce {
        readers[1].placements([last - inner[1], last - inner[0]])
    } else {
        let mirrored = |s: &State| State {
            left: last - s.right,
            right: last - s.left,
            ..*s
        };
        forwards.iter().map(mirrored).collect()
    };
    let mut trials: Vec<Trial> = Vec::new();
    trials.extend(forwards.into_iter().map(|s| readers[0].trial(s, false)));
    trials.extend(backwards.into_iter().map(|s| readers[1].trial(s, true)));
    for kept in KEPT {
        for trial in trials.iter_mut().filter(|t| !t.settled) {
            readers[usize::from(trial.reversed)].refine(trial);
        }
        trials.sort_by(|a, b| a.fit.residual.total_cmp(&b.fit.residual));
        trials.truncate(kept);
        if trials.iter().all(|t| t.settled) {
            break;
        }
    }
    let best = trials.first().filter(|t| t.convinces(symbol))?;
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

/// Blurred bar edges at the sample positions within [`Edges::REACH`] modules.
struct Edges {
    rise: [[f32; SUB]; Self::SPAN],
    fall: [[f32; SUB]; Self::SPAN],
}

impl Edges {
    const REACH: usize = 5;
    const SPAN: usize = 2 * Self::REACH + 1;
    /// Bars blurred by `sigma` modules and wider by `growth` modules than drawn.
    fn new(sigma: f32, growth: f32) -> Self {
        let table = |shift: f32| {
            std::array::from_fn(|k| {
                std::array::from_fn(|s| {
                    // The sample lies `s` samples into the module `REACH - k` past the edge.
                    let past = usize_f32(Self::REACH) - usize_f32(k)
                        + (usize_f32(s) + 0.5) / usize_f32(SUB);
                    phi((past + shift) / sigma)
                })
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
        // Shifted so that every edge in reach has a module before it.
        let bits = bits << (QUIET + Self::REACH + 1);
        for (at, samples) in (from..).zip(out.as_chunks_mut::<SUB>().0) {
            let window = bits >> at;
            *samples = [if window & 1 == 1 { 1. } else { 0. }; SUB];
            for (k, (rise, fall)) in self.rise.iter().zip(&self.fall).enumerate() {
                match (window >> k) & 3 {
                    0b10 => samples.iter_mut().zip(rise).for_each(|(v, e)| *v += e),
                    0b01 => samples.iter_mut().zip(fall).for_each(|(v, e)| *v -= e),
                    _ => {}
                }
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
    sigma: f32,
    growth: f32,
}

impl State {
    fn plausible(self) -> bool {
        self.tau.abs() <= 5. && self.growth.abs() <= GROWTH && (0.25..2.5).contains(&self.sigma)
    }
}

/// The drawn digits in groups of four bits, the last lowest, and from [`SETS`] on a bit
/// for each digit in set B.
type Number = u64;
const SETS: u32 = 48;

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
    /// Whether the drawn symbol explains the row and its digits lead clearly.
    fn convinces(&self, symbol: Symbol) -> bool {
        let (most, least, slope) = symbol.limits();
        let residual = self.fit.residual;
        residual < most
            && self.lead > least + slope * residual
            && self.short <= MAX_SHORT * self.lead
            && (symbol == Symbol::Ean13 || self.state.growth.abs() <= SHORT_GROWTH)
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
        (0..self.samples())
            .map(|i| interpolate(self.dark, geometry.at(place(i))))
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
        let costs = |i: usize, set: fn(usize) -> Modules| -> Costs {
            let at = self.symbol.digit(i);
            let seen = &seen[(QUIET + at) * SUB..][..7 * SUB];
            std::array::from_fn(|v| {
                let bits = context & !(0x7f << at) | set(v) << at;
                let mut drawn = [0.; 7 * SUB];
                edges.draw(bits, QUIET + at, &mut drawn);
                let sum: f32 = drawn.iter().zip(seen).map(|(a, b)| (a - b) * (a - b)).sum();
                sum / usize_f32(7 * SUB)
            })
        };
        let left = |set: fn(usize) -> Modules| -> Vec<Costs> {
            (0..half).map(|i| costs(i, set)).collect()
        };
        let a = left(set_a);
        if self.symbol == Symbol::Upce {
            let b = left(set_b);
            let free = UPCE_PARITY
                .map(|p| chosen(p, &a, &b).map(least).sum::<f32>())
                .into_iter()
                .fold(f32::INFINITY, f32::min);
            return (upce(&a, &b), free);
        }
        let c: Vec<Costs> = (half..2 * half).map(|i| costs(i, set_c)).collect();
        let right = cheapest(c.iter().zip(WEIGHTS));
        let rest: f32 = c.iter().map(least).sum();
        let mut free = f32::INFINITY;
        let mut best = NONE;
        let mut join = |left: &[Two; 10], first: usize, parity: u8| {
            for (sum, list) in left.iter().enumerate() {
                for &(cost, digits) in list.iter().filter(|e| e.0.is_finite()) {
                    for &(more, rest) in &right[(20 - sum - first) % 10] {
                        let number = digits << (4 * half) | rest | Number::from(parity) << SETS;
                        insert(&mut best, (cost + more, number));
                    }
                }
            }
        };
        if self.symbol == Symbol::Ean8 {
            free = a.iter().map(least).sum::<f32>() + rest;
            join(&cheapest(a.iter().zip(WEIGHTS)), 0, 0);
        } else {
            let b = left(set_b);
            for (first, parity) in PARITY.into_iter().enumerate() {
                let sets = chosen(parity, &a, &b);
                free = free.min(sets.clone().map(least).sum::<f32>() + rest);
                join(&cheapest(sets.zip(WEIGHTS)), first, parity);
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

    /// Placements of the guard bars near the ends `inner`, best first.
    fn placements(&self, inner: [f32; 2]) -> Vec<State> {
        let modules = usize_f32(self.symbol.modules());
        let width = inner[1] - inner[0];
        let spans = self.spans();
        let count = spans.iter().map(Range::len).sum::<usize>();
        // Digits begin and end with a light and a dark module next to the guards.
        let templates = SIGMAS.map(|sigma| {
            let state = State {
                left: 0.,
                right: 0.,
                tau: 0.,
                sigma,
                growth: 0.,
            };
            let mut drawn = self.draw(0, state);
            let picked = || spans.iter().flat_map(Range::clone);
            let mean = picked().map(|i| drawn[i]).sum::<f32>() / usize_f32(count);
            for v in &mut drawn {
                *v -= mean;
            }
            let norm: f32 = picked().map(|i| drawn[i] * drawn[i]).sum();
            (sigma, drawn, norm)
        });
        let mut all = Vec::new();
        for k in 0..=f32_usize((1. + 2. * REACH - MIN_WIDTH) * 2. * modules) {
            let wide = width * (MIN_WIDTH + usize_f32(k) / (2. * modules));
            let step = wide / (modules * usize_f32(SUB));
            // Left ends a sample apart, so that they share the samples.
            let first = (inner[0] - REACH * width).max(inner[1] - REACH * width - wide);
            let last = (inner[0] + REACH * width).min(inner[1] + REACH * width - wide);
            if last < first {
                continue;
            }
            let shifts = f32_usize((last - first) / step) + 1;
            let row: Vec<f32> = (0..self.samples() + shifts)
                .map(|i| interpolate(self.dark, first + place(i) * step * usize_f32(SUB)))
                .collect();
            let mut sums = vec![(0., 0.)];
            sums.extend(row.iter().scan((0., 0.), |(sum, square), v| {
                *sum += v;
                *square += v * v;
                Some((*sum, *square))
            }));
            for shift in 0..shifts {
                let (mut sum, mut square) = (0., 0.);
                for span in &spans {
                    let (from, to) = (sums[span.start + shift], sums[span.end + shift]);
                    sum += to.0 - from.0;
                    square += to.1 - from.1;
                }
                let energy = (square - sum * sum / usize_f32(count)).max(1.);
                for (sigma, drawn, norm) in &templates {
                    let product: f32 = spans
                        .iter()
                        .map(|s| dot(&row[s.start + shift..s.end + shift], &drawn[s.clone()]))
                        .sum();
                    let residual = 1. - product.max(0.) * product / (norm * energy);
                    if residual > MAX_GUARDS + NEAR {
                        break;
                    }
                    if residual < MAX_GUARDS {
                        let left = first + usize_f32(shift) * step;
                        let right = left + wide;
                        let state = State {
                            left,
                            right,
                            tau: 0.,
                            sigma: *sigma,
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
                (s.left - state.left).abs() <= apart && (s.right - state.right).abs() <= apart
            };
            if !out.iter().any(near) {
                out.push(state);
                if out.len() == PLACEMENTS {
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

    /// Fit the digits, then the state.
    fn refine(&self, trial: &mut Trial) {
        let context = self.modules(trial.number);
        let normal = trial.fit.normalized(&trial.seen);
        let ([(cost, number), (next, _)], free) = self.numbers(&normal, trial.state, context);
        trial.lead = next - cost;
        trial.short = cost - free;
        trial.settled = number == trial.number;
        trial.number = number;
        let mut drawn = self.draw(number, trial.state);
        trial.fit = Fit::new(&drawn, &trial.seen);
        if trial.settled {
            return;
        }
        for step in STEPS {
            let width = trial.state.right - trial.state.left;
            let pitch = width / usize_f32(self.symbol.modules()) * step;
            for _ in 0..2 {
                let mut moved = false;
                for (part, step) in (0..5).flat_map(|part| [(part, -step), (part, step)]) {
                    let mut state = trial.state;
                    match part {
                        0 => state.left += pitch.copysign(step),
                        1 => state.right += pitch.copysign(step),
                        2 => state.tau += 2. * step,
                        3 => state.sigma *= 1. + 0.3 * step,
                        _ => state.growth += 0.4 * step,
                    }
                    if !state.plausible() {
                        continue;
                    }
                    if part < 3 {
                        let seen = self.observe(state);
                        let fit = Fit::new(&drawn, &seen);
                        if fit.residual < trial.fit.residual {
                            (trial.state, trial.seen, trial.fit, moved) = (state, seen, fit, true);
                        }
                    } else {
                        let redrawn = self.draw(number, state);
                        let fit = Fit::new(&redrawn, &trial.seen);
                        if fit.residual < trial.fit.residual {
                            (trial.state, drawn, trial.fit, moved) = (state, redrawn, fit, true);
                        }
                    }
                }
                if !moved {
                    break;
                }
            }
        }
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
    use super::{Symbol, read};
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
