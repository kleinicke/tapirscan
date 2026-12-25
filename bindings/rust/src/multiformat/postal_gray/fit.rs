//! A postal symbol drawn with all its bars and fitted to the gray levels of its band at
//! once: where each bar lies under perspective, the blur, how much the bars grew, how high
//! the short ones reach and the light. Bars that run together are told apart this way, as
//! each is judged beside what its neighbours explain.
use super::bands::{Band, Frame, point};
use super::starts::Start;
use crate::multiformat::blur::{System, bell, dot, phi};
use crate::multiformat::four_state::{Bar, Row};
use crate::multiformat::numeric::{f32_usize, usize_f32};
use std::array::from_fn;

/// The numbers of the unknowns of a step: the places along and across the symbol with the
/// shared divisor of perspective, the logarithms of the blurs along and across it, the growth
/// of the bars, the two levels between the bands, and last the light.
const ACROSS: usize = 3;
const DIVISOR: usize = 6;
const BLUR: usize = 8;
const GROWTH: usize = 10;
const LEVELS: usize = 11;
const UNKNOWNS: usize = 17;

/// Rounds of fitting and choosing the bars again, and steps of a fit.
const ROUNDS: usize = 6;
const STEPS: usize = 4;
/// Least lead of each group of bars over the next best choice, in shares of the noise.
const LEAD: f32 = 10.;
/// Pixels of a band that are enough for a fit.
const PIXELS: f32 = 3000.;
/// Pixels for a first fit, which rules out most of what is no symbol.
const FEW_PIXELS: f32 = 800.;

/// What the bars of a symbol can be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    /// Tall and short bars, two or three tall ones of five.
    Two { postnet: bool, planet: bool },
    /// Characters of two ascenders and two descenders, between a start and a stop bar or not.
    Royal { framed: bool },
    /// Every bar for itself.
    Free,
}

/// Bars next to each other that are chosen together, and what they can be: bits for the
/// upper parts, then for the lower ones.
pub(super) struct Group {
    first: usize,
    count: usize,
    pub choices: Vec<u16>,
}

impl Group {
    /// The bars that have the part which `choice` of one half stands for.
    pub(super) fn bars(&self, choice: u16) -> impl Iterator<Item = usize> {
        let first = self.first;
        (0..self.count)
            .filter(move |k| choice >> k & 1 == 1)
            .map(move |k| first + k)
    }
}

impl Kind {
    pub(super) fn two_state(self) -> bool {
        matches!(self, Self::Two { .. })
    }

    /// Shares of the height where the upper part of the bars ends and the lower one starts.
    pub(super) fn levels(self) -> [f32; 2] {
        if self.two_state() {
            [0.5, 0.9]
        } else {
            [0.375, 0.625]
        }
    }

    /// Lead that makes a read sure: characters without any check need more.
    fn sure(self) -> f32 {
        if self == (Self::Royal { framed: false }) {
            3. * LEAD
        } else {
            LEAD
        }
    }

    /// Lead that half of the groups of a symbol have at least after a first fit to few pixels.
    /// The short bars of two-state codes differ from the tall ones in fewer of them.
    fn likely(self) -> f32 {
        if self.two_state() { 2. } else { 4. }
    }

    /// The groups of the upper parts (`half` 0) or the lower ones in order, with what they
    /// can be whichever way the symbol is read.
    pub(super) fn halves(self, bars: usize, half: usize) -> Vec<Group> {
        if self == Self::Free {
            let group = |first: usize| {
                let count = (bars - first).min(3);
                Group {
                    first,
                    count,
                    choices: (0..1 << count).collect(),
                }
            };
            return (0..bars).step_by(3).map(group).collect();
        }
        let mut groups = self.groups(bars, false);
        for (group, turned) in groups.iter_mut().zip(self.groups(bars, true)) {
            group.choices.extend(turned.choices);
            for choice in &mut group.choices {
                *choice = *choice >> (half * group.count) & ((1 << group.count) - 1);
            }
            group.choices.sort_unstable();
            group.choices.dedup();
        }
        groups.sort_by_key(|group| group.first);
        groups
    }

    /// Groups of `bars` bars, read forwards or upside down.
    fn groups(self, bars: usize, turned: bool) -> Vec<Group> {
        let single = |first, choice| Group {
            first,
            count: 1,
            choices: vec![choice],
        };
        let parts = |edge: usize, count: usize, choices: Vec<u16>| {
            (0..(bars - 2 * edge) / count).map(move |i| Group {
                first: edge + i * count,
                count,
                choices: choices.clone(),
            })
        };
        match self {
            Self::Two { postnet, planet } => {
                let tall = |n: u32| (0..32_u16).filter(move |c| c.count_ones() == n);
                let mut choices: Vec<u16> = Vec::new();
                if postnet {
                    choices.extend(tall(2));
                }
                if planet {
                    choices.extend(tall(3));
                }
                let mut groups = vec![single(0, 1), single(bars - 1, 1)];
                groups.extend(parts(1, 5, choices));
                groups
            }
            Self::Royal { framed } => {
                let pairs = || (0..16_u16).filter(|c| c.count_ones() == 2);
                let choices: Vec<u16> = pairs()
                    .flat_map(|up| pairs().map(move |down| up | down << 4))
                    .collect();
                let mut groups = Vec::new();
                if framed {
                    let [start, stop] = if turned { [3, 2] } else { [1, 3] };
                    groups.extend([single(0, start), single(bars - 1, stop)]);
                }
                groups.extend(parts(usize::from(framed), 4, choices));
                groups
            }
            Self::Free => parts(0, 1, vec![0, 1, 2, 3]).collect(),
        }
    }
}

/// A pixel: its place from the middle of the band in half lengths, and its darkness.
struct Pixel {
    at: [f32; 2],
    dark: f32,
}

/// The pixels of a band and a little around it.
struct Patch {
    band: Band,
    unit: f32,
    pixels: Vec<Pixel>,
}

#[derive(Clone)]
struct Symbol<'a> {
    patch: &'a Patch,
    kind: Kind,
    bars: usize,
    /// The upper and lower parts of the bars, from 0 to 1.
    states: [Vec<f32>; 2],
    /// Numerators of the module along and of the place across, and the divisor of both.
    map: [f32; 8],
    /// Along the symbol and across it: motion blurs one of them more.
    blur: [f32; 2],
    growth: f32,
    levels: [f32; 2],
    light: [f32; 4],
    /// Mean square of what the drawing leaves.
    noise: f32,
}

/// What the bars near a place along the symbol sum up to for the upper parts, the lower
/// parts and all: the darkness and its changes with the place, the blur and the growth.
type Stripes = [[f32; 4]; 3];

impl Patch {
    fn new(frame: &Frame<'_>, band: Band, enough: f32) -> Self {
        let pad = band.height / 4. + 1.;
        let [along, over] = [band.length / 2. + 1.5 * pad, band.height / 2. + pad];
        let unit = band.length / 2.;
        let corner = |k: usize| band.axis[k].abs() * along + band.axis[1 - k].abs() * over;
        let range = |k: usize, size: usize| {
            let (middle, reach) = (band.centre[k], corner(k));
            f32_usize((middle - reach).max(0.))..f32_usize((middle + reach).max(0.) + 1.).min(size)
        };
        let mut pixels = Vec::new();
        // Every so many pixels of a row, shifted from one row to the next.
        let every = f32_usize(4. * along * over / enough) + 1;
        let shift = 2 * (every + 1) / 5;
        for y in range(1, frame.height) {
            for x in range(0, frame.width) {
                if !(x + shift * y).is_multiple_of(every) {
                    continue;
                }
                let [dx, dy] = [
                    usize_f32(x) + 0.5 - band.centre[0],
                    usize_f32(y) + 0.5 - band.centre[1],
                ];
                let u = dx * band.axis[0] + dy * band.axis[1];
                let v = dy * band.axis[0] - dx * band.axis[1];
                if u.abs() <= along && v.abs() <= over {
                    pixels.push(Pixel {
                        at: [u / unit, v / unit],
                        dark: 255. - f32::from(frame.light[y * frame.width + x]),
                    });
                }
            }
        }
        Self { band, unit, pixels }
    }
}

impl<'a> Symbol<'a> {
    /// A symbol with the bars of `start`.
    fn new(patch: &'a Patch, start: &Start) -> Option<Self> {
        let bars = start.states[0].len();
        // The line of places with equal divisors: exact at both ends and in the middle.
        let mut line = System::<3>::EMPTY;
        for (place, share) in start.places.into_iter().zip([0., 0.5, 1.]) {
            let (t, module) = (place / patch.unit, 2. * share * usize_f32(bars - 1) + 0.5);
            line.add(&[t, 1., -module * t], module);
        }
        let [rise, middle, bend] = line.solve(0., 1e-9)?;
        let across = patch.unit / patch.band.height;
        let mut symbol = Self {
            patch,
            kind: start.kind,
            bars,
            states: start.states.clone(),
            map: [rise, 0., middle, 0.5 * bend, across, 0.5, bend, 0.],
            blur: [start.blur; 2],
            growth: 0.,
            levels: start.kind.levels(),
            light: [1., 0., 0., 0.],
            noise: f32::INFINITY,
        };
        symbol.relight();
        symbol.noise.is_finite().then_some(symbol)
    }

    /// Modules and heights per pixel in the middle of the band.
    fn scales(&self) -> [f32; 2] {
        [0, ACROSS].map(|k| self.map[k].hypot(self.map[k + 1]) / self.patch.unit)
    }

    /// The bars within `reach` of a place along the symbol.
    fn near(&self, module: f32, reach: f32) -> std::ops::Range<usize> {
        let from = f32_usize(((module - reach - 1.) / 2.).ceil());
        from..f32_usize(f32::midpoint(module, reach) + 1.).min(self.bars)
    }

    /// How far a place along the symbol lies past both edges of a bar, in shares of the blur.
    fn edges(&self, module: f32, bar: usize, soft: f32) -> [f32; 2] {
        let place = module - 2. * usize_f32(bar);
        [place + self.growth, place - 1. - self.growth].map(|past| past / soft)
    }

    fn stripes(&self, module: f32, soft: f32, changes: bool) -> Stripes {
        let mut out = [[0.; 4]; 3];
        let reach = 4. * soft + self.growth.abs();
        for i in self.near(module, reach) {
            let [rise, fall] = self.edges(module, i, soft);
            let mut bar = [phi(rise) - phi(fall), 0., 0., 0.];
            if changes {
                let [up, down] = [bell(rise), bell(fall)];
                bar[1] = (up - down) / soft;
                bar[2] = fall * down - rise * up;
                bar[3] = (up + down) / soft;
            }
            for (sum, share) in out
                .iter_mut()
                .zip([self.states[0][i], self.states[1][i], 1.])
            {
                for (sum, part) in sum.iter_mut().zip(bar) {
                    *sum += share * part;
                }
            }
        }
        out
    }

    /// Module along and place across of a pixel, and one over their divisor.
    fn place(&self, [t, v]: [f32; 2]) -> [f32; 3] {
        let m = &self.map;
        let share = 1. / (1. + m[DIVISOR] * t + m[DIVISOR + 1] * v).max(0.2);
        [
            (m[0] * t + m[1] * v + m[2]) * share,
            (m[ACROSS] * t + m[ACROSS + 1] * v + m[ACROSS + 2]) * share,
            share,
        ]
    }

    /// How much of a pixel at `height` the upper part, the middle and the lower part cover.
    fn cover(&self, height: f32, soft: f32) -> [f32; 3] {
        let edge = |at: f32| phi((height - at) / soft);
        let [top, first, last, bottom] = [
            edge(0.),
            edge(self.levels[0]),
            edge(self.levels[1]),
            edge(1.),
        ];
        if self.kind.two_state() {
            [top - first, first - bottom, 0.]
        } else {
            [top - first, first - last, last - bottom]
        }
    }

    fn drawn(&self, at: [f32; 2], [sm, sh]: [f32; 2]) -> f32 {
        let [module, height, _] = self.place(at);
        let [up, down, all] = self.stripes(module, sm, false).map(|s| s[0]);
        dot(&[up, all, down], &self.cover(height, sh))
    }

    fn soft(&self) -> [f32; 2] {
        let scales = self.scales();
        from_fn(|k| scales[k] * self.blur[k])
    }

    /// Fit the light to the bars as they lie, and measure what is left.
    fn relight(&mut self) {
        let soft = self.soft();
        let mut system = System::<4>::EMPTY;
        let mut squares = 0.;
        for p in &self.patch.pixels {
            let drawn = self.drawn(p.at, soft);
            let t = p.at[0];
            system.add(&[drawn, drawn * t, 1., t], p.dark);
            squares += p.dark * p.dark;
        }
        let right = system.right;
        let Some(light) = system.solve(1e-6, 1e-4) else {
            self.noise = f32::INFINITY;
            return;
        };
        self.light = light;
        self.noise =
            ((squares - dot(&light, &right)) / usize_f32(self.patch.pixels.len())).max(0.01);
        if light[0] - light[1].abs() < 3. {
            self.noise = f32::INFINITY;
        }
    }

    /// Move everything at once by a damped Gauss-Newton step; whether it saved much.
    fn step(&mut self) -> bool {
        /// Where the unknowns besides the places are drawn to, and how strongly, in shares
        /// of the noise.
        const PULLS: [(usize, f32); 5] = [
            (BLUR, 1.),
            (BLUR + 1, 1.),
            (GROWTH, 20.),
            (LEVELS, 200.),
            (LEVELS + 1, 200.),
        ];
        let soft = self.soft();
        let [gain, tilt, base, slope] = self.light;
        let mut system = System::<UNKNOWNS>::EMPTY;
        let two = self.kind.two_state();
        for p in &self.patch.pixels {
            let [t, v] = p.at;
            let [module, height, share] = self.place(p.at);
            let [up, down, all] = self.stripes(module, soft[0], true);
            let cover = self.cover(height, soft[1]);
            let sum = |k: usize| up[k] * cover[0] + all[k] * cover[1] + down[k] * cover[2];
            let edge = |at: f32| {
                let z = (height - at) / soft[1];
                (z, bell(z) / soft[1])
            };
            let edges = [
                edge(0.),
                edge(self.levels[0]),
                edge(self.levels[1]),
                edge(1.),
            ];
            // The darkness that starts at each edge.
            let jumps = if two {
                [up[0], all[0] - up[0], 0., -all[0]]
            } else {
                [up[0], all[0] - up[0], down[0] - all[0], -down[0]]
            };
            let mut by_height = 0.;
            let mut by_blur = 0.;
            for ((z, slope), jump) in edges.into_iter().zip(jumps) {
                by_height += jump * slope;
                by_blur -= jump * slope * z * soft[1];
            }
            let gain = gain + tilt * t;
            let drawn = sum(0);
            let [along, over] = [gain * sum(1) * share, gain * by_height * share];
            let turn = -(along * module + over * height);
            let row = [
                along * t,
                along * v,
                along,
                over * t,
                over * v,
                over,
                turn * t,
                turn * v,
                gain * sum(2),
                gain * by_blur,
                gain * sum(3),
                -gain * jumps[1] * edges[1].1,
                -gain * jumps[2] * edges[2].1,
                drawn,
                drawn * t,
                1.,
                t,
            ];
            system.add(&row, p.dark - gain * drawn - base - slope * t);
        }
        let wanted = self.kind.levels();
        let now = [
            (self.blur[0] / 0.6).ln(),
            (self.blur[1] / 0.6).ln(),
            self.growth,
            self.levels[0] - wanted[0],
            self.levels[1] - wanted[1],
        ];
        for ((k, strength), off) in PULLS.into_iter().zip(now) {
            system.matrix[k][k] += strength * self.noise;
            system.right[k] -= strength * self.noise * off;
        }
        let Some(step) = system.solve(1e-3, 1e-6) else {
            return false;
        };
        for share in [1., 0.4, 0.15] {
            let mut next = self.clone();
            for (value, step) in next.map.iter_mut().zip(step) {
                *value += share * step;
            }
            next.blur = from_fn(|k| {
                let more = (share * step[BLUR + k]).clamp(-0.7, 0.7).exp();
                (self.blur[k] * more).clamp(0.3, 4.)
            });
            next.growth = (self.growth + share * step[GROWTH]).clamp(-0.3, 0.3);
            next.levels = from_fn(|k| (self.levels[k] + share * step[LEVELS + k]).clamp(0.1, 0.9));
            next.relight();
            if next.noise < self.noise {
                let much = next.noise < 0.997 * self.noise;
                *self = next;
                return much;
            }
        }
        false
    }

    fn fit(&mut self) {
        for _ in 0..STEPS {
            if !self.step() {
                break;
            }
        }
    }

    /// Energies of the bars' parts: the products of what each draws with the others, and
    /// with the light that is seen.
    fn energies(&self) -> (Vec<f32>, Vec<f32>) {
        let n = 2 * self.bars;
        let (mut products, mut wanted) = (vec![0.; n * n], vec![0.; n]);
        let soft = self.soft();
        let [gain, tilt, base, slope] = self.light;
        let two = self.kind.two_state();
        let mut near: Vec<(usize, f32)> = Vec::new();
        for p in &self.patch.pixels {
            let t = p.at[0];
            let [module, height, _] = self.place(p.at);
            let gain = gain + tilt * t;
            let cover = self.cover(height, soft[1]);
            let reach = 4. * soft[0] + self.growth.abs();
            near.clear();
            let mut all = 0.;
            for i in self.near(module, reach) {
                let [rise, fall] = self.edges(module, i, soft[0]);
                let bar = phi(rise) - phi(fall);
                all += bar;
                near.push((i, gain * bar * cover[0]));
                if !two {
                    near.push((self.bars + i, gain * bar * cover[2]));
                }
            }
            let rest = p.dark - base - slope * t - gain * all * cover[1];
            for &(i, part) in &near {
                wanted[i] += part * rest;
                for &(j, other) in &near {
                    products[i * n + j] += part * other;
                }
            }
        }
        (products, wanted)
    }

    /// Choose the bars again, a group at a time beside the others: whether any changed, and
    /// the lead of each group.
    fn choose(&mut self, groups: &[Group]) -> (bool, Vec<f32>) {
        const PASSES: usize = 6;
        let n = 2 * self.bars;
        let (products, wanted) = self.energies();
        let mut values: Vec<f32> = self.states.concat();
        let rest =
            |values: &[f32], i: usize| wanted[i] - dot(&products[i * n..(i + 1) * n], values);
        let mut leads = Vec::with_capacity(groups.len());
        for _ in 0..PASSES {
            let mut changed = false;
            leads.clear();
            for group in groups {
                let halves = if self.kind.two_state() { 1 } else { 2 };
                let places: Vec<usize> = (0..halves * group.count)
                    .map(|k| k / group.count * self.bars + group.first + k % group.count)
                    .collect();
                let before: Vec<f32> = places
                    .iter()
                    .map(|&i| std::mem::take(&mut values[i]))
                    .collect();
                let left: Vec<f32> = places.iter().map(|&i| rest(&values, i)).collect();
                // What each pattern costs, from the one without its first bar.
                let mut costs = vec![0.; 1 << places.len()];
                for pattern in 1..costs.len() {
                    let others = pattern & (pattern - 1);
                    let k = pattern.trailing_zeros() as usize;
                    let row = &products[places[k] * n..(places[k] + 1) * n];
                    let shared: f32 = (k + 1..places.len())
                        .filter(|j| others >> j & 1 == 1)
                        .map(|j| row[places[j]])
                        .sum();
                    costs[pattern] = costs[others] + row[places[k]] + 2. * (shared - left[k]);
                }
                let cost = |choice: u16| costs[usize::from(choice)];
                let choices = group.choices.iter().copied();
                let best = choices
                    .min_by(|&a, &b| cost(a).total_cmp(&cost(b)))
                    .unwrap_or(0);
                // Bars that would rather be what no symbol has are none. What another
                // symbol has must lie twice as far off, as it differs in two bars.
                let far = |(c, cost): (u16, &f32)| {
                    let share = if group.choices.contains(&c) { 0.5 } else { 1. };
                    share * (cost - costs[usize::from(best)])
                };
                let others = (0..).zip(&costs).filter(|&(c, _)| c != best);
                leads.push(others.map(far).fold(f32::INFINITY, f32::min) / self.noise);
                for (k, &i) in places.iter().enumerate() {
                    values[i] = f32::from(best >> k & 1);
                    changed |= (values[i] - before[k]).abs() > 0.5;
                }
            }
            if !changed {
                break;
            }
        }
        let (upper, lower) = values.split_at(self.bars);
        let same = self.states[0] == upper && (self.kind.two_state() || self.states[1] == lower);
        self.states[0].copy_from_slice(upper);
        if !self.kind.two_state() {
            self.states[1].copy_from_slice(lower);
        }
        (!same, leads)
    }

    /// The groups of the bars: a start bar has no lower part; the stop bar, which is first
    /// upside down, has one.
    fn groups(&self) -> Vec<Group> {
        self.kind.groups(self.bars, self.states[1][0] > 0.5)
    }

    /// Fit the bars and choose what they are until that stays; whether they are sure.
    fn settle(&mut self) -> bool {
        self.fit();
        let groups = self.groups();
        let mut sure = false;
        for _ in 0..ROUNDS {
            let (changed, leads) = self.choose(&groups);
            let lead = leads.into_iter().fold(f32::INFINITY, f32::min);
            sure = !changed && lead > self.kind.sure();
            if !changed || lead < LEAD {
                break;
            }
            self.relight();
            self.fit();
        }
        sure && self.noise.is_finite()
    }

    /// The symbol that `start` becomes when it is fitted to a patch of few pixels, if its bars
    /// stand out like those of one.
    fn likely(few: &'a Patch, start: &Start) -> Option<Self> {
        let mut symbol = Self::new(few, start)?;
        symbol.fit();
        let (_, mut leads) = symbol.choose(&symbol.groups());
        let half = leads.len() / 2;
        let lead = *leads.select_nth_unstable_by(half, f32::total_cmp).1;
        (lead > start.kind.likely()).then_some(symbol)
    }

    /// The same symbol fitted on to another patch of its band, if its bars are sure there.
    fn sure(self, patch: &Patch) -> Option<Symbol<'_>> {
        let mut symbol = Symbol { patch, ..self };
        symbol.relight();
        (symbol.noise.is_finite() && symbol.settle()).then_some(symbol)
    }

    /// The point of the frame at a module along the symbol and a height across it: two
    /// linear equations.
    fn point(&self, module: f32, height: f32) -> Option<[f32; 2]> {
        let (map, patch) = (&self.map, self.patch);
        let across = [0, 1].map(|k| map[k] - module * map[DIVISOR + k]);
        let down = [0, 1].map(|k| map[ACROSS + k] - height * map[DIVISOR + k]);
        let rest = [module - map[2], height - map[ACROSS + 2]];
        let cross = |p: [f32; 2], q: [f32; 2]| p[0] * q[1] - p[1] * q[0];
        let area = cross(across, down);
        let t = (rest[0] * down[1] - across[1] * rest[1]) / area;
        let v = (across[0] * rest[1] - rest[0] * down[0]) / area;
        let [u, v] = [t * patch.unit, v * patch.unit];
        (area.abs() > 1e-6).then(|| point(patch.band.centre, patch.band.axis, u, v))
    }

    /// The bars and the outline of the symbol, if that is a plausible one.
    fn row(&self) -> Option<Row> {
        let ends = [0., 2. * usize_f32(self.bars) - 1.];
        let polygon = [
            self.point(ends[0], 0.)?,
            self.point(ends[1], 0.)?,
            self.point(ends[1], 1.)?,
            self.point(ends[0], 1.)?,
        ];
        let open = [self.patch.band.open; 2];
        let bar = |(up, down): (&f32, &f32)| match (*up > 0.5, *down > 0.5) {
            (true, true) => Bar::Full,
            (true, false) => Bar::Ascender,
            (false, true) => Bar::Descender,
            (false, false) => Bar::Tracker,
        };
        let bars: Vec<Bar> = self.states[0]
            .iter()
            .zip(&self.states[1])
            .map(bar)
            .collect();
        // The same digit throughout is a scale with longer ticks.
        let two_state = self.kind.two_state();
        let scale = two_state && bars[1..self.bars - 1].windows(6).all(|b| b[0] == b[5]);
        (!scale).then_some(Row {
            bars,
            polygon,
            open,
            two_state,
        })
    }
}

/// The bars that `starts` become when they are fitted to the pixels of `band`, of the fits
/// that are sure the one that leaves the least.
pub(super) fn row(frame: &Frame<'_>, band: Band, starts: &[Start]) -> Option<Row> {
    if starts.is_empty() {
        return None;
    }
    let few = Patch::new(frame, band, FEW_PIXELS);
    let likely = starts
        .iter()
        .filter_map(|start| Symbol::likely(&few, start));
    let symbols: Vec<Symbol> = likely.collect();
    let patch = (!symbols.is_empty()).then(|| Patch::new(frame, band, PIXELS))?;
    let fits = symbols.into_iter().filter_map(|symbol| symbol.sure(&patch));
    fits.min_by(|a, b| a.noise.total_cmp(&b.noise))?.row()
}

#[cfg(test)]
mod tests {
    use super::super::{bands, starts};
    use super::*;
    use crate::multiformat::four_state::testing::render_on_paper;

    #[test]
    fn halves_hold_the_parts_of_both_directions() {
        let choices = |kind: Kind, bars: usize, half: usize| -> Vec<Vec<u16>> {
            let groups = kind.halves(bars, half);
            groups.into_iter().map(|group| group.choices).collect()
        };
        let pairs = vec![3, 5, 6, 9, 10, 12];
        let framed = Kind::Royal { framed: true };
        // The start bar has an upper part alone, the stop bar both.
        assert_eq!(choices(framed, 6, 0), [vec![1], pairs.clone(), vec![0, 1]]);
        assert_eq!(choices(framed, 6, 1), [vec![0, 1], pairs, vec![1]]);
        let planet = Kind::Two {
            postnet: false,
            planet: true,
        };
        let tall = &choices(planet, 7, 0)[1];
        assert_eq!(tall.len(), 10);
        assert!(tall.iter().all(|choice| choice.count_ones() == 3));
        assert_eq!(choices(Kind::Free, 7, 0).concat().len(), 8 + 8 + 2);
    }

    #[test]
    fn a_fit_to_few_pixels_goes_on_with_more() {
        let bars: Vec<Bar> = (0..67_usize)
            .map(|i| Bar::new(i * i % 11 < 5, i * i % 5 < 2))
            .collect();
        let (gray, width, height) = render_on_paper(&bars, 1.5, 4., 2);
        let frames = Frame::copies(gray.into(), [width, height]);
        let band = bands::find(&frames, [1, 0]).0[0];
        let starts = starts::find(&frames[0], &band, &[(Kind::Free, vec![67])], false, 4);
        let [few, more] = [FEW_PIXELS, PIXELS].map(|n| Patch::new(&frames[0], band, n));
        assert!(more.pixels.len() > 2 * few.pixels.len());
        let fits = starts
            .iter()
            .filter_map(|start| Some((Symbol::likely(&few, start)?.sure(&more)?, start)));
        let best = fits.min_by(|a, b| a.0.noise.total_cmp(&b.0.noise));
        let (symbol, start) = best.expect("a start that fits");
        let read = symbol.row().unwrap();
        assert!(read.bars == bars || read.rotated().bars == bars);
        // As good as a fit to all of the pixels from the start on.
        let mut afresh = Symbol::new(&more, start).unwrap();
        assert!(afresh.settle() && afresh.states == symbol.states);
        assert!(symbol.noise < 1.02 * afresh.noise);
    }
}
