//! Where the bars of a symbol may lie in a band: every number of bars laid between the ends
//! of the band with a little play, and drawn along strips of it with the bars that fit best.
//! A drawing costs no more than a few lookups for each bar, so all of them can be tried.
use super::bands::{Band, Frame};
use super::fit::{Group, Kind};
use crate::multiformat::blur::{System, bell, dot, interpolate, phi};
use crate::multiformat::four_state::Piece;
use crate::multiformat::numeric::{f32_usize, f64_f32, usize_f32};
use std::array::from_fn;
use std::f32::consts::TAU;
use std::ops::Range;

/// Spacing of the samples along the band in pixels, and samples across a strip.
const STEP: f32 = 0.5;
const ACROSS: usize = 4;
/// Bars apart from which two no longer overlap.
const LAGS: usize = 4;
/// Most choices of one half of a group: two or three tall bars of five.
const CHOICES: usize = 20;
/// Shares of the height of a band that show the upper part of the bars, what all of them
/// cross and the lower part; two kinds of bars differ in the upper part alone.
const STRIPS: [[f32; 2]; 3] = [[0.08, 0.3], [0.42, 0.58], [0.7, 0.92]];
const TWO_STRIPS: [[f32; 2]; 2] = [[0.1, 0.4], [0.6, 0.9]];
/// The paper above and below a band.
const PAPER: [[f32; 2]; 2] = [[-0.3, -0.15], [1.15, 1.3]];
/// Darkness of the strips that only some bars cross, about half of them or two or three of
/// five, as shares of the darkness of the one that all cross. Print of other kinds is about
/// as dark near its edges as in its middle.
const LEVELS: Range<f32> = 0.4..0.74;
const TWO_LEVELS: Range<f32> = 0.3..0.8;
/// Darkness of the parts along the strip that all bars cross, as shares of its mean.
const PARTS: usize = 8;
const EVEN: Range<f32> = 0.25..1.7;
/// Least mean darkness of that strip above the paper.
const MIN_DARK: f32 = 5.;

/// A way to lay the bars of a symbol into a band.
#[derive(Clone)]
pub(super) struct Start {
    pub kind: Kind,
    /// The middles of the first, the middle and the last bar, in pixels from the middle of
    /// the band.
    pub places: [f32; 3],
    pub blur: f32,
    /// Which bars have an upper and a lower part.
    pub states: [Vec<f32>; 2],
    /// Mean square of what the drawing leaves.
    noise: f32,
}

/// The gray levels along the strips of a band from `from` on, less their mean.
struct Strips {
    from: f32,
    /// The first sample inside the band.
    first: usize,
    dark: Vec<Vec<f32>>,
    squares: f32,
    count: f32,
    /// How much darker than the paper the strip is that all bars cross.
    full: f32,
    /// Squares of what the strips vary by inside the band, each about its mean.
    within: f32,
}

fn strips(two: bool) -> &'static [[f32; 2]] {
    if two { &TWO_STRIPS } else { &STRIPS }
}

/// Places of the samples across a strip, in heights of the band.
fn across([top, bottom]: [f32; 2]) -> [f32; ACROSS] {
    from_fn(|k| top + (bottom - top) * (usize_f32(k) + 0.5) / usize_f32(ACROSS))
}

fn mean(values: &[f32]) -> f32 {
    values.iter().sum::<f32>() / usize_f32(values.len())
}

impl Strips {
    /// The strips of a band, if they are as dark as bars of some kinds make them.
    fn new(frame: &Frame<'_>, band: &Band, two: bool) -> Option<Self> {
        let pad = 0.4 * band.height + 1.5;
        let from = -band.length / 2. - pad;
        let count = f32_usize((band.length + 2. * pad) / STEP) + 1;
        let strip = |strip: [f32; 2]| -> Vec<f32> {
            frame.strip_of(band, across(strip).into_iter(), (from, STEP), count)
        };
        let mut dark: Vec<Vec<f32>> = strips(two).iter().map(|&s| strip(s)).collect();

        let first = f32_usize(pad / STEP) + 1;
        let inside = first..count - first;
        let [above, below] = PAPER.map(|s| mean(&strip(s)[inside.clone()]));
        let mut paper = above.min(below);
        if two {
            // Print next to a symbol darkens its paper; it also shows between short bars.
            let mut upper = dark[0][inside.clone()].to_vec();
            let light = upper.len() / 10;
            paper = paper.min(*upper.select_nth_unstable_by(light, f32::total_cmp).1);
        }
        let all = &dark[1][inside.clone()];
        let full = mean(all) - paper;
        let level = |strip: &[f32]| (mean(strip) - paper) / full;
        let (levels, some) = if two {
            (TWO_LEVELS, &[0][..])
        } else {
            (LEVELS, &[0, 2][..])
        };
        let fits = full > MIN_DARK
            && some
                .iter()
                .all(|&s| levels.contains(&level(&dark[s][inside.clone()])))
            && all
                .chunks_exact(all.len() / PARTS)
                .all(|part| EVEN.contains(&level(part)));
        if !fits {
            return None;
        }
        let spread = |strip: &Vec<f32>| {
            let middle = mean(&strip[inside.clone()]);
            let off = strip[inside.clone()].iter().map(|d| d - middle);
            off.map(|d| d * d).sum::<f32>()
        };
        let within = dark.iter().map(spread).sum();
        let middle = dark.iter().map(|strip| mean(strip)).sum::<f32>() / usize_f32(dark.len());
        dark.iter_mut().flatten().for_each(|d| *d -= middle);
        Some(Self {
            from,
            first,
            squares: dark.iter().flatten().map(|d| d * d).sum(),
            count: usize_f32(dark.len() * count),
            dark,
            full,
            within,
        })
    }

    /// What bars at an even `pitch` leave of the strip that all of them cross, as a share of
    /// its darkness: the mean square beside a wave that may change along the strip.
    fn uneven(&self, pitch: f32) -> f32 {
        let dark = &self.dark[1];
        let first = self.first + f32_usize(pitch / STEP);
        let dark = &dark[first..dark.len() - first];
        let mut wave = System::<6>::EMPTY;
        let mut squares = 0.;
        for (i, &dark) in dark.iter().enumerate() {
            let along = usize_f32(i) / usize_f32(self.dark[1].len()) - 0.5;
            let (sin, cos) = (TAU * usize_f32(i) * STEP / pitch).sin_cos();
            wave.add(&[1., along, cos, sin, along * cos, along * sin], dark);
            squares += dark * dark;
        }
        let met = wave.right;
        let fit = wave.solve(1e-6, 1e-6).unwrap_or_default();
        (squares - dot(&fit, &met)) / usize_f32(dark.len()) / (self.full * self.full)
    }

    /// The slant of the band with which its bars make the strongest wave of one of the
    /// `pitches`.
    fn slant(&self, band: &Band, pitches: &[f32]) -> f32 {
        /// Slants to each side, and how far they are apart.
        const SLANTS: usize = 16;
        const APART: f32 = 0.015;
        /// Every so many samples.
        const EVERY: usize = 2;
        let dark = &self.dark[1];
        let count = (dark.len() - 2 * self.first) / EVERY;
        let angles = |pitch: &f32| {
            let turn = TAU * usize_f32(EVERY) * STEP / pitch;
            (0..count).map(move |i| turn * usize_f32(i))
        };
        let wave = |pitch: &f32| -> [Vec<f32>; 2] {
            [
                angles(pitch).map(f32::cos).collect(),
                angles(pitch).map(f32::sin).collect(),
            ]
        };
        let waves: Vec<[Vec<f32>; 2]> = pitches.iter().map(wave).collect();
        let strength = |slant: f32| {
            let band = Band { slant, ..*band };
            let even = |i: usize| {
                let at = self.from + usize_f32(self.first + EVERY * i) * STEP;
                interpolate(dark, (band.place(at) - self.from) / STEP)
            };
            let mut even: Vec<f32> = (0..count).map(even).collect();
            let middle = mean(&even);
            for dark in &mut even {
                *dark -= middle;
            }
            let power = |wave: &[Vec<f32>; 2]| wave.iter().map(|w| dot(w, &even).powi(2)).sum();
            waves.iter().map(power).fold(0_f32, f32::max)
        };
        let slants = (0..=2 * SLANTS).map(|k| (usize_f32(k) - usize_f32(SLANTS)) * APART);
        let strengths = slants.map(|slant| (slant, strength(slant)));
        strengths
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(0., |best| best.0)
    }
}

/// Bars that are chosen together, and what each of their choices overlaps with itself and
/// with each choice of the group before.
struct Linked {
    group: Group,
    own: Vec<f32>,
    before: Vec<f32>,
}

/// How dark the bars and the paper are, and the mean square of what they leave.
struct Light {
    gain: f32,
    base: f32,
    noise: f32,
}

/// A number of bars spread over a band.
struct Comb<'a> {
    strips: &'a Strips,
    kind: Kind,
    bars: usize,
    pitch: f32,
    blur: f32,
    /// Running sums of the strips under the blur.
    sums: Vec<Vec<f32>>,
    /// Overlap of two bars by their distance.
    lags: [f32; LAGS],
    /// How much of a strip that some bars cross shows the part that others miss, and how
    /// much the rest.
    shares: [f32; 2],
    /// The groups of the upper parts, and of the lower ones where those differ.
    groups: Vec<Vec<Linked>>,
}

impl<'a> Comb<'a> {
    fn new(strips: &'a Strips, height: f32, kind: Kind, bars: usize, pitch: f32) -> Self {
        /// Blur in pitches. The fit finds the real one.
        const BLUR: f32 = 0.3;
        let blur = BLUR * pitch;
        let width = pitch / 2.;
        let soft = blur * std::f32::consts::SQRT_2;
        // The integral of the integral of a bell curve.
        let ramp = |x: f32| x * phi(x / soft) + soft * bell(x / soft);
        let lags = from_fn(|lag| {
            let apart = usize_f32(lag) * pitch;
            (ramp(apart + width) - 2. * ramp(apart) + ramp(apart - width)) / STEP
        });
        let parts = across(self::strips(kind.two_state())[0]).map(|at| {
            let edge = |level: f32| phi((at - level) * height / blur);
            let level = kind.levels()[0];
            [edge(0.) - edge(level), edge(level)]
        });
        let shares = from_fn(|s| parts.iter().map(|part| part[s]).sum::<f32>() / usize_f32(ACROSS));
        let halves = if kind.two_state() { 1 } else { 2 };
        Self {
            strips,
            kind,
            bars,
            pitch,
            blur,
            sums: strips
                .dark
                .iter()
                .map(|dark| running_sums(dark, blur))
                .collect(),
            lags,
            shares,
            groups: (0..halves)
                .map(|half| link(kind.halves(bars, half), &lags))
                .collect(),
        }
    }

    /// Darkness under a bar at `place` in a strip.
    fn under(&self, sums: &[f32], place: f32) -> f32 {
        let at = |u: f32| interpolate(sums, (u - self.strips.from) / STEP + 0.5);
        at(place + self.pitch / 4.) - at(place - self.pitch / 4.)
    }

    /// The light that fits the bars best, with the darkness under each in each strip.
    fn light(&self, states: &[Vec<f32>; 2], under: &[Vec<f32>]) -> Option<Light> {
        /// Least darkness of the bars above the paper.
        const MIN_GAIN: f32 = 3.;
        let [part, rest] = self.shares;
        let (mut drawn, mut squares, mut met) = (0., 0., 0.);
        for (s, under) in under.iter().enumerate() {
            // The shares of the bars before, the nearest first.
            let mut last = [0.; LAGS - 1];
            for (i, under) in under.iter().enumerate() {
                let share = if s == 1 {
                    1.
                } else {
                    part * states[s / 2][i] + rest
                };
                drawn += share;
                met += share * under;
                squares += share * (self.lags[0] * share + 2. * dot(&self.lags[1..], &last));
                last = [share, last[0], last[1]];
            }
        }
        drawn *= self.whole();
        let Strips {
            squares: all,
            count,
            ..
        } = *self.strips;
        let gain = met / (squares - drawn * drawn / count);
        (gain > MIN_GAIN).then(|| Light {
            gain,
            base: -gain * drawn / count,
            noise: (all - gain * met) / count,
        })
    }

    /// What a bar sums up to.
    fn whole(&self) -> f32 {
        self.pitch / 2. / STEP
    }

    /// Choose the parts that some bars miss with the least left under `light`: the best
    /// choices of all groups up to each choice of one group follow from those of the group
    /// before.
    fn choose(&self, half: usize, light: &Light, under: &[f32], values: &mut [f32]) {
        let [part, rest] = self.shares;
        let gain = light.gain * part;
        let cost = |i: usize| {
            let side = |room: usize| self.lags[1..].iter().take(room).sum::<f32>();
            let others = self.lags[0] + side(i) + side(self.bars - 1 - i);
            2. * gain * (light.gain * rest * others + light.base * self.whole() - under[i])
        };
        let costs: Vec<f32> = (0..self.bars).map(cost).collect();
        let weight = gain * gain;
        let mut sums = [0.; CHOICES];
        let mut count = 1;
        let mut trail: Vec<[u8; CHOICES]> = Vec::with_capacity(self.groups[half].len());
        for Linked { group, own, before } in &self.groups[half] {
            let mut next = [0.; CHOICES];
            let mut from = [0_u8; CHOICES];
            for (c, before) in before.chunks_exact(count).enumerate() {
                let mut best = (f32::INFINITY, 0);
                for (i, (sum, shared)) in (0..).zip(sums.iter().zip(before)) {
                    let cost = sum + weight * shared;
                    if cost < best.0 {
                        best = (cost, i);
                    }
                }
                let bars = group.bars(group.choices[c]);
                next[c] = best.0 + weight * own[c] + bars.map(|i| costs[i]).sum::<f32>();
                from[c] = best.1;
            }
            (sums, count) = (next, own.len());
            trail.push(from);
        }
        let mut at = (0..count)
            .min_by(|&a, &b| sums[a].total_cmp(&sums[b]))
            .unwrap_or(0);
        values.fill(0.);
        for (linked, from) in self.groups[half].iter().zip(&trail).rev() {
            for i in linked.group.bars(linked.group.choices[at]) {
                values[i] = 1.;
            }
            at = usize::from(from[at]);
        }
    }

    /// The best bars at `places`, if they explain enough of what the strips show.
    fn draw(&self, places: [f32; 3]) -> Option<Start> {
        const ROUNDS: usize = 2;
        /// Most that may be left of bars of four kinds and of two, in shares of the variation
        /// inside the band. More only leads to fits that fail, but some symbols whose bars of
        /// two kinds are merged leave more.
        const MOST_LEFT: [f32; 2] = [0.9, 1.3];
        /// Least that the parts which some bars miss explain of the differences between the
        /// bars, as a share. Much other print has less, and fits to it only cost time.
        const LEAST_MET: f32 = 0.45;
        let last = usize_f32(self.bars - 1);
        let [first, middle, end] = places;
        let bend = 4. * middle - 2. * (first + end);
        let place = |i: usize| {
            let s = usize_f32(i) / last;
            first + (end - first) * s + bend * s * (1. - s)
        };
        let under = |sums: &Vec<f32>| (0..self.bars).map(|i| self.under(sums, place(i))).collect();
        let under: Vec<Vec<f32>> = self.sums.iter().map(under).collect();
        // About half of the bars have each part; all short bars have the lower one.
        let lower = if self.kind.two_state() { 1. } else { 0.5 };
        let mut states = [vec![0.5; self.bars], vec![lower; self.bars]];
        let mut light = self.light(&states, &under)?;
        for _ in 0..ROUNDS {
            for half in 0..self.groups.len() {
                self.choose(half, &light, &under[2 * half], &mut states[half]);
            }
            light = self.light(&states, &under)?;
        }
        let mut halves = under.iter().step_by(2).zip(&states);
        if halves.any(|(under, states)| met(under, states) < LEAST_MET) {
            return None;
        }
        let Strips { within, count, .. } = *self.strips;
        let most = MOST_LEFT[usize::from(self.kind.two_state())];
        (light.noise * count < most * within).then_some(Start {
            kind: self.kind,
            places,
            blur: self.blur,
            states,
            noise: light.noise,
        })
    }
}

/// How much of the differences in darkness under the bars goes with their `states`, as a share.
fn met(under: &[f32], states: &[f32]) -> f32 {
    let [dark, some] = [under, states].map(|values| {
        let middle = mean(values);
        values
            .iter()
            .map(|value| value - middle)
            .collect::<Vec<_>>()
    });
    let both = dot(&dark, &some);
    both * both / (dot(&dark, &dark) * dot(&some, &some)).max(f32::MIN_POSITIVE)
}

/// Sums of `dark` under a blur up to each sample.
fn running_sums(dark: &[f32], blur: f32) -> Vec<f32> {
    let reach = f32_usize(3. * blur / STEP) + 1;
    let tap = |k: usize| bell(usize_f32(k) * STEP / blur) * STEP / blur;
    let taps: Vec<f32> = (0..=reach).map(tap).collect();
    let mut sum = 0.;
    let mut sums = Vec::with_capacity(dark.len() + 1);
    sums.push(0.);
    for i in 0..dark.len() {
        let sides = |k: usize| dark[i.saturating_sub(k)] + dark[(i + k).min(dark.len() - 1)];
        sum += taps[0] * dark[i] + (1..=reach).map(|k| taps[k] * sides(k)).sum::<f32>();
        sums.push(sum);
    }
    sums
}

/// The overlaps of groups in order along the symbol.
fn link(groups: Vec<Group>, lags: &[f32; LAGS]) -> Vec<Linked> {
    let overlap = |a: usize, b: usize| lags.get(a.abs_diff(b)).copied().unwrap_or(0.);
    let mut linked: Vec<Linked> = Vec::with_capacity(groups.len());
    for group in groups {
        let with = |other: &Group, a: u16, b: u16| -> f32 {
            let row = |i: usize| other.bars(b).map(move |j| overlap(i, j)).sum::<f32>();
            group.bars(a).map(row).sum()
        };
        let own = group.choices.iter().map(|&c| with(&group, c, c)).collect();
        let before = |c: u16| match linked.last() {
            Some(last) => {
                let all = last.group.choices.iter();
                all.map(|&d| 2. * with(&last.group, c, d)).collect()
            }
            None => vec![0.],
        };
        let before = group.choices.iter().flat_map(|&c| before(c)).collect();
        linked.push(Linked { group, own, before });
    }
    linked
}

/// How evenly the light along a piece rises and falls in both of its halves, and in one at least.
#[derive(Default)]
pub(super) struct Evenness {
    pub both: f32,
    pub one: f32,
}

/// How evenly the light along a piece rises and falls, as bars make it: how like itself it is
/// about a bar further on. 0 for weak or short waves.
pub(super) fn evenness(frame: &Frame<'_>, piece: &Piece) -> Evenness {
    /// Spacing of the bars as shares of the width of a piece.
    const PITCHES: [f32; 2] = [0.14, 0.6];
    const MIN_LENGTH: f32 = 50.;
    /// Least deviation from the mean nearby, in gray levels.
    const MIN_SIZE: f32 = 2.;
    let [length, width] = [piece.length, piece.width].map(f64_f32);
    if length < MIN_LENGTH {
        return Evenness::default();
    }
    let line = [piece.centre, piece.axis].map(|p| p.map(f64_f32));
    let count = f32_usize(length / STEP) + 1;
    let over = [-0.1, 0., 0.1].map(|v| v * width).into_iter();
    let dark = frame.strip(line.into(), over, (-length / 2., STEP), count);
    let around = f32_usize(0.5 * width / STEP).max(4);
    let mut sums = vec![0.; count + 1];
    for (i, dark) in dark.iter().enumerate() {
        sums[i + 1] = sums[i] + dark;
    }
    let near = |i: usize| {
        let [from, to] = [i.saturating_sub(around), (i + around + 1).min(count)];
        (sums[to] - sums[from]) / usize_f32(to - from)
    };
    let waves: Vec<f32> = (0..count).map(|i| dark[i] - near(i)).collect();
    if dot(&waves, &waves) < MIN_SIZE * MIN_SIZE * usize_f32(count) {
        return Evenness::default();
    }
    let [least, most] = PITCHES.map(|pitch| f32_usize(pitch * width / STEP));
    let halves = waves.chunks_exact(count / 2).map(|half| {
        let lags = least.max(4)..most.max(8).min(half.len() / 4);
        let alike = lags.map(|lag| {
            let (a, b) = (&half[lag..], &half[..half.len() - lag]);
            dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()
        });
        alike.fold(0., f32::max)
    });
    let none = Evenness { both: 1., one: 0. };
    halves.fold(none, |all, half| Evenness {
        both: all.both.min(half),
        one: all.one.max(half),
    })
}

/// Spacing of the bars in heights of the band, and at least in pixels.
const PITCHES: Range<f32> = 0.14..0.45;
const MIN_PITCH: f32 = 1.9;

/// The spacing of so many bars that fill a band, if a symbol has such bars.
fn pitch(band: &Band, bars: usize) -> Option<f32> {
    let pitch = band.length / (usize_f32(bars) + 0.4);
    (pitch >= MIN_PITCH && PITCHES.contains(&(pitch / band.height))).then_some(pitch)
}

/// The band as a symbol seen at an angle fills it, if that makes its bars more even.
pub(super) fn slanted(
    frame: &Frame<'_>,
    band: &Band,
    shapes: &[(Kind, Vec<usize>)],
    two: bool,
) -> Option<Band> {
    let shapes = shapes.iter().filter(|shape| shape.0.two_state() == two);
    let mut bars: Vec<usize> = shapes.flat_map(|(_, bars)| bars.iter().copied()).collect();
    bars.sort_unstable();
    bars.dedup();
    let pitches: Vec<f32> = bars.iter().filter_map(|&bars| pitch(band, bars)).collect();
    if pitches.is_empty() {
        return None;
    }
    let slant = Strips::new(frame, band, two)?.slant(band, &pitches);
    (slant != 0.).then_some(Band { slant, ..*band })
}

/// The `most` best ways to lay symbols of `shapes`, kinds and numbers of bars, into a band.
pub(super) fn find(
    frame: &Frame<'_>,
    band: &Band,
    shapes: &[(Kind, Vec<usize>)],
    two: bool,
    most: usize,
) -> Vec<Start> {
    /// How far the outer bars may lie inside the ends of the band, and the bend of the
    /// places between them, in pitches.
    const INSIDE: [f32; 8] = [-0.8, -0.5, -0.2, 0.1, 0.4, 0.7, 1., 1.3];
    const BEND: f32 = 0.3;
    /// The numbers of bars that are drawn with all of these ends, and the ends that show which
    /// they are. Drawing all numbers reads no more.
    const COMBS: usize = 4;
    const SOME: [f32; 3] = [-0.5, 0.1, 0.7];
    /// The best ends for each number of bars that are tried with bends.
    const ENDS: usize = 10;
    /// How far apart the bars of two starts are at least, in pitches.
    const APART: f32 = 0.35;
    /// How uneven the bars may be, and how much more so than those of the best pitch: times
    /// and plus.
    const MOST_UNEVEN: f32 = 0.1;
    const CLOSE: [f32; 2] = [2.2, 0.01];
    let shapes = shapes.iter().filter(|shape| shape.0.two_state() == two);
    let mut found: Vec<Start> = Vec::new();
    let Some(strips) = shapes
        .clone()
        .next()
        .and_then(|_| Strips::new(frame, band, two))
    else {
        return found;
    };
    let combs: Vec<(Kind, usize, f32, f32)> = shapes
        .flat_map(|(kind, bars)| bars.iter().map(|&bars| (*kind, bars)))
        .filter_map(|(kind, bars)| Some((kind, bars, pitch(band, bars)?)))
        .map(|(kind, bars, pitch)| (kind, bars, pitch, strips.uneven(pitch)))
        .collect();
    let least = combs
        .iter()
        .map(|comb| comb.3)
        .fold(f32::INFINITY, f32::min);
    if least > MOST_UNEVEN {
        return found;
    }
    let limit = CLOSE[0] * least + CLOSE[1];
    let combs = combs.iter().filter(|comb| comb.3 <= limit);
    let combs =
        combs.map(|&(kind, bars, pitch, _)| Comb::new(&strips, band.height, kind, bars, pitch));
    let mut combs: Vec<Comb<'_>> = combs.collect();
    let level = |comb: &Comb<'_>, inside: &[f32]| -> Vec<Start> {
        let half = band.length / 2.;
        let draw = |[a, b]: [f32; 2]| {
            let [first, end] = [a * comb.pitch - half, half - b * comb.pitch];
            comb.draw([first, f32::midpoint(first, end), end])
        };
        let ends = inside
            .iter()
            .flat_map(|&a| inside.iter().map(move |&b| [a, b]));
        ends.filter_map(draw).collect()
    };
    if combs.len() > COMBS {
        let mut rated: Vec<(f32, Comb<'_>)> = Vec::with_capacity(combs.len());
        for comb in combs {
            let noise = level(&comb, &SOME).into_iter().map(|start| start.noise);
            rated.push((noise.fold(f32::INFINITY, f32::min), comb));
        }
        rated.sort_by(|a, b| a.0.total_cmp(&b.0));
        rated.truncate(COMBS);
        combs = rated.into_iter().map(|(_, comb)| comb).collect();
    }
    for comb in combs {
        let mut near = level(&comb, &INSIDE);
        near.sort_by(|a, b| a.noise.total_cmp(&b.noise));
        near.truncate(ENDS);
        for start in &near {
            let [first, middle, end] = start.places;
            let bent = |bend: f32| comb.draw([first, middle + bend * comb.pitch, end]);
            found.extend([-BEND, BEND].into_iter().filter_map(bent));
        }
        found.append(&mut near);
    }
    if band.slant != 0. {
        for start in &mut found {
            start.places = start.places.map(|u| band.place(u));
        }
    }
    found.sort_by(|a, b| a.noise.total_cmp(&b.noise));
    let mut best: Vec<Start> = Vec::new();
    for start in found {
        let bars = start.states[0].len();
        let least = APART * band.length / usize_f32(bars);
        let apart = |other: &Start| {
            let places = start.places.iter().zip(other.places);
            (other.kind, other.states[0].len()) != (start.kind, bars)
                || places.into_iter().any(|(a, b)| (a - b).abs() > least)
        };
        if best.iter().all(apart) {
            best.push(start);
            if best.len() == most {
                break;
            }
        }
    }
    best
}
