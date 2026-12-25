//! PDF417 guard-strip localization independent of payload row decoding.
//! Fit the repeated start/stop guards across rows, then rectify their bar axes.
use crate::multiformat::linear::pattern_error;
use crate::multiformat::numeric::{f32_u8, f32_usize, usize_f32};
use crate::multiformat::sampling::Gray;
use crate::multiformat::{qr_detect, regions, resample, reverse_runs, runs_into, threshold_into};
use std::array::from_fn;

pub(crate) mod blurred;
pub(crate) mod lines;
mod rows;

type Quad = [[f32; 2]; 4];

// Both guards begin with a wide bar followed by two one-module runs.
// The existing matcher permits at most one module of error per run: even
// the narrower stop guard needs >=6 modules versus <=2 for either neighbor.
// This necessary condition avoids a full pattern score for ordinary stripes.
fn possible_guard(runs: &[f32]) -> bool {
    runs.len() >= 3 && runs[0] >= 3. * runs[1].max(runs[2])
}
/// Width of the start and stop patterns in modules.
const START_MODULES: f32 = 17.;
const STOP_MODULES: f32 = 18.;
/// Guard runs accepted at this pattern error, as exact or (after undoing print
/// gain) gain-corrected matches.
const GUARD_ERROR: f32 = 0.12;
/// Module width in pixels below which a guard's narrow runs round to one or two
/// pixels, and the looser [`SMALL_GUARD_ERROR`] is accepted.
const SMALL_GUARD_MODULE: f32 = 2.5;
const SMALL_GUARD_ERROR: f32 = 0.2;

/// Largest share of the contrast around a blurred start guard that the guard's bars and
/// the mean codeword may leave unexplained: hardly any other print stays below, and more
/// finds few further symbols.
const BLURRED_UNEXPLAINED: f32 = 0.3;

/// An angle first probes every `GUARD_PROBE_STRIDE`-th sampled row. Without a guard
/// match beside a match of a nearby earlier probe row, it skips its full row walk: a
/// guard that can fit a strip (four rows) appears on at least two probe rows.
const GUARD_PROBE_STRIDE: usize = 2;
/// Most places per direction where a guard on a single probe row is followed up.
const FLAT_BANDS: usize = 8;
/// Pixels between two probe rows that no readable symbol fits between.
const CLOSE_PROBES: usize = 12;
/// What strips of blurred guards may use up before they no longer ask for closer rows: each
/// takes one at its second point and gives it back at its fourth, and in a texture most end
/// before that.
const BLURRED_PATIENCE: usize = 16;
/// Probe rows on which a blurred start guard must match.
const BLURRED_PROBES: usize = 4;

/// The modules of the bars and spaces of the start and the stop guard.
pub(crate) const START: [u8; 8] = [8, 1, 1, 1, 1, 1, 1, 3];
pub(crate) const STOP: [u8; 9] = [7, 1, 1, 3, 1, 1, 1, 2, 1];

/// The run widths of a start or stop guard and their sum in modules.
#[inline]
fn guard(start: bool) -> (&'static [u8], f32) {
    if start {
        (&START, START_MODULES)
    } else {
        (&STOP, STOP_MODULES)
    }
}

/// Whether `runs` begin with a guard, and whether exactly. A guard of small modules rounds its
/// narrow runs to one or two pixels by where the symbol falls on the pixel grid: it may match
/// as loosely as one after print gain.
#[inline]
fn match_guard(runs: &[f32], start: bool) -> Option<bool> {
    let (pattern, modules) = guard(start);
    if pattern.len() > runs.len() {
        return None;
    }
    let error = pattern_error(runs, pattern);
    if error <= GUARD_ERROR {
        return Some(true);
    }
    let small = || runs[..pattern.len()].iter().sum::<f32>() < modules * SMALL_GUARD_MODULE;
    let loose = gain_error(runs, pattern) <= GUARD_ERROR || (error <= SMALL_GUARD_ERROR && small());
    loose.then_some(false)
}
/// Guard pattern error after undoing print gain: ink spread widens the bars
/// and narrows the spaces by the same amount, so the sums of neighbouring runs
/// stay put. Blur under a dark threshold does the opposite, thinning narrow bars.
/// The best of a few gain steps counts, in the direction the narrow runs lean.
fn gain_error(runs: &[f32], pattern: &[u8]) -> f32 {
    let modules = f32::from(pattern.iter().sum::<u8>());
    let module = runs[..pattern.len()].iter().sum::<f32>() / modules;
    let lean: f32 = (1..pattern.len() - 1)
        .map(|i| {
            let excess = runs[i] - f32::from(pattern[i]) * module;
            if i % 2 == 0 { excess } else { -excess }
        })
        .sum();
    // Undoing print gain moves a run by up to half a module, some of it back by the scale:
    // that cannot make up for a much worse match.
    let error: f32 = (runs.iter().zip(pattern))
        .map(|(run, &modules)| (run - f32::from(modules) * module).abs())
        .sum();
    if error > (GUARD_ERROR + 0.3) * modules * module {
        return f32::INFINITY;
    }
    let direction = if lean < 0. { -1. } else { 1. };
    let mut best = f32::INFINITY;
    for gain in [0.25f32, 0.5].map(|gain| gain * direction) {
        let mut adjusted = [0f32; 9];
        for (i, value) in adjusted.iter_mut().enumerate().take(pattern.len()) {
            let shift = gain * module * if i % 2 == 0 { 1. } else { -1. };
            *value = (runs[i] - shift).max(module * 0.2);
        }
        best = best.min(pattern_error(&adjusted[..pattern.len()], pattern));
    }
    best
}
/// Whether two quadrilaterals have nearly the same height, so that a taller
/// crop of the same symbol is kept as its own proposal.
fn same_extent(first: &Quad, second: &Quad) -> bool {
    let side = |quad: &Quad| (quad[3][0] - quad[0][0]).hypot(quad[3][1] - quad[0][1]);
    (side(first) / side(second).max(1e-3) - 1.).abs() < 0.04
}
/// The outer edges of a guard on the rows of an image, one below the other.
struct Strip {
    start: bool,
    reversed: bool,
    module: f32,
    points: Vec<[f32; 2]>,
}
/// Rows on which a guard must match for a line through its places.
const LEAST_POINTS: usize = 4;
/// Strips of guards, which of them a later row can still continue, and which ended too soon
/// for a line: new strips take their places.
#[derive(Default)]
struct Strips {
    all: Vec<Strip>,
    active: Vec<usize>,
    free: Vec<usize>,
}
struct Fit {
    start: bool,
    reversed: bool,
    module: f32,
    slope: f32,
    intercept: f32,
    top: f32,
    bottom: f32,
    support: usize,
}
/// Least-squares line `x = intercept + slope * y` through `[x, y]` points.
pub(crate) struct LineFit {
    pub intercept: f32,
    pub slope: f32,
    /// Sum of squared row deviations from the mean row; the slope is 0 without spread.
    pub spread: f32,
}
impl LineFit {
    pub fn at(&self, y: f32) -> f32 {
        self.intercept + self.slope * y
    }
}

/// Fit `x` against `y` by least squares around the point means.
pub(crate) fn fit_line(points: impl Iterator<Item = [f32; 2]> + Clone) -> LineFit {
    let (count, sx, sy) = points
        .clone()
        .fold((0_usize, 0., 0.), |(count, sx, sy), [x, y]| {
            (count + 1, sx + x, sy + y)
        });
    let n = usize_f32(count);
    let (mean_x, mean_y) = (sx / n, sy / n);
    let (covariance, spread) = points.fold((0., 0.), |(covariance, spread), [x, y]| {
        let dy = y - mean_y;
        (covariance + dy * (x - mean_x), spread + dy * dy)
    });
    let slope = if spread > 0. { covariance / spread } else { 0. };
    LineFit {
        intercept: mean_x - slope * mean_y,
        slope,
        spread,
    }
}
impl Strip {
    fn fit(&self) -> Option<Fit> {
        if self.points.len() < LEAST_POINTS {
            return None;
        }
        let n = usize_f32(self.points.len());
        let LineFit {
            intercept,
            slope,
            spread,
        } = fit_line(self.points.iter().copied());
        if spread < 1. {
            return None;
        }
        let error = (self
            .points
            .iter()
            .map(|p| (p[0] - slope * p[1] - intercept).powi(2))
            .sum::<f32>()
            / n)
            .sqrt();
        let top = self.points.first()?[1];
        let bottom = self.points.last()?[1];
        if slope.abs() > 1.4 || error > self.module * 1.2 || bottom - top < self.module * 2. {
            return None;
        }
        Some(Fit {
            start: self.start,
            reversed: self.reversed,
            module: self.module / (1. + slope * slope).sqrt(),
            slope,
            intercept,
            top,
            bottom,
            support: self.points.len(),
        })
    }
}
/// Longest dark patch beside a guard, in modules, that the walk along it crosses.
const COVERED_MODULES: f32 = 24.;

/// Blur and perspective shorten the matched part of a guard strip. Follow the
/// centre of the guard's wide bar along the fitted line until it turns light,
/// so the fitted ends reach the symbol's true top and bottom edges.
fn extend_fit(
    fit: &mut Fit,
    gray: &[u8],
    (width, height): (usize, usize),
    original: &impl Fn(f32, f32) -> [f32; 2],
    step: usize,
    patient: bool,
) {
    let norm = (1. + fit.slope * fit.slope).sqrt();
    let horizontal = fit.module * norm;
    let inward = if fit.start == fit.reversed { -1. } else { 1. };
    let sample = |y: f32, offset: f32| {
        let [px, py] = original(
            fit.slope * y + fit.intercept + inward * offset * horizontal,
            y,
        );
        let (px, py) = (px.round(), py.round());
        let inside = px >= 0. && py >= 0. && px < usize_f32(width) && py < usize_f32(height);
        inside.then(|| f32::from(gray[f32_usize(py) * width + f32_usize(px)]))
    };
    // The centres of the guard's wide bar and wide space.
    let (bar, space) = if fit.start { (4., 15.5) } else { (14.5, 7.5) };
    let bar = |y: f32| sample(y, bar).unwrap_or(255.);
    // The quiet zone, or the wide space where the image ends beside the guard.
    let paper = |y: f32| sample(y, -1.5).or_else(|| sample(y, space)).unwrap_or(255.);
    let (mut dark, mut light) = (0., 0.);
    let (top, bottom) = (fit.top, fit.bottom);
    let samples = 8;
    for i in 0..=samples {
        let y = top + (bottom - top) * usize_f32(i) / usize_f32(samples);
        dark += bar(y);
        light += paper(y);
    }
    let count = usize_f32(samples + 1);
    if (light - dark) / count < 40. {
        return;
    }
    let threshold = (light + dark) / (2. * count);
    let limit = usize_f32(height.max(width));
    let walk = |from: f32, sign: f32| {
        let mut edge = from;
        let mut light_run = 0;
        let mut covered = 0;
        let mut y = from;
        while (y - from).abs() < limit {
            y += sign * usize_f32(step);
            // The quiet zone beside the guard must stay light, or the walk
            // runs on along a dark surface the symbol sits on.
            let quiet = paper(y) > threshold;
            match bar(y) {
                v if v <= threshold && quiet => {
                    edge = y;
                    light_run = 0;
                    covered = 0;
                }
                // A dark patch over the quiet zone too, such as a pen stroke, is
                // crossed, but only light beyond it moves the edge.
                v if v <= threshold
                    && usize_f32((covered + 1) * step) <= fit.module * COVERED_MODULES =>
                {
                    covered += 1;
                }
                _ => {
                    light_run += 1;
                    // The patient walk crosses the cracks that blur, grain and
                    // print wear leave in a guard bar; the plain one stops at
                    // the first gap, which keeps stacked symbols apart.
                    if light_run >= 2
                        && (!patient || usize_f32(light_run * step) >= fit.module * 1.5)
                    {
                        break;
                    }
                }
            }
        }
        edge
    };
    fit.top = walk(top, -1.).min(top);
    fit.bottom = walk(bottom, 1.).max(bottom);
}
/// Where a symbol may lie: a quad laid out along its rows, the support of its guards and
/// the width of their modules in pixels.
pub struct Proposal {
    pub quad: Quad,
    pub support: usize,
    pub module: f32,
    /// Whether the rows run from right to left in the quad.
    pub reversed: bool,
}

/// Whether the least rows of a symbol can be too low for two lines `apart`.
fn low(module: f32, apart: usize) -> bool {
    module * 6. < usize_f32(2 * apart)
}

/// A guard on a probe row.
struct Probe {
    y: usize,
    edge: f32,
    module: f32,
    reversed: bool,
    /// How many more matches it needs.
    more: usize,
}

impl Probe {
    /// A guard is a vertical structure: a match only counts beside one of a nearby earlier row
    /// at about the same place and module size.
    fn beside(&self, before: &Self) -> bool {
        let apart = usize_f32(self.y - before.y);
        self.reversed == before.reversed
            && (before.module / self.module - 1.).abs() < 0.3
            && (before.edge - self.edge).abs() <= apart * 1.5 + self.module * 4.
    }
}

/// Room for a row, read forwards and backwards, its dark pixels, and its runs with their places.
type Buffers = ([Vec<u8>; 2], Vec<bool>, Vec<f32>, Vec<usize>);

/// The start guards on row `y` of `lines`, in both directions, with `blurred` ones, at the local
/// threshold only if the global one shows no guards: it may part a label from its ground.
fn probe(
    lines: &lines::Lines<u8>,
    y: usize,
    blurred: bool,
    ([row, back], bits, runs, offsets): &mut Buffers,
) -> Vec<Probe> {
    let start = usize_f32(lines.sample(y, row));
    let mut found = Vec::new();
    if row.iter().all(|&value| value == row[0]) {
        return found;
    }
    back.clear();
    back.extend(row.iter().rev());
    let width = row.len();
    for mode in 0..2 {
        threshold_into(row, mode, bits);
        runs_into(bits, runs, offsets);
        let none = found.is_empty();
        for reversed in [false, true] {
            if reversed {
                reverse_runs(runs, offsets, width);
            }
            let line = if reversed { &*back } else { &*row };
            let first_black = bits[if reversed { width - 1 } else { 0 }];
            for s in (usize::from(!first_black)..runs.len()).step_by(2) {
                let (left, module, more) = if possible_guard(&runs[s..])
                    && [true, false]
                        .iter()
                        .any(|&start| match_guard(&runs[s..], start).is_some())
                {
                    // A loose module estimate: only ratios and a tolerance use it.
                    let module = runs[s..s + 8].iter().sum::<f32>() / 15.;
                    (usize_f32(offsets[s]), module, 1)
                } else if blurred
                    && (mode == 0 || none)
                    && let Some((left, module)) = blurred::start(line, offsets, s, blurred::CLEAR)
                {
                    (left, module, BLURRED_PROBES - 1)
                } else {
                    continue;
                };
                let edge = if reversed {
                    start + usize_f32(width) - left
                } else {
                    start + left
                };
                found.push(Probe {
                    y,
                    edge,
                    module,
                    reversed,
                    more,
                });
            }
        }
    }
    found
}

/// The bands of rows that can show guards, from a probe of sparse rows: none for all rows, if a
/// guard matches on enough of them, or the surroundings of guards that may be too low for that
/// and also match `fine` rows further on.
fn guard_bands(lines: &lines::Lines<u8>, step: usize, fine: usize) -> Option<Vec<(usize, usize)>> {
    let height = lines.height;
    let step = step * GUARD_PROBE_STRIDE;
    let mut bands: Vec<(usize, usize)> = Vec::new();
    let mut buffers = Buffers::default();
    // The guards of the previous rows.
    let mut recent: Vec<Probe> = Vec::new();
    let mut blank = true;
    for y in (0..height + step).step_by(2 * step) {
        let next = if y < height {
            probe(lines, y, true, &mut buffers)
        } else {
            Vec::new()
        };
        // Between two rows without a guard is at most one row of a guard: too few of a blurred
        // one, and none if the rows are close.
        let empty = blank && next.is_empty();
        let between = y
            .checked_sub(step)
            .filter(|_| !empty || 2 * step > CLOSE_PROBES);
        let between = between.map(|y| (y, probe(lines, y, !empty, &mut buffers)));
        blank = next.is_empty();
        for (y, mut found) in between.into_iter().chain([(y, next)]) {
            recent.retain(|before| y - before.y <= 2 * step);
            for guard in &mut found {
                let before = recent.iter().filter(|before| guard.beside(before));
                let more = before.map(|before| before.more - 1).min();
                guard.more = more.map_or(guard.more, |more| more.min(guard.more));
            }
            if found.iter().any(|guard| guard.more == 0) {
                return None;
            }
            let flat = |guard: &&Probe| guard.more == 1 && low(guard.module, step);
            if bands.len() < FLAT_BANDS && y + fine < height && found.iter().any(|g| flat(&g)) {
                let next = probe(lines, y + fine, true, &mut buffers);
                let mut next = next.iter().filter(|next| next.more == 1);
                if next.any(|next| found.iter().filter(flat).any(|guard| next.beside(guard))) {
                    let from = bands.last().map_or(0, |band| band.1);
                    bands.push((y.saturating_sub(step).max(from), (y + step).min(height)));
                }
            }
            recent.append(&mut found);
        }
    }
    Some(bands)
}

/// Most strips of a slot, and most proposals.
const MOST_STRIPS: usize = 1024;
const MOST_PROPOSALS: usize = 96;

impl Strips {
    /// Ends the strips that no row from `y` on can continue.
    fn end(&mut self, y: usize, step: usize) {
        let Self { all, active, free } = self;
        active.retain(|&index| {
            let points = &all[index].points;
            let on = usize_f32(y) - points.last().unwrap()[1] <= usize_f32(step) * 3.;
            if !on && points.len() < LEAST_POINTS {
                free.push(index);
            }
            on
        });
    }

    /// Adds a guard whose outer edge is at `place` to the nearest strip that it continues, or
    /// else as a new one. Returns the number of points of the strip, none if there are too
    /// many strips.
    fn add(
        &mut self,
        (start, reversed, module): (bool, bool, f32),
        place: [f32; 2],
        step: usize,
    ) -> Option<usize> {
        let [x, y] = place;
        let continued = |&index: &usize| {
            let strip = &self.all[index];
            if strip.start != start
                || strip.reversed != reversed
                || (strip.module / module - 1.).abs() >= 0.3
            {
                return None;
            }
            let last = strip.points.last().unwrap();
            let (away, dy) = ((last[0] - x).abs(), y - last[1]);
            // The module allowance for edge jitter shrinks on the finer rows, so a strip
            // cannot creep along unrelated edges.
            let jitter = module * (1. + dy / usize_f32(step)).min(2.);
            (dy > 0. && dy <= usize_f32(step) * 3. && away <= dy * 1.5 + jitter)
                .then_some((away, index))
        };
        let nearest = self.active.iter().filter_map(continued);
        if let Some((_, index)) = nearest.min_by(|a, b| a.0.total_cmp(&b.0)) {
            let strip = &mut self.all[index];
            strip.points.push(place);
            strip.module = (strip.module * 3. + module) / 4.;
            return Some(strip.points.len());
        }
        let strip = Strip {
            start,
            reversed,
            module,
            points: vec![place],
        };
        if let Some(index) = self.free.pop() {
            self.all[index] = strip;
            self.active.push(index);
        } else if self.all.len() == MOST_STRIPS {
            return None;
        } else {
            self.active.push(self.all.len());
            self.all.push(strip);
        }
        Some(1)
    }
}

/// The strips of guards on `lines`, and whether there were too many.
fn guard_strips(lines: &lines::Lines<u8>, step: usize, fine: usize) -> ([Strips; 6], bool) {
    let Some(bands) = guard_bands(lines, step, fine) else {
        return strips_in(lines, step, fine, &[], true);
    };
    let found = strips_in(lines, step, fine, &bands, false);
    // A few pixels decide how many of the sparse rows show a guard. One strip in a band is
    // enough to look for the other symbols of a sheet.
    let mut strips = found.0.iter().flat_map(|slot| &slot.all);
    if strips.any(|strip| strip.fit().is_some()) {
        return strips_in(lines, step, fine, &bands, true);
    }
    found
}

/// The strips of guards in the `bands` of `lines`, on rows `fine` apart, and if `everywhere` also
/// on rows `step` apart outside, and whether there were too many. Slots 0 and 1 hold guards
/// that match as printed, one per threshold mode. Slots 2 and 3 hold guards that match only
/// after undoing print gain; they never mix with exact ones, so gain tolerance cannot disturb a
/// symbol that localizes without it. Slots 4 and 5 hold start guards whose narrow bars blur into
/// one gray band. Guards seen on a few rows only are looked for on rows `fine` apart.
fn strips_in(
    lines: &lines::Lines<u8>,
    step: usize,
    fine: usize,
    bands: &[(usize, usize)],
    everywhere: bool,
) -> ([Strips; 6], bool) {
    let mut slots: [Strips; 6] = Default::default();
    let mut limited = false;
    // The row before and its dark pixels at the two thresholds, which an equal row shares.
    let (mut row, mut previous) = (Vec::with_capacity(lines.width), Vec::new());
    let mut back = Vec::new();
    let mut patience = BLURRED_PATIENCE;
    let mut thresholds: [Vec<bool>; 2] = Default::default();
    let (mut runs, mut offsets) = (Vec::new(), Vec::new());
    // A guard strip that has too few points to fit gets every row until it
    // does, and rows at a third of the step beside it, so flat symbols
    // spanning only a few sampled rows still localize.
    let (mut next_y, mut dense_until) = (0, 0);
    // Rows on which a first match may still ask for closer rows.
    let mut first_matches = FLAT_BANDS;
    let mut bands = bands.iter().peekable();
    loop {
        while bands.next_if(|band| band.1 <= next_y).is_some() {}
        let band = bands.peek().filter(|b| !everywhere || b.0 <= next_y);
        let y = band.map_or(next_y, |band| band.0.max(next_y));
        dense_until = band.map_or(dense_until, |band| band.1.max(dense_until));
        if y >= lines.height || band.is_none() && !everywhere {
            break;
        }
        next_y = if y < dense_until { y + fine } else { y + step };
        let (mut matched, mut first) = (false, false);
        let row_start = usize_f32(lines.sample(y, &mut row));
        if row.iter().all(|&value| value == row[0]) {
            continue;
        }
        back.clear();
        back.extend(row.iter().rev());
        let width = row.len();
        for (mode, bits) in thresholds.iter_mut().enumerate() {
            for slot in [mode, mode + 2, mode + 4] {
                slots[slot].end(y, step);
            }
            if previous != row {
                threshold_into(&row, mode, bits);
            }
            runs_into(bits, &mut runs, &mut offsets);
            for reversed in [false, true] {
                if reversed {
                    reverse_runs(&mut runs, &mut offsets, width);
                }
                let line = if reversed { &back } else { &row };
                let first_black = bits[if reversed { width - 1 } else { 0 }];
                for s in (usize::from(!first_black)..runs.len()).step_by(2) {
                    // The slot, kind, module width and outer edge of the guards here.
                    let mut guards = [None, None];
                    if possible_guard(&runs[s..]) {
                        for (guard, start) in guards.iter_mut().zip([true, false]) {
                            // Looser matches join the print-gain slots, after the exact ones.
                            let slot = match match_guard(&runs[s..], start) {
                                Some(true) => mode,
                                Some(false) => mode + 2,
                                None => continue,
                            };
                            let (pattern, modules) = self::guard(start);
                            let module = runs[s..s + pattern.len()].iter().sum::<f32>() / modules;
                            let edge = offsets[if start { s } else { s + 9 }];
                            *guard = Some((slot, start, module, usize_f32(edge)));
                        }
                    }
                    if guards == [None, None] {
                        guards[0] = blurred::start(line, &offsets, s, blurred::NOISY)
                            .map(|(edge, module)| (mode + 4, true, module, edge));
                    }
                    for (slot, start, module, edge) in guards.into_iter().flatten() {
                        let edge = if reversed {
                            row_start + usize_f32(width) - edge
                        } else {
                            row_start + edge
                        };
                        let kind = (start, reversed, module);
                        let points = slots[slot].add(kind, [edge, usize_f32(y)], step);
                        if slot >= 4 {
                            patience = match points {
                                Some(2) => patience.saturating_sub(1),
                                Some(LEAST_POINTS) => (patience + 1).min(BLURRED_PATIENCE),
                                _ => patience,
                            };
                        }
                        match points {
                            Some(1) => first |= slot < 2 && low(module, step),
                            Some(2 | 3) => matched |= slot < 4 || patience > 0,
                            Some(LEAST_POINTS) => first_matches = FLAT_BANDS,
                            Some(_) => {}
                            None => limited = true,
                        }
                    }
                }
            }
        }
        std::mem::swap(&mut row, &mut previous);
        if first && !matched && first_matches > 0 {
            first_matches -= 1;
            matched = true;
        }
        if matched && fine < step {
            dense_until = dense_until.max(y + step);
            next_y = y + 1;
        }
    }
    (slots, limited)
}

/// The corners of the symbol between a start guard `a` and a stop guard `b`, a sampling `step`
/// taller than the guards, and its module width.
fn between_guards(a: &Fit, b: &Fit, lines: &lines::Lines<u8>, step: f32) -> Option<(Quad, f32)> {
    if (a.slope - b.slope).abs() > 0.12 || !(0.7..=1.4).contains(&(a.module / b.module)) {
        return None;
    }
    let slope = f32::midpoint(a.slope, b.slope);
    let norm = (1. + slope * slope).sqrt();
    let module = f32::midpoint(a.module, b.module);
    let left = a.intercept / norm;
    let right = b.intercept / norm;
    let span = (right - left) * if a.reversed { -1. } else { 1. };
    if !(50.0..650.0).contains(&(span / module)) {
        return None;
    }
    let cross = |g: &Fit, y: f32| ((g.slope * y + g.intercept) * slope + y) / norm;
    // An oblique row must cross the entire guard. Its observed
    // edge interval is shorter than the actual bar height.
    let extent = |g: &Fit| {
        let delta = g.module
            * if g.start { START_MODULES } else { STOP_MODULES }
            * slope
            * if g.start == g.reversed { -1. } else { 1. };
        (
            cross(g, g.top) - (-delta).max(0.),
            cross(g, g.bottom) + delta.max(0.),
        )
    };
    let (at, ab) = extent(a);
    let (mut bt, mut bb) = extent(b);
    let overlap = ab.min(bb) - at.max(bt);
    if overlap < (ab - at).min(bb - bt) * 0.4 {
        return None;
    }
    // The stop guard of a symbol close to others can run on along them, or
    // break off early: the start guard, whose bar is wider, tells the height.
    let share = (bb - bt) / (ab - at) * (a.module / b.module).sqrt();
    if !(0.8..=1.25).contains(&share) {
        (bt, bb) = (at, ab);
    }
    let edge_point = |g: &Fit, cross: f32, side: f32| {
        let y = (cross * norm - g.intercept * slope) / (1. + g.slope * slope);
        let x = g.slope * y + g.intercept;
        lines.to_image(
            x + side * module * 2. / norm,
            y - side * module * 2. * slope / norm,
        )
    };
    let (l, lt, lb, r, rt, rb) = if a.reversed {
        (b, bt, bb, a, at, ab)
    } else {
        (a, at, ab, b, bt, bb)
    };
    let quad = [
        edge_point(l, lt - step, -1.),
        edge_point(r, rt - step, 1.),
        edge_point(r, rb + step, 1.),
        edge_point(l, lb + step, -1.),
    ];
    Some((quad, module))
}

/// Whether two crops along the rows of a symbol are nearly the same.
fn same_crop(p: &Quad, q: &Quad) -> bool {
    let [a, b] = [p, q].map(|quad| [quad[1][0] - quad[0][0], quad[1][1] - quad[0][1]]);
    let [length, other] = [a, b].map(|axis| axis[0].hypot(axis[1]));
    (a[0] * b[1] - a[1] * b[0]).abs() / (length * other) < 0.025
        && (other / length - 1.).abs() < 0.03
        && same_extent(p, q)
        && regions::overlap(p, q) > 0.7
}

/// The places where start and stop guards, or a start guard alone, show a symbol in one of
/// four directions, and whether there were more than fit the limits.
///
/// # Panics
///
/// Panics if the supplied grayscale buffer or dimensions are inconsistent.
pub fn proposals(gray: &[u8], w: usize, h: usize) -> (Vec<Proposal>, bool) {
    // Index 1 holds the proposals of the patient guard walk. They follow every
    // plain proposal, so a taller crop never decodes before the symbol it
    // might otherwise swallow.
    let mut out: [Vec<Proposal>; 2] = [Vec::new(), Vec::new()];
    let mut compact_out: [Vec<Proposal>; 2] = [Vec::new(), Vec::new()];
    let mut limited = false;
    let mut compact_attempts = [0usize; 2];
    for degrees in [0f32, 90., 45., -45.] {
        let lines = lines::Lines::new(gray, [w, h], degrees);
        let original = |x: f32, y: f32| lines.to_image(x, y);
        let step = (lines.height / 400).max(1);
        let (slots, full) = guard_strips(&lines, step, (step / 3).max(1));
        limited |= full;
        for (slot, patient) in (0..6).flat_map(|slot| [(slot, false), (slot, true)]) {
            let which = usize::from(patient);
            let mut fitted: Vec<_> = slots[slot].all.iter().filter_map(Strip::fit).collect();
            for fit in &mut fitted {
                extend_fit(fit, gray, (w, h), &original, step, patient);
            }
            for a in fitted.iter().filter(|g| g.start) {
                let mut paired = false;
                let stops = fitted
                    .iter()
                    .filter(|g| !g.start && g.reversed == a.reversed);
                for b in stops {
                    let Some((quad, module)) = between_guards(a, b, &lines, usize_f32(step)) else {
                        continue;
                    };
                    paired = true;
                    if out.iter().flatten().any(|p| {
                        regions::overlap(&p.quad, &quad) > 0.7
                            && (!patient || same_extent(&p.quad, &quad))
                    }) {
                        continue;
                    }
                    if out[which].len() < MOST_PROPOSALS {
                        out[which].push(Proposal {
                            quad,
                            support: a.support.min(b.support),
                            module,
                            reversed: a.reversed,
                        });
                    } else {
                        limited = true;
                    }
                }
                if paired {
                    continue;
                }
                let rows = rows::GuardRows::new(gray, (w, h), a, original);
                if slot >= 4 && rows.unexplained() > BLURRED_UNEXPLAINED {
                    continue;
                }
                if compact_attempts[which] >= 64 {
                    limited = true;
                    continue;
                }
                compact_attempts[which] += 1;
                let (counted, printed) = match rows.counted(usize_f32(step)) {
                    Some(quads) => (Some(quads), None),
                    None => (None, rows.printed(if slot < 4 { 4. } else { 12. })),
                };
                for quad in counted.into_iter().flatten().chain(printed) {
                    // Preserve overlapping crops with different fitted
                    // axes until row metadata and correction are tested.
                    let mut known = compact_out.iter().flatten();
                    if known.any(|p| same_crop(&p.quad, &quad)) {
                        continue;
                    }
                    if compact_out[which].len() < MOST_PROPOSALS {
                        compact_out[which].push(Proposal {
                            quad,
                            support: a.support,
                            module: a.module,
                            // These quads begin at the start guard.
                            reversed: false,
                        });
                    } else {
                        limited = true;
                    }
                }
            }
        }
    }
    // Fully paired guards take priority over speculative Compact rectangles.
    let ordered = out.into_iter().zip(compact_out);
    let mut ordered: Vec<_> = ordered
        .flat_map(|(full, compact)| full.into_iter().chain(compact))
        .collect();
    limited |= ordered.len() > MOST_PROPOSALS;
    ordered.truncate(MOST_PROPOSALS);
    (ordered, limited)
}

/// Gray level on the cubic surface through the 16 pixels around a place.
/// Unlike [`Gray::levels`] it keeps the contrast of modules little wider than a pixel.
fn cubic(gray: &[u8], w: usize, h: usize, [x, y]: [f32; 2]) -> u8 {
    let place = |v: f32| {
        let weights = resample::cubic_weights(v - v.floor());
        (f32_usize(v.floor()), weights)
    };
    let ((x0, across), (y0, down)) = (place(x), place(y));
    let near = |from: usize, i: usize, end: usize| (from + i).saturating_sub(1).min(end - 1);
    let sum: f32 = down
        .iter()
        .enumerate()
        .map(|(j, weight)| {
            let line = &gray[near(y0, j, h) * w..][..w];
            let row = across.iter().enumerate();
            weight
                * row
                    .map(|(i, weight)| weight * f32::from(line[near(x0, i, w)]))
                    .sum::<f32>()
        })
        .sum();
    f32_u8(sum.round().clamp(0., 255.))
}

/// Pixels of a crop taken together.
const LANES: usize = 8;

/// The part of the image in a quad, upright and at `scale` times its size.
pub fn rectify(
    gray: &[u8],
    w: usize,
    h: usize,
    q: Quad,
    scale: f32,
) -> Option<(Vec<u8>, usize, usize, [f32; 8])> {
    let distance = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let width = f32_usize((distance(q[0], q[1]) * scale).ceil());
    let height = f32_usize((distance(q[0], q[3]) * scale).ceil());
    if width < 30 || height < 8 || width.checked_mul(height)? > 8 * 1024 * 1024 {
        return None;
    }
    let t = qr_detect::homography(
        [
            [0., 0.],
            [usize_f32(width), 0.],
            [usize_f32(width), usize_f32(height)],
            [0., usize_f32(height)],
        ],
        q,
    )?;
    let image = Gray::new(gray, w, h);
    let ends = [w, h].map(|side| usize_f32(side - 1));
    let mut pixels = vec![255; width * height];
    for (y, line) in pixels.chunks_exact_mut(width).enumerate() {
        for (block, pixels) in line.chunks_mut(LANES).enumerate() {
            let first = usize_f32(block * LANES) + 0.5;
            let columns = from_fn(|i| first + usize_f32(i));
            let places = qr_detect::map_row::<LANES>(&t, columns, usize_f32(y) + 0.5);
            if scale > 1. {
                for (i, pixel) in pixels.iter_mut().enumerate() {
                    let place = places.map(|axis| axis[i]);
                    if (0..2).all(|axis| (0. ..=ends[axis]).contains(&place[axis])) {
                        *pixel = cubic(gray, w, h, place);
                    }
                }
            } else {
                for (pixel, level) in pixels.iter_mut().zip(image.levels(places)) {
                    *pixel = f32_u8(level.round());
                }
            }
        }
    }
    Some((pixels, width, height, t))
}

#[cfg(test)]
mod guard_tests {
    use super::*;

    #[test]
    fn cubic_sampling_follows_ramps_and_keeps_thin_lines() {
        let ramp: Vec<u8> = (0..8 * 8).map(|i| 10 * (i % 8) + 5 * (i / 8)).collect();
        for (x, y, value) in [(3., 3., 45), (3.4, 3., 49), (2., 4.6, 43), (0., 0., 0)] {
            assert_eq!(cubic(&ramp, 8, 8, [x, y]), value);
        }
        let mut line = vec![200; 8 * 8];
        for row in line.chunks_mut(8) {
            row[4] = 0;
        }
        let [linear] = Gray::new(&line, 8, 8).levels([[4.4], [3.]]);
        assert!(f32::from(cubic(&line, 8, 8, [4.4, 3.])) + 10. < linear);
    }

    #[test]
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_wrap,
        reason = "The test makes small run widths."
    )]
    fn cheap_guard_check_retains_accepted_patterns() {
        let mut seed = 193_u32;
        let mut accepted = 0;
        for pattern in [&START[..], &STOP[..]] {
            for module in 1..=12 {
                for _ in 0..1000 {
                    let runs: Vec<f32> = pattern
                        .iter()
                        .map(|&n| {
                            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                            (i32::from(n) * module + (seed % 5) as i32 - 2).max(1) as f32
                        })
                        .collect();
                    if pattern_error(&runs, pattern) <= 0.12 {
                        accepted += 1;
                        assert!(possible_guard(&runs));
                    }
                }
            }
        }
        assert!(accepted > 1000);
        assert!(!possible_guard(&[2., 2., 2., 2.]));
    }

    #[test]
    fn guards_with_thinned_bars_match() {
        // A blurred start guard of 10-pixel modules, cut below mid-gray (measured on a
        // photo): the narrow bars lose 3 pixels to their spaces.
        let start = [83., 12., 7., 14., 7., 14., 7., 35.];
        assert!(pattern_error(&start, &START) > GUARD_ERROR);
        assert_eq!(match_guard(&start, true), Some(false));
        // Print gain the other way still matches.
        let gained = [83., 7., 13., 7., 13., 7., 13., 27.];
        assert_eq!(match_guard(&gained, true), Some(false));
    }

    #[test]
    fn a_blurred_guard_is_found_on_a_label_darker_than_its_ground() {
        // The global threshold parts the gray label from the white around it.
        let symbol = blurred::tests::row(&[6, 8, 1, 1, 1, 1, 1, 1, 3, 2, 3, 2, 4], 0.9);
        let mut row = vec![250; 400];
        row.extend(symbol.iter().map(|v| v / 2 + 40));
        row.resize(800, 250);
        let lines = lines::Lines::new(&row, [row.len(), 1], 0.);
        let guards = probe(&lines, 0, true, &mut Buffers::default());
        let at_edge = |guard: &Probe| !guard.reversed && (guard.edge - 418.).abs() < 1.;
        assert!(guards.iter().any(at_edge));
    }

    #[test]
    fn runs_that_are_not_scored_match_no_guard_after_undoing_print_gain() {
        let mut state = 1u32;
        let mut random = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            usize_f32((state >> 16) as usize) / 65_536.
        };
        let mut unscored = 0;
        for i in 0..20_000 {
            let (pattern, modules) = guard(i % 2 == 0);
            let spread = 2.5 * random();
            let runs: Vec<f32> = (pattern.iter().map(|&width| f32::from(width)))
                .map(|width| (width + spread * (random() - 0.5) * 2.).max(0.1) * 3.)
                .collect();
            if gain_error(&runs, pattern).is_finite() {
                continue;
            }
            unscored += 1;
            let module = runs.iter().sum::<f32>() / modules;
            for gain in [-0.5, -0.25, 0.25, 0.5] {
                let undone: Vec<f32> = (runs.iter().zip([1., -1.].iter().cycle()))
                    .map(|(run, side)| (run - gain * side * module).max(module * 0.2))
                    .collect();
                assert!(pattern_error(&undone, pattern) > GUARD_ERROR);
            }
        }
        assert!(unscored > 1000, "{unscored}");
    }

    #[test]
    fn a_strip_in_a_band_opens_all_rows() {
        let (width, height, module) = (120, 240, 2);
        let mut image = vec![255; width * height];
        for (y, row) in image.chunks_exact_mut(width).enumerate() {
            // The sparse rows of the probe show the guard only once.
            if y % 12 != 0 || y == 120 {
                let mut x = 20;
                for (index, &run) in guard(true).0.iter().enumerate() {
                    let end = x + usize::from(run) * module;
                    row[x..end].fill(if index % 2 == 0 { 0 } else { 255 });
                    x = end;
                }
                row[x..x + module].fill(0);
            }
        }
        let lines = lines::Lines::new(&image, [width, height], 0.);
        assert_eq!(guard_bands(&lines, 6, 2), Some(vec![(108, 132)]));
        let (slots, _) = guard_strips(&lines, 6, 2);
        let fit = slots[0].all.iter().find_map(Strip::fit).unwrap();
        assert!(
            fit.top <= 6. && fit.bottom >= 234.,
            "{} {}",
            fit.top,
            fit.bottom
        );
    }

    #[test]
    fn strips_that_end_early_make_room_for_others() {
        let mut strips = Strips::default();
        let mut add = |y: usize| {
            strips.end(y, 1);
            let points = strips.add((true, false, 4.), [0., usize_f32(y)], 1);
            (points, strips.all.len())
        };
        for strip in 0..2 * MOST_STRIPS {
            assert_eq!(add(10 * strip), (Some(1), 1));
        }
        // One of enough points is kept.
        let y = 20 * MOST_STRIPS;
        for point in 0..LEAST_POINTS {
            assert_eq!(add(y + point), (Some(point + 1), 1));
        }
        assert_eq!(add(y + 10), (Some(1), 2));
    }
}
