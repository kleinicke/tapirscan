//! Code 128 read from gray levels, for symbols whose bars and spaces are about one
//! pixel wide: blur and resampling then hide the narrow elements from a threshold.
//!
//! Every character starts with a bar and ends with a space, so each 11-module
//! character is matched alone against all 106 patterns blurred by a Gaussian. The
//! symbol length and a perspective change of the pitch are fitted to the start and
//! stop patterns at the two ends, then refined over all characters. A read needs the
//! best pattern of every character to pass the check character on its own.
use crate::linear::Read;
use crate::numeric::{isize_f32, usize_f32};
use std::sync::OnceLock;

/// Samples per module.
const SUB: usize = 2;
const SUB_I: isize = 2;
const CHAR: usize = 11 * SUB;
const STOP: usize = 13 * SUB;
/// Gaussian blur in modules. The length search tries the sharper ones.
const SIGMAS: [f32; 6] = [0.35, 0.5, 0.65, 0.8, 1.0, 1.3];
const LENGTH_SIGMAS: usize = 4;
/// Longest data in characters, and the module widths in pixels this reader tries:
/// wider modules leave the threshold readers enough to work with.
const MAX_DATA: usize = 40;
const PITCH: [f32; 2] = [0.6, 2.5];
/// Lengths refined over all characters, and the largest mean residual of a read.
const REFINED_LENGTHS: usize = 3;
const MAX_COST: f32 = 0.12;
/// Values per character the refinement chooses among, and its rounds of picking them.
const SHORTLIST: usize = 4;
const ROUNDS: usize = 4;
/// Middle offsets in modules that model a perspective change of the pitch.
const MAX_TAU: f32 = 4.;
const MAX_SHIFT: f32 = 0.75;
/// Dark edges tried as each symbol end, from this fraction of the box outside it.
const END_CANDIDATES: usize = 3;
const END_MARGIN: f32 = 0.05;

/// A read and the ends of its symbol, in samples of the profile.
#[derive(Debug)]
pub struct Found {
    pub read: Read,
    pub ends: [f32; 2],
}

struct Bank {
    chars: Vec<[f32; CHAR]>,
    norms: Vec<f32>,
    stop: [f32; STOP],
    stop_norm: f32,
}

fn modules(pattern: &[u8]) -> Vec<f32> {
    let mut out = Vec::new();
    for (i, &width) in pattern.iter().enumerate() {
        let dark = if i % 2 == 0 { 1. } else { 0. };
        out.extend(std::iter::repeat_n(dark, usize::from(width - b'0')));
    }
    out
}

/// Darkness of `modules` after a space and before `after`, blurred, at `SUB`
/// samples per module; centred to a zero mean. Sample `j` takes `edge(SUB * k - j)`
/// of the dark mass left of the end of module `k`.
fn blurred<const N: usize>(
    modules: &[f32],
    after: f32,
    edge: impl Fn(isize) -> f32,
) -> ([f32; N], f32) {
    let mut sequence = vec![0.];
    sequence.extend_from_slice(modules);
    sequence.push(after);
    let mut out = [0.; N];
    for (j, value) in (0_isize..).zip(out.iter_mut()) {
        *value = (0_isize..)
            .zip(&sequence)
            .map(|(k, &dark)| dark * (edge(SUB_I * k - j) - edge(SUB_I * (k - 1) - j)))
            .sum();
    }
    let mean = out.iter().sum::<f32>() / usize_f32(N);
    for v in &mut out {
        *v -= mean;
    }
    let norm = out.iter().map(|v| v * v).sum();
    (out, norm)
}

fn banks() -> &'static [Bank] {
    static BANKS: OnceLock<Vec<Bank>> = OnceLock::new();
    BANKS.get_or_init(|| {
        SIGMAS
            .iter()
            .map(|&sigma| {
                // The Gaussian mass left of each module end, seen from each sample.
                let reach = 64_isize;
                let table: Vec<f32> = (-reach..=reach)
                    .map(|m| {
                        let modules = (isize_f32(m) - 0.5) / usize_f32(SUB);
                        crate::retail_gray::normal_cdf(modules / sigma)
                    })
                    .collect();
                let edge = |m: isize| table[usize::try_from(m + reach).unwrap_or(0)];
                let (chars, norms) = crate::linear_tables::C128[..106]
                    .iter()
                    .map(|pattern| blurred::<CHAR>(&modules(&pattern[..]), 1., edge))
                    .unzip();
                let (stop, stop_norm) = blurred::<STOP>(&modules(b"2331112"), 0., edge);
                Bank {
                    chars,
                    norms,
                    stop,
                    stop_norm,
                }
            })
            .collect()
    })
}

/// An observation centred to a zero mean, with its energy.
struct Observed<const N: usize> {
    values: [f32; N],
    energy: f32,
}

impl<const N: usize> Observed<N> {
    fn new(mut values: [f32; N]) -> Self {
        let mean = values.iter().sum::<f32>() / usize_f32(N);
        for v in &mut values {
            *v -= mean;
        }
        let energy = values.iter().map(|v| v * v).sum::<f32>().max(1e-6);
        Self { values, energy }
    }
    /// Relative residual after the best non-negative gain of a centred `template`.
    fn residual(&self, template: &[f32; N], norm: f32) -> f32 {
        let dot: f32 = self.values.iter().zip(template).map(|(o, t)| o * t).sum();
        let explained = if dot > 0. { dot * dot / norm } else { 0. };
        (self.energy - explained) / self.energy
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

fn interpolate(dark: &[f32], x: f32) -> f32 {
    let last = dark.len() - 1;
    let x = x.clamp(0., usize_f32(last));
    let i = crate::numeric::f32_usize(x).min(last - 1);
    let t = x - usize_f32(i);
    dark[i] * (1. - t) + dark[i + 1] * t
}

fn observe<const N: usize>(dark: &[f32], geometry: Geometry, first: usize) -> Observed<N> {
    Observed::new(std::array::from_fn(|j| {
        interpolate(
            dark,
            geometry.at(usize_f32(first) + (usize_f32(j) + 0.5) / usize_f32(SUB)),
        )
    }))
}

/// The best value of every character and the mean residual, stop included, choosing
/// each character among `choices` (all values when `None`). Also returns the
/// `SHORTLIST` best values of every character.
fn characters(
    dark: &[f32],
    geometry: Geometry,
    bank: &Bank,
    data: usize,
    choices: Option<&[[usize; SHORTLIST]]>,
) -> (Vec<[usize; SHORTLIST]>, f32) {
    let stop = observe::<STOP>(dark, geometry, 11 * (data + 2));
    let mut total = stop.residual(&bank.stop, bank.stop_norm);
    let mut best = Vec::with_capacity(data + 2);
    for c in 0..data + 2 {
        let observed = observe::<CHAR>(dark, geometry, 11 * c);
        let cost = |v: usize| observed.residual(&bank.chars[v], bank.norms[v]);
        if let Some(choices) = choices {
            total += choices[c]
                .iter()
                .map(|&v| cost(v))
                .fold(f32::INFINITY, f32::min);
            continue;
        }
        let mut list = [(0, f32::INFINITY); SHORTLIST];
        for v in if c == 0 { 103..106 } else { 0..103 } {
            let cost = cost(v);
            if cost < list[SHORTLIST - 1].1 {
                let at = list.partition_point(|e| e.1 <= cost);
                list.copy_within(at..SHORTLIST - 1, at + 1);
                list[at] = (v, cost);
            }
        }
        // A start has only three values; the shortlist repeats the best.
        let first = list[0].0;
        best.push(list.map(|(v, c)| if c.is_finite() { v } else { first }));
        total += list[0].1;
    }
    (best, total / usize_f32(data + 3))
}

/// Candidate symbol ends: the first dark edges met from just outside each end of the
/// located box (`inner`, in samples) inwards. Boxes often take in some margin.
fn ends(dark: &[f32], inner: [f32; 2]) -> (Vec<f32>, Vec<f32>) {
    let last = dark.len() - 1;
    let a = crate::numeric::f32_usize(inner[0].max(0.));
    let b = crate::numeric::f32_usize(inner[1]).min(last);
    let Some(mut inside) = dark.get(a..=b).map(<[f32]>::to_vec) else {
        return (Vec::new(), Vec::new());
    };
    if inside.len() < 20 {
        return (Vec::new(), Vec::new());
    }
    inside.sort_unstable_by(f32::total_cmp);
    let quantile = |q: f32| inside[crate::numeric::f32_usize(q * usize_f32(inside.len() - 1))];
    let middle = f32::midpoint(quantile(0.05), quantile(0.95));
    let margin = END_MARGIN * (inner[1] - inner[0]);
    let from = crate::numeric::f32_usize((inner[0] - margin).max(1.));
    let to = crate::numeric::f32_usize(inner[1] + margin).min(last - 1);
    // Sub-sample position where the darkness between `outside` and `at` crosses the middle.
    let cross = |outside: usize, at: usize| {
        let (d0, d1) = (dark[outside], dark[at]);
        let t = (middle - d0) / (d1 - d0);
        usize_f32(outside) + (usize_f32(at) - usize_f32(outside)) * t
    };
    let lefts: Vec<f32> = (from..=to)
        .filter(|&i| dark[i - 1] <= middle && dark[i] > middle)
        .take(END_CANDIDATES)
        .map(|i| cross(i - 1, i))
        .collect();
    let rights: Vec<f32> = (from..=to)
        .rev()
        .filter(|&i| dark[i + 1] <= middle && dark[i] > middle)
        .take(END_CANDIDATES)
        .map(|i| cross(i + 1, i))
        .collect();
    (lefts, rights)
}

struct Fit {
    cost: f32,
    values: Vec<usize>,
    geometry: Geometry,
}

/// The moves of coordinate descent from `state` within the search bounds.
fn moves((s, t, l, r): State) -> impl Iterator<Item = State> {
    [
        (s, t - 0.5, l, r),
        (s, t + 0.5, l, r),
        (s, t, l - 0.25, r),
        (s, t, l + 0.25, r),
        (s, t, l, r - 0.25),
        (s, t, l, r + 0.25),
        (s.wrapping_sub(1), t, l, r),
        (s + 1, t, l, r),
    ]
    .into_iter()
    .filter(|&(s, t, l, r)| {
        s < SIGMAS.len() && t.abs() <= MAX_TAU && l.abs() <= MAX_SHIFT && r.abs() <= MAX_SHIFT
    })
}

/// Coordinate descent of `cost` from `state`.
fn descend(mut state: State, mut cost: f32, objective: impl Fn(State) -> f32) -> (State, f32) {
    for _ in 0..12 {
        let best = moves(state)
            .map(|m| (m, objective(m)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((m, c)) if c < cost => (state, cost) = (m, c),
            _ => break,
        }
    }
    (state, cost)
}

/// Refine blur, perspective and both ends of one length: coordinate descent with
/// each character limited to its shortlist, then the shortlists picked again, until
/// the best values settle.
fn refine(dark: &[f32], ends: [f32; 2], data: usize, sigma: usize, tau: f32) -> Fit {
    let modules = usize_f32(11 * data + 35);
    let pitch = (ends[1] - ends[0]) / modules;
    let geometry = |(_, tau, left, right): State| {
        Geometry::new(
            ends[0] + left * pitch,
            ends[1] + right * pitch,
            modules,
            tau,
        )
    };
    let fit = |state: State, choices: Option<&[[usize; SHORTLIST]]>| {
        characters(dark, geometry(state), &banks()[state.0], data, choices)
    };
    let mut state: State = (sigma, tau, 0., 0.);
    let (mut lists, mut cost) = fit(state, None);
    for _ in 0..ROUNDS {
        let held = |m: State| fit(m, Some(&lists)).1;
        state = descend(state, held(state), held).0;
        let (next, next_cost) = fit(state, None);
        cost = next_cost;
        let settled = next.iter().zip(&lists).all(|(a, b)| a[0] == b[0]);
        lists = next;
        if settled {
            break;
        }
    }
    Fit {
        cost,
        values: lists.iter().map(|list| list[0]).collect(),
        geometry: geometry(state),
    }
}

/// Blur index, tau and the shifts of both ends in modules.
type State = (usize, f32, f32, f32);

/// Pitches (samples per module) of the end tables: a geometric grid.
struct Pitches {
    first: f32,
    ratio: f32,
    count: usize,
}

impl Pitches {
    fn new(px_per_sample: f32) -> Self {
        let ratio = 1.015_f32;
        let first = PITCH[0] / px_per_sample;
        let count = crate::numeric::f32_usize((PITCH[1] / PITCH[0]).ln() / ratio.ln()) + 1;
        Self {
            first,
            ratio,
            count,
        }
    }
    fn pitch(&self, index: usize) -> f32 {
        self.first * self.ratio.powi(crate::numeric::usize_i32(index))
    }
    fn index(&self, pitch: f32) -> Option<usize> {
        let index = ((pitch / self.first).ln() / self.ratio.ln()).round();
        (index >= 0. && index < usize_f32(self.count)).then(|| crate::numeric::f32_usize(index))
    }
}

/// Residual of the start (`stop` false, from `end` on) or the stop pattern (up to
/// `end`) at each pitch, for the blurs of the length search.
fn end_table(dark: &[f32], end: f32, stop: bool, pitches: &Pitches) -> Vec<[f32; LENGTH_SIGMAS]> {
    (0..pitches.count)
        .map(|index| {
            let pitch = pitches.pitch(index);
            if stop {
                let observed = Observed::<STOP>::new(std::array::from_fn(|j| {
                    let module = 13. - (usize_f32(j) + 0.5) / usize_f32(SUB);
                    interpolate(dark, end - pitch * module)
                }));
                std::array::from_fn(|sigma| {
                    let bank = &banks()[sigma];
                    observed.residual(&bank.stop, bank.stop_norm)
                })
            } else {
                let observed = Observed::<CHAR>::new(std::array::from_fn(|j| {
                    interpolate(dark, end + pitch * (usize_f32(j) + 0.5) / usize_f32(SUB))
                }));
                std::array::from_fn(|sigma| {
                    let bank = &banks()[sigma];
                    (103..106)
                        .map(|v| observed.residual(&bank.chars[v], bank.norms[v]))
                        .fold(f32::INFINITY, f32::min)
                })
            }
        })
        .collect()
}

/// Candidate lengths between two ends: (end cost, data characters, blur, tau). The
/// pitch at each end of a perspective geometry selects the tabulated end residuals.
fn lengths(
    ends: [f32; 2],
    tables: [&[[f32; LENGTH_SIGMAS]]; 2],
    pitches: &Pitches,
) -> Vec<(f32, usize, usize, f32)> {
    let mut out = Vec::new();
    let width = ends[1] - ends[0];
    for data in 1..=MAX_DATA {
        let modules = usize_f32(11 * data + 35);
        let mut best = (f32::INFINITY, data, 0, 0.);
        for step in 0..17 {
            let tau = usize_f32(step).mul_add(0.5, -MAX_TAU);
            let bend = Geometry::new(ends[0], ends[1], modules, tau).bend;
            let mean = width / modules;
            let (Some(left), Some(right)) = (
                pitches.index(mean * (1. + bend)),
                pitches.index(mean / (1. + bend)),
            ) else {
                continue;
            };
            let ends = tables[0][left].iter().zip(&tables[1][right]);
            for (sigma, (start, stop)) in ends.enumerate() {
                let cost = start + stop;
                if cost < best.0 {
                    best = (cost, data, sigma, tau);
                }
            }
        }
        if best.0.is_finite() {
            out.push(best);
        }
    }
    out
}

/// The read of a fit whose values pass the check on their own and say no control
/// characters but FNC1.
fn accept(fit: &Fit) -> Option<Read> {
    let (check, values) = fit.values.split_last()?;
    let sum = values[0]
        + values
            .iter()
            .enumerate()
            .skip(1)
            .map(|(i, &v)| i * v)
            .sum::<usize>();
    if sum % 103 != *check {
        return None;
    }
    let read = crate::linear::code128_read(values, fit.cost)?;
    (!read.text.chars().any(|c| c.is_control() && c != '\x1d')).then_some(read)
}

/// Read a Code 128 symbol from `profile` (gray levels, light high) sampled along its
/// axis; `inner` holds the sample positions of the located box ends.
#[must_use]
pub fn read(profile: &[f32], inner: [f32; 2], px_per_sample: f32) -> Option<Found> {
    let last = usize_f32(profile.len().checked_sub(1)?);
    // Boxes may take in some margin, but not this much.
    let longest = usize_f32(11 * MAX_DATA + 35);
    if 0.8 * (inner[1] - inner[0]) * px_per_sample > longest * PITCH[1] {
        return None;
    }
    let forward: Vec<f32> = profile.iter().map(|v| 255. - v).collect();
    let backward: Vec<f32> = forward.iter().rev().copied().collect();
    let directions = [
        (forward, inner),
        (backward, [last - inner[1], last - inner[0]]),
    ];
    let pitches = Pitches::new(px_per_sample);
    let mut candidates = Vec::new();
    for (direction, (dark, inner)) in directions.iter().enumerate() {
        let (lefts, rights) = ends(dark, *inner);
        let starts: Vec<_> = lefts
            .iter()
            .map(|&end| end_table(dark, end, false, &pitches))
            .collect();
        let stops: Vec<_> = rights
            .iter()
            .map(|&end| end_table(dark, end, true, &pitches))
            .collect();
        for (&left, start) in lefts.iter().zip(&starts) {
            for (&right, stop) in rights.iter().zip(&stops) {
                if right > left + 20. {
                    for length in lengths([left, right], [start, stop], &pitches) {
                        candidates.push((length, direction, [left, right]));
                    }
                }
            }
        }
    }
    candidates.sort_by(|a, b| a.0.0.total_cmp(&b.0.0));
    let mut fits: Vec<_> = candidates
        .iter()
        .take(REFINED_LENGTHS)
        .map(|&((_, data, sigma, tau), direction, ends)| {
            (
                refine(&directions[direction].0, ends, data, sigma, tau),
                direction,
            )
        })
        .filter(|(fit, _)| fit.cost < MAX_COST)
        .collect();
    fits.sort_by(|a, b| a.0.cost.total_cmp(&b.0.cost));
    let (fit, read, direction) = fits.into_iter().find_map(|(fit, direction)| {
        let read = accept(&fit)?;
        Some((fit, read, direction))
    })?;
    let mut ends = [fit.geometry.at(0.), fit.geometry.at(fit.geometry.modules)];
    if direction == 1 {
        ends = [last - ends[1], last - ends[0]];
    }
    Some(Found { read, ends })
}

#[cfg(test)]
mod tests {
    use crate::linear_tables::C128;
    use crate::numeric::usize_f32;

    /// Gray levels of a Code 128 symbol of Code Set B `text` with modules `pitch`
    /// pixels wide, blurred, with a little ripple; and the sample positions of its
    /// ends. `check` adds to the check character.
    fn profile(text: &str, pitch: f32, check: usize) -> (Vec<f32>, [f32; 2]) {
        let values: Vec<usize> = std::iter::once(104)
            .chain(text.bytes().map(|c| usize::from(c - 32)))
            .collect();
        let sum = values[0]
            + values
                .iter()
                .enumerate()
                .skip(1)
                .map(|(i, &v)| i * v)
                .sum::<usize>();
        let mut widths = Vec::new();
        for v in values.into_iter().chain([(sum + check) % 103]) {
            widths.extend(C128[v].map(|d| d - b'0'));
        }
        widths.extend([2, 3, 3, 1, 1, 1, 2]);
        let quiet = 12. * pitch;
        let mut edges = vec![quiet];
        for &w in &widths {
            edges.push(edges[edges.len() - 1] + f32::from(w) * pitch);
        }
        let length = crate::numeric::f32_usize((edges[edges.len() - 1] + quiet).ceil());
        let sigma = 0.8;
        let gray = (0..length)
            .map(|i| {
                let x = usize_f32(i) + 0.5;
                let dark: f32 = edges
                    .windows(2)
                    .step_by(2)
                    .map(|bar| {
                        crate::retail_gray::normal_cdf((bar[1] - x) / sigma)
                            - crate::retail_gray::normal_cdf((bar[0] - x) / sigma)
                    })
                    .sum();
                let ripple = 6. * (usize_f32(i) * 2.3).sin();
                220. - 170. * dark + ripple
            })
            .collect();
        (gray, [quiet - 3., edges[edges.len() - 1] + 3.])
    }

    #[test]
    fn modules_near_one_pixel_read_in_both_directions() {
        for (text, pitch) in [("Tapir-128", 1.15), ("small 1px code", 1.0), ("x7", 1.4)] {
            let (mut gray, ends) = profile(text, pitch, 0);
            let found = super::read(&gray, ends, 1.).expect(text);
            assert_eq!(found.read.text, text);
            assert!(
                (found.ends[0] - ends[0] - 3.).abs() < pitch,
                "{:?}",
                found.ends
            );
            gray.reverse();
            let last = usize_f32(gray.len() - 1);
            let found = super::read(&gray, [last - ends[1], last - ends[0]], 1.).expect(text);
            assert_eq!(found.read.text, text);
        }
    }

    #[test]
    fn a_wrong_check_or_a_blank_reads_nothing() {
        let (gray, ends) = profile("Tapir-128", 1.15, 1);
        assert!(super::read(&gray, ends, 1.).is_none());
        assert!(super::read(&vec![200.; gray.len()], ends, 1.).is_none());
    }
}
