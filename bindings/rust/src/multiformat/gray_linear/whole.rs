//! A symbol drawn with all its characters and fitted to the row at once: where along a
//! curve each module lies, the blur, how much the bars grew, the width of wide elements,
//! and a contrast and paper level that change slowly along the row, as under glare.
use super::{
    AGAIN_LEAD, Code, Element, Found, Pattern, QUIET, SUB, Side, Symbology, decode, short, width,
};
use crate::multiformat::blur::{System, bell, dot, phi};
use crate::multiformat::code11;
use crate::multiformat::light::{COARSE, Light};
use crate::multiformat::linear::Read;
use crate::multiformat::numeric::{f32_usize, usize_f32};
use std::{array::from_fn, iter, ops::Range};

/// Coefficients of the curve, and all unknowns of a step.
const TERMS: usize = 4;
const UNKNOWNS: usize = TERMS + 6;
/// Rounds of fitting and choosing the characters again, and steps of a fit.
const ROUNDS: usize = 4;
const STEPS: usize = 4;
/// Share of the residual that a step must save to go on.
const LEAST_GAIN: f32 = 0.02;

/// Residual before the first step, and lead of characters that still change, from which no
/// read comes.
const HOPELESS_START: f32 = 0.22;
const HOPELESS_LEAD: f32 = 0.7;
/// Lead of a character below which the next best one may be right if the check fails.
const UNSURE_LEAD: f32 = 8.;

/// Largest blur, growth of the bars and range of ratios of a read, in modules.
const MAX_SIGMA: f32 = 1.45;
const MAX_GROWTH: f32 = 0.58;
const RATIOS: [f32; 2] = [1.8, 3.35];
/// Fewer bars of a Pharmacode, which occur in other print, need a clearer picture and
/// more light paper on both sides.
const FEW_BARS: usize = 8;

#[derive(Clone)]
pub(super) struct Whole<'a> {
    code: &'static Code,
    side: &'a Side,
    level: usize,
    values: Vec<usize>,
    stop: usize,
    /// Sample at a place from -1 to 1 along the symbol, as a polynomial.
    curve: [f32; TERMS],
    sigma: f32,
    growth: f32,
    ratio: f32,
    /// Modules that the gaps between characters are wider than a narrow space, or 0.
    gap: f32,
    seen: Vec<f32>,
    light: Light,
}

/// An edge: the modules before it, narrow and in wide elements, and 1 where a bar begins
/// or -1 where one ends.
struct Edge {
    narrow: f32,
    wide: f32,
    sign: f32,
}

/// The darkness of the drawn symbol, and its changes with the logarithm of the blur, the
/// growth of the bars, the ratio and the module.
struct Drawn {
    dark: Vec<f32>,
    by: [Vec<f32>; 4],
}

/// How well the characters chosen again beat the next best ones.
#[derive(Clone)]
struct Choice {
    changed: bool,
    /// The two least leads of a character, in shares of the noise.
    leads: [f32; 2],
    /// The place of the character with the least lead, and the next best one there.
    next: (usize, usize),
    /// The misfit of each character, a mean square, and that of the next best one there.
    misfits: Vec<[f32; 2]>,
}

/// A fit whose characters fail their checks.
pub(super) struct Failed<'a> {
    whole: Whole<'a>,
    choice: Choice,
}

impl Failed<'_> {
    pub(super) fn residual(&self) -> f32 {
        self.whole.light.residual
    }

    /// The read with one covered character, as under a scratch, tape or glare, computed from the
    /// checks. What still shows of it has to rule out many others, as the checks cannot tell
    /// whether a second one is wrong: all others must read clearly.
    pub(super) fn repair(self, symbology: Symbology) -> Option<Found> {
        /// The covered character fits at least this many times worse than any other, and in the
        /// place of any other the next best character this many times worse than the best.
        const CLEAR: f32 = 6.;
        /// In the covered place the next best character fits less than this many times worse.
        const COVERED: f32 = 2.5;
        /// Most characters that the covered one may be.
        const POSSIBLE: usize = 60;
        /// Largest misfit of one of these: a cover makes a character only darker or only lighter.
        const UNEXPLAINED: f32 = 0.004;
        let Self { mut whole, choice } = self;
        let misfits = &choice.misfits;
        let place = (1..misfits.len()).max_by(|&a, &b| misfits[a][0].total_cmp(&misfits[b][0]))?;
        let clear = |(c, &[best, next]): (usize, &[f32; 2])| {
            let least = CLEAR * best;
            if c == place {
                next < COVERED * best
            } else {
                least <= misfits[place][0] && (c == 0 || least <= next)
            }
        };
        if !misfits.iter().enumerate().all(clear) {
            return None;
        }
        let mut possible: Vec<usize> = whole.code.data.clone().collect();
        possible.retain(|&value| {
            whole.values[place] = value;
            let [darker, lighter] = whole.misfit(place);
            darker.min(lighter) <= UNEXPLAINED
        });
        if possible.len() > POSSIBLE {
            return None;
        }
        let read = possible.into_iter().find_map(|value| {
            whole.values[place] = value;
            decode(symbology, &whole.values, whole.stop)
        })?;
        let found = whole.found(symbology, &choice, read)?;
        Some(Found {
            repaired: true,
            ..found
        })
    }
}

impl Choice {
    /// Least lead of a character, or of all but one if a check character settles that.
    fn lead(&self, symbology: Symbology) -> f32 {
        self.leads[usize::from(symbology.has_check())]
    }
}

/// How well the outer patterns of a symbol are seen, at the end where that is worse.
pub(super) struct Ends {
    /// The residual of the start or the stop pattern alone.
    residual: f32,
    /// How much the outer bar differs from the space and the paper beside it, as a share of
    /// what the light of the whole symbol gives there: nothing on blank paper or a cover.
    pub(super) contrast: f32,
}

/// The darkness next to a symbol.
struct Beside {
    /// The greatest, from the paper's to the bars' level.
    dark: f32,
    /// Whether it gets as dark as at a narrow bar and lighter again behind it, which dark ground
    /// does not.
    bar: bool,
    /// Modules inside the row on the side that has fewer.
    modules: f32,
}

fn powers(u: f32) -> [f32; TERMS] {
    [1., u, u * u, u * u * u]
}

/// Module of sample `i`.
fn module(i: usize) -> f32 {
    (usize_f32(i) + 0.5) / usize_f32(SUB) - usize_f32(QUIET)
}

/// Sample at `module`, as a share of `count` samples.
fn share(module: f32, count: usize) -> f32 {
    ((module + usize_f32(QUIET)) * usize_f32(SUB) - 0.5) / usize_f32(count - 1)
}

/// The largest residual and the least lead of a read of so many characters.
fn limits(symbology: Symbology, characters: usize) -> (f32, f32) {
    let short = characters < 5;
    let least = if characters < 7 { 10. } else { 6. };
    match symbology {
        _ if symbology.has_check() && short => (0.06, 3.),
        _ if symbology.has_check() => (0.15, 3.),
        Symbology::Code39 | Symbology::Codabar => (0.2, least),
        Symbology::Itf => (0.13, least),
        Symbology::Msi | Symbology::Code11 => (0.155, least),
        Symbology::Pharmacode => (0.025, 0.),
        _ => (0.07, 30.),
    }
}

/// Whether `text` is a GTIN of fourteen digits with its check digit, and not all zeros.
fn is_gtin14(text: &str) -> bool {
    text.len() == 14
        && text.bytes().any(|digit| digit != b'0')
        && text[13..].parse() == Ok(crate::multiformat::databar::gtin_check(&text[..13]))
}

impl<'a> Whole<'a> {
    pub(super) fn new(code: &'static Code, side: &'a Side, path: &super::Path) -> Option<Self> {
        /// Bends drawn towards zero, as few characters say little about them.
        const DAMPING: [f32; TERMS] = [0., 0., 0.05, 0.05];
        let mut whole = Self {
            code,
            side,
            level: 0,
            values: path.values.clone(),
            stop: path.stop,
            curve: [0.; TERMS],
            sigma: path.sigma,
            growth: 0.,
            ratio: path.ratio,
            gap: path.gap,
            seen: Vec::new(),
            light: Light::NONE,
        };
        let modules = whole.modules();
        let mut system = System::EMPTY;
        let mut at = 0.;
        for (place, width) in path.places.iter().zip(whole.widths().chain([0.])) {
            system.add(&powers(2. * at / modules - 1.), *place);
            at += width;
        }
        for (t, damping) in DAMPING.into_iter().enumerate() {
            system.matrix[t][t] += damping;
        }
        whole.curve = system.solve(0., 1e-6)?;
        let ends = path.ends();
        whole.level = side.row.level((ends[1] - ends[0]) / modules);
        whole.look();
        Some(whole)
    }

    /// The read and the ends of the symbol fitted, if that leaves no doubt. `failed` becomes
    /// a fit whose characters fail their checks, if it is closer.
    pub(super) fn read(
        mut self,
        symbology: Symbology,
        failed: &mut Option<Failed<'a>>,
    ) -> Option<Found> {
        let mut choice = self.refine(symbology, false)?;
        let mut read = decode(symbology, &self.values, self.stop);
        if read.is_none() {
            let residual = failed.as_ref().map_or(f32::INFINITY, Failed::residual);
            if self.light.residual < residual {
                let (whole, choice) = (self.clone(), choice.clone());
                *failed = Some(Failed { whole, choice });
            }
            if !symbology.has_check() {
                return None;
            }
            if choice.leads[0] < UNSURE_LEAD {
                let (place, next) = choice.next;
                self.values[place] = next;
                self.look();
                read = decode(symbology, &self.values, self.stop);
            }
        }
        if read.is_none() {
            choice = self.refine(symbology, true)?;
            if choice.lead(symbology) < AGAIN_LEAD {
                return None;
            }
            read = decode(symbology, &self.values, self.stop);
        }
        self.found(symbology, &choice, read?)
    }

    fn found(&self, symbology: Symbology, choice: &Choice, mut read: Read) -> Option<Found> {
        read.error = self.light.residual;
        self.convinces(symbology, choice, &read).then(|| Found {
            read,
            ends: [0., 1.].map(|end| {
                let at = self.at(1., end);
                if self.side.reversed {
                    usize_f32(self.side.row.len() - 1) - at
                } else {
                    at
                }
            }),
            repaired: false,
        })
    }

    /// How much darker and how much lighter than drawn the character at `place` is, as mean
    /// squares.
    fn misfit(&self, place: usize) -> [f32; 2] {
        let sample = |characters| {
            let module: f32 = self.widths().take(characters).sum();
            f32_usize((module + usize_f32(QUIET)) * usize_f32(SUB))
        };
        let samples = sample(place)..sample(place + 1);
        let count = usize_f32(samples.len());
        let drawn = self.draw(false).dark;
        let seen = self.light.normalized(&self.seen);
        let mut misfit = [0.; 2];
        for i in samples {
            let more = seen[i] - drawn[i];
            misfit[usize::from(more < 0.)] += more * more / count;
        }
        misfit
    }

    fn convinces(&self, symbology: Symbology, choice: &Choice, read: &Read) -> bool {
        if symbology == Symbology::Pharmacode {
            // Without start, stop and check, only the exact shape speaks for it.
            let few = self.edges().len() < 2 * FEW_BARS;
            let (residual, reach) = if few { (0.012, 6.) } else { (0.025, 2.6) };
            let beside = self.beside(reach, reach);
            return self.light.residual <= residual
                && self.sigma <= 1.1
                && self.growth.abs() <= 0.2
                && beside.dark <= 0.35
                && beside.modules >= 1.5;
        }
        let short = short(symbology, read);
        let (residual, least) = limits(symbology, read.text.len());
        let two_widths = self.code.ratios[0] > 0.;
        // What does not fit closely may be a part of a longer symbol or other print: its bars
        // seem much wider or narrower than drawn, or it is dark beside it.
        let doubtful = self.light.residual > 0.04;
        // The check digit of fourteen digits of ITF speaks for thin bars and uneven ends, the
        // check character of a long text for bars of any width.
        let itf14 = symbology == Symbology::Itf && is_gtin14(&read.text);
        let checked = itf14 || symbology.has_check() && !short;
        let growth = if doubtful && !checked {
            0.25
        } else {
            MAX_GROWTH
        };
        let uneven = if itf14 { 0.3 } else { 0.15 };
        // One of eleven texts passes the single check digit of Code 11, one of 121 passes two,
        // and zeros pass any number.
        let digits = &self.values[1..];
        let weak = symbology == Symbology::Code11
            && (!code11::checked_twice(digits) || digits.iter().all(|&digit| digit == 0));
        if weak && (self.light.residual > 0.06 || self.growth.abs() > 0.3)
            || self.light.residual > residual
            || choice.lead(symbology) < least
            || self.sigma > MAX_SIGMA
            || self.growth.abs() > growth
            || two_widths && !(RATIOS[0]..RATIOS[1]).contains(&self.ratio)
        {
            return false;
        }
        // In a part of a symbol another character is in place of the start or the stop, which
        // the whole hardly shows.
        if doubtful || !symbology.has_check() {
            let ends = self.ends();
            let most = if weak {
                0.12
            } else {
                (2.5 * self.light.residual).max(uneven)
            };
            // Many characters, as a dash of Code 11, begin like the stop pattern, and go for it
            // where its last bar would lie on blank paper, a cover or a fading print.
            if ends.residual > most || !symbology.has_check() && ends.contrast < 0.5 {
                return false;
            }
        }
        // The stop of these looks like the start of many characters with a space after it, so
        // even a close fit may be a part.
        let ends_early = matches!(
            symbology,
            Symbology::Itf | Symbology::Iata25 | Symbology::Datalogic25 | Symbology::Code11
        );
        let (mut reach, mut dark): (f32, f32) = if short || doubtful || ends_early {
            (4., 0.35)
        } else {
            (2.6, 0.45)
        };
        let mut clear = 1.5;
        if symbology == Symbology::Msi {
            // Any part of a symbol ends like the whole, but has a bar behind a wide space beside it.
            let bar = self.narrow_bar();
            (reach, dark) = (reach.max(self.ratio + 0.75), dark.min(0.6 * bar));
            clear = self.ratio - 0.3;
            // Blur leaves less of it, but it stands out from what is a module nearer or farther.
            let modules = self.modules();
            let stands_out = |(end, side): (f32, f32)| {
                let at = |past| self.dark(modules, end + side * (self.ratio + past));
                matches!((at(-0.5), at(0.5), at(1.5)), (Some(near), Some(middle), Some(far))
                    if middle - near.max(far) > 0.2 * bar)
            };
            // Bars drawn so wide leave little doubt about the digits, which other print does.
            let vague = self.ratio > 2.5 && choice.lead(symbology) < 50.;
            if vague || [(0., -1.), (modules, 1.)].into_iter().any(stands_out) {
                return false;
            }
        }
        // Dark ground right behind a wide space may cover the rest of a longer symbol.
        let margin = if ends_early || symbology == Symbology::Msi {
            self.ratio + 0.3
        } else {
            2.6
        };
        let beside = self.beside(reach, margin);
        if beside.modules < clear || (doubtful || !symbology.has_check()) && beside.dark > dark {
            return false;
        }
        // However blurred, the next bars show that a symbol goes on behind what looks like its stop.
        let may_go_on = ends_early || symbology == Symbology::Industrial25;
        if may_go_on && !itf14 && beside.bar {
            return false;
        }
        // Without a check, a scratch or an edge of glare may show another character.
        if doubtful && !symbology.has_check() {
            let mut again = self.clone();
            if again.refine(symbology, true).is_none() || again.values != self.values {
                return false;
            }
        }
        !short
            || self.light.residual <= 0.04
                && choice.leads[0] >= 100.
                && self.sigma <= 1.1
                && beside.modules >= 2.
    }

    /// The darkness that blur leaves of a narrow bar.
    fn narrow_bar(&self) -> f32 {
        2. * phi((1. + self.growth) / (2. * self.sigma)) - 1.
    }

    pub(super) fn ends(&self) -> Ends {
        /// Light modules beside the outer bar that it is compared with.
        const PAPER: usize = 2;
        let drawn = self.draw(false).dark;
        let samples = |p: &[Element]| f32_usize(width(p, self.ratio) * usize_f32(SUB));
        let first = QUIET * SUB;
        let last = drawn.len() - first;
        let (start, stop) = (
            &self.code.patterns[self.values[0]],
            &self.code.stops[self.stop],
        );
        let residual = |range| self.light.left(&drawn, &self.seen, range);
        let contrast = |range| self.light.contrast(&drawn, &self.seen, range);
        let outer = [
            first - PAPER * SUB..first + samples(&start[..2]),
            last - samples(&stop[stop.len() - 2..])..last + PAPER * SUB,
        ];
        Ends {
            residual: residual(first..first + samples(start))
                .max(residual(last - samples(stop)..last)),
            contrast: outer
                .map(contrast)
                .into_iter()
                .fold(f32::INFINITY, f32::min),
        }
    }

    fn patterns(&self) -> impl Iterator<Item = &'static Pattern> {
        let code = self.code;
        let characters = self.values.iter().map(|&v| &code.patterns[v]);
        characters.chain(iter::once(&code.stops[self.stop]))
    }

    fn modules(&self) -> f32 {
        self.widths().sum()
    }

    /// Modules of each pattern and the gap after it, which the stop pattern has not.
    fn widths(&self) -> impl Iterator<Item = f32> {
        let gaps = iter::repeat_n(self.gap, self.values.len()).chain([0.]);
        let patterns = self.patterns().zip(gaps);
        patterns.map(|(p, gap)| width(p, self.ratio) + gap)
    }

    /// Samples of the symbol and its quiet zones.
    fn count(&self) -> usize {
        f32_usize((self.modules() * usize_f32(SUB)).round()) + 2 * QUIET * SUB
    }

    /// Place in the row of `module` of a symbol `modules` wide. Beyond its ends the curve
    /// goes on straight.
    fn at(&self, modules: f32, module: f32) -> f32 {
        let u = 2. * module / modules - 1.;
        let inside = u.clamp(-1., 1.);
        let [_, b, c, d] = self.curve;
        let slope = b + inside * (2. * c + 3. * d * inside);
        dot(&self.curve, &powers(inside)) + (u - inside) * slope
    }

    fn edges(&self) -> Vec<Edge> {
        let (mut narrow, mut wide) = (0., 0.);
        let mut edges = Vec::new();
        for pattern in self.patterns() {
            let mut sign = 1.;
            for e in pattern {
                edges.push(Edge { narrow, wide, sign });
                narrow += e.narrow;
                wide += e.wide;
                sign = -sign;
            }
            narrow += self.gap;
        }
        narrow -= self.gap;
        let sign = -1.;
        edges.push(Edge { narrow, wide, sign });
        edges
    }

    /// Look at the row where the symbol now lies.
    fn look(&mut self) {
        let modules = self.modules();
        let at = |i| self.side.row.at(self.level, self.at(modules, module(i)));
        self.seen = (0..self.count()).map(at).collect();
        let dark = self.draw(false).dark;
        self.light = Light::new(&dark, &self.seen, 0..dark.len(), [0.1, 0.3], COARSE);
    }

    fn draw(&self, changes: bool) -> Drawn {
        let n = self.count();
        let mut dark = vec![0.; n];
        let mut by: [Vec<f32>; 4] = from_fn(|_| vec![0.; if changes { n } else { 0 }]);
        let edges = self.edges();
        let modules = self.modules();
        let wides = edges[edges.len() - 1].wide;
        let reach = 4. * self.sigma;
        let index =
            |module: f32| f32_usize(((module + usize_f32(QUIET)) * usize_f32(SUB)).max(0.)).min(n);
        let mut full = 0;
        for e in &edges {
            let place = e.narrow + e.wide * self.ratio;
            let at = place - e.sign * self.growth / 2.;
            let near = index(at - reach)..index(at + reach);
            // Dark from the last rise to a fall, and corrected around both edges.
            if e.sign < 0. {
                dark[full..near.end].iter_mut().for_each(|v| *v += 1.);
            } else {
                full = near.end;
            }
            for i in near {
                let z = (module(i) - at) / self.sigma;
                dark[i] += e.sign * phi(z);
                if changes {
                    let slope = bell(z) / self.sigma;
                    by[0][i] -= e.sign * z * slope * self.sigma;
                    by[1][i] += slope / 2.;
                    by[2][i] -= e.sign * slope * (e.wide - place * wides / modules);
                    by[3][i] += e.sign * slope;
                }
            }
        }
        Drawn { dark, by }
    }

    /// Fit the symbol and choose its characters, `alone` or not, until those stay. Returns the
    /// last choice, or `None` once no read can come.
    fn refine(&mut self, symbology: Symbology, alone: bool) -> Option<Choice> {
        let (residual, _) = limits(symbology, usize::MAX);
        if self.light.residual > HOPELESS_START {
            return None;
        }
        let mut last = None;
        for _ in 0..ROUNDS {
            for _ in 0..STEPS {
                let saved_much = self.step();
                if self.light.residual > residual {
                    return None;
                }
                if !saved_much {
                    break;
                }
            }
            let choice = self.choose(alone);
            let (changed, lead) = (choice.changed, choice.lead(symbology));
            last = Some(choice);
            if !changed {
                break;
            }
            if lead < HOPELESS_LEAD {
                return None;
            }
            self.look();
        }
        last
    }

    /// Move everything at once by a damped Gauss-Newton step; whether it saved much.
    fn step(&mut self) -> bool {
        const DAMPING: f32 = 0.01;
        let Drawn { dark, by } = self.draw(true);
        let modules = self.modules();
        let pitch = (self.at(1., 1.) - self.at(1., 0.)) / modules;
        let two_widths = f32::from(u8::from(self.code.ratios[0] > 0.));
        let n = self.seen.len();
        let mut system = System::<UNKNOWNS>::EMPTY;
        for (i, seen) in self.seen.iter().enumerate() {
            let t = usize_f32(i) / usize_f32(n - 1);
            let (gain, base) = self.light.at(t);
            let [one, u, square, cube] = powers((2. * module(i) / modules - 1.).clamp(-1., 1.));
            let along = -gain * by[3][i];
            let row = [
                along * one,
                along * u,
                along * square,
                along * cube,
                gain * by[0][i],
                gain * by[1][i],
                gain * by[2][i] * two_widths,
                gain * dark[i],
                gain,
                gain * (2. * t - 1.),
            ];
            system.add(&row, seen - gain * dark[i] - base);
        }
        let Some(step) = system.solve(DAMPING, 1e-6) else {
            return false;
        };
        for share in [1., 0.35] {
            let step = step.map(|s| s * share);
            let mut next = self.clone();
            for (term, by) in next.curve.iter_mut().zip(step) {
                *term += by.clamp(-2., 2.) * pitch;
            }
            next.sigma = (next.sigma * step[TERMS].clamp(-0.4, 0.4).exp()).clamp(0.2, 2.5);
            next.growth = (next.growth + step[TERMS + 1].clamp(-0.25, 0.25)).clamp(-0.6, 0.6);
            if two_widths > 0. {
                next.ratio = (next.ratio + step[TERMS + 2].clamp(-0.3, 0.3)).clamp(1.7, 3.4);
            }
            next.look();
            let saved = self.light.residual - next.light.residual;
            if saved > 0. {
                let much = saved > LEAST_GAIN * self.light.residual;
                *self = next;
                return much;
            }
        }
        false
    }

    /// Choose every character again next to its neighbours, among those of its width. `alone`,
    /// each has a contrast and an evenly changing paper level of its own, as those of the whole
    /// symbol change too slowly for an edge of glare.
    fn choose(&mut self, alone: bool) -> Choice {
        let edges = self.edges();
        let residual = self.light.residual;
        let noise = (residual / (1. - residual).max(0.05)).max(0.005) * 0.25;
        let mut choice = Choice {
            changed: false,
            leads: [f32::INFINITY; 2],
            next: (0, 0),
            misfits: Vec::with_capacity(self.values.len()),
        };
        let mut shapes: Vec<Shapes> = Vec::new();
        let mut values = self.values.clone();
        let mut first = 0;
        for (c, value) in values.iter_mut().enumerate() {
            let pattern = &self.code.patterns[*value];
            let own = first..first + pattern.len();
            first = own.end;
            let width = width(pattern, self.ratio);
            let known = shapes
                .iter()
                .position(|s| s.starts == (c == 0) && (s.width - width).abs() < 1e-3);
            let known = known.unwrap_or_else(|| {
                shapes.push(Shapes::new(self, width, c == 0));
                shapes.len() - 1
            });
            let (seen, others) = self.around(&edges, own, &shapes[known]);
            let rest: Vec<f32> = seen.iter().zip(&others).map(|(a, b)| a - b).collect();
            let mut best = [(f32::INFINITY, *value); 2];
            for (v, shape, energy) in &shapes[known].values {
                let cost = if alone {
                    let drawn: Vec<f32> = others.iter().zip(shape).map(|(a, b)| a + b).collect();
                    0.25 * usize_f32(seen.len()) * Light::even(&drawn, &seen).residual
                } else {
                    energy - 2. * dot(shape, &rest)
                };
                if cost < best[0].0 {
                    best = [(cost, *v), best[0]];
                } else if cost < best[1].0 {
                    best[1] = (cost, *v);
                }
            }
            let inside = SUB..rest.len() - SUB;
            choice.misfits.push(best.map(|(_, value)| {
                let mut shapes = shapes[known].values.iter();
                let shape = shapes.find(|shape| shape.0 == value);
                let shape = &shape.expect("a value of this width").1;
                let squares = inside.clone().map(|i| (rest[i] - shape[i]).powi(2));
                squares.sum::<f32>() / usize_f32(inside.len())
            }));
            choice.changed |= best[0].1 != *value;
            let lead = (best[1].0 - best[0].0) / noise;
            if lead < choice.leads[0] {
                choice.leads = [lead, choice.leads[0]];
                choice.next = (c, best[1].1);
            } else {
                choice.leads[1] = choice.leads[1].min(lead);
            }
            *value = best[0].1;
        }
        self.values = values;
        choice
    }

    /// The darkness around the character with the edges `own`, and what the first of these and
    /// all edges outside it explain of that.
    fn around(&self, edges: &[Edge], own: Range<usize>, shapes: &Shapes) -> (Vec<f32>, Vec<f32>) {
        /// Edges to either side that can matter. Those far before add up to nothing, as they
        /// are bars and spaces in turn.
        const NEAR: usize = 12;
        let modules = self.modules();
        let place = |e: &Edge| e.narrow + e.wide * self.ratio;
        let start = place(&edges[own.start]);
        let near = own.start.saturating_sub(NEAR)..=own.start;
        let others = edges[near].iter().chain(edges[own.end..].iter().take(NEAR));
        let others: Vec<_> = others
            .map(|e| (place(e) - e.sign * self.growth / 2., e.sign))
            .collect();
        let sample = |k| {
            let module = start + shapes.module(k);
            let (gain, base) = self.light.at(share(module, self.seen.len()));
            let seen = (self.side.row.at(self.level, self.at(modules, module)) - base) / gain;
            let drawn = others
                .iter()
                .map(|&(at, sign)| sign * phi((module - at) / self.sigma));
            (seen, drawn.sum::<f32>())
        };
        (0..shapes.count).map(sample).unzip()
    }

    /// What lies up to `reach` modules beside the symbol, without the dark ground around a label
    /// that begins at least `margin` modules from the bars.
    fn beside(&self, reach: f32, margin: f32) -> Beside {
        /// Modules of dark ground, more than any element has.
        const GROUND: usize = 6;
        let modules = self.modules();
        let bar = self.narrow_bar();
        let mut beside = Beside {
            dark: 0.,
            bar: false,
            modules: f32::INFINITY,
        };
        for (end, side) in [(0., -1.), (modules, 1.)] {
            let dark = |distance: f32| self.dark(modules, end + side * distance);
            let mut inside = 0.;
            // Blurred bars reach about this far.
            let mut distance = (0.75 + 1.5 * self.sigma).min(2.);
            while distance < reach
                && let Some(value) = dark(distance)
            {
                inside = distance;
                let behind = (1..=2 * GROUND).filter_map(|i| dark(distance + 0.5 * usize_f32(i)));
                let fall = value - behind.fold(value, f32::min);
                // The paper beside a whole symbol is not quite even either.
                beside.bar |= value > 0.4 * bar && fall > (0.1 * bar).max(0.05);
                let ground = |i| dark(distance + usize_f32(i)).is_some_and(|value| value > 0.5);
                if value > 0.3 && distance >= margin && (1..=GROUND).all(ground) {
                    break;
                }
                beside.dark = beside.dark.max(value);
                distance += 0.5;
            }
            beside.modules = beside.modules.min(inside);
        }
        beside
    }

    /// The mean darkness of `module` of a symbol `modules` wide or of one beside it, if the row
    /// reaches that far.
    fn dark(&self, modules: f32, module: f32) -> Option<f32> {
        let last = usize_f32(self.side.row.len() - 1);
        let mut sum = 0.;
        for part in [-0.375, -0.125, 0.125, 0.375] {
            let place = self.at(modules, module + part);
            if !(0. ..=last).contains(&place) {
                return None;
            }
            let (gain, base) = self.light.at(share(module + part, self.seen.len()));
            sum += (self.side.ground.at(self.level, place) - base) / gain;
        }
        Some(sum / 4.)
    }
}

/// The values of one width, drawn from a module before to one after them without their
/// first edge.
struct Shapes {
    width: f32,
    starts: bool,
    count: usize,
    /// Each with its darkness and the energy of that.
    values: Vec<(usize, Vec<f32>, f32)>,
}

impl Shapes {
    fn new(whole: &Whole, wanted: f32, starts: bool) -> Self {
        let code = whole.code;
        let mut shapes = Self {
            width: wanted,
            starts,
            count: f32_usize(((wanted + 2.) * usize_f32(SUB)).round()),
            values: Vec::new(),
        };
        let range = if starts { &code.starts } else { &code.data };
        for v in range.clone() {
            let pattern = &code.patterns[v];
            if (width(pattern, whole.ratio) - wanted).abs() >= 1e-3 {
                continue;
            }
            let mut shape = vec![0.; shapes.count];
            let (mut at, mut sign) = (0., 1.);
            for e in &pattern[..pattern.len() - 1] {
                at += e.narrow + e.wide * whole.ratio;
                sign = -sign;
                let edge = at - sign * whole.growth / 2.;
                for (k, dark) in shape.iter_mut().enumerate() {
                    *dark += sign * phi((shapes.module(k) - edge) / whole.sigma);
                }
            }
            let energy = dot(&shape, &shape);
            shapes.values.push((v, shape, energy));
        }
        shapes
    }

    /// Module of sample `k` from the start of the character.
    fn module(&self, k: usize) -> f32 {
        (usize_f32(k) + 0.5) * (self.width + 2.) / usize_f32(self.count) - 1.
    }
}
