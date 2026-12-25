//! Outlines of symbols whose start guard was found without a stop guard: Compact
//! PDF417, which has none, and symbols whose stop guard blur or print gain hides.
use super::{Fit, Quad, START_MODULES, blurred, fit_line};
use crate::multiformat::numeric::{f32_isize, f32_usize, usize_f32};
use crate::multiformat::pdf417;

/// Lines across the guard whose gray levels are averaged.
const PROFILE_LINES: usize = 24;
/// Light modules after which the rows have ended; a stop guard holds three.
const END_MODULES: f32 = 4.;
/// Lines followed at once to the end of the rows, and how many of them must be dark.
const END_LINES: usize = 12;
const END_DARK_LINES: usize = 2;
/// Modules of the rows seen at once when following their upper and lower edge: more
/// than the widest space of a codeword, so that every row is dark somewhere.
const EDGE_WINDOW: f32 = 8.;
/// Light modules that end the rows, and how far outside its line an edge is looked for.
const EDGE_GAP: f32 = 1.5;
/// Edge places that give a better direction than the guard, and those that already tell
/// where to look for the next one: seen at an angle, the rows soon leave the guard's direction.
const EDGE_POINTS: usize = 4;
const EDGE_TRACK: usize = 2;
/// Shortest symbol: start guard, left indicator and one column, less one module.
const LEAST_MODULES: f32 = 50.;
/// Longest symbol, 30 columns with both guards and indicators, and some slack.
const MOST_MODULES: f32 = 620.;

/// Lines without a left row indicator that show other print beside a guard, if they are an
/// evenly spread quarter of all.
const LEAST_LINES: usize = 16;

/// The rows of a symbol in the axes of its start guard: `along` them from the guard's
/// outer edge and `across` them, in pixels.
pub(super) struct GuardRows<'a, F> {
    gray: &'a [u8],
    size: (usize, usize),
    fit: &'a Fit,
    /// From the axes of the scan to the image.
    original: F,
    /// The part of the scan's rows that crosses the whole guard is shorter than the
    /// guard is high, so these ends lie outside the fitted ones.
    top: f32,
    bottom: f32,
}

impl<'a, F: Fn(f32, f32) -> [f32; 2]> GuardRows<'a, F> {
    pub(super) fn new(gray: &'a [u8], size: (usize, usize), fit: &'a Fit, original: F) -> Self {
        let mut rows = Self {
            gray,
            size,
            fit,
            original,
            top: 0.,
            bottom: 0.,
        };
        let cross = |y: f32| ((fit.slope * y + fit.intercept) * fit.slope + y) / rows.norm();
        let delta = fit.module * START_MODULES * fit.slope * rows.sign();
        let (top, bottom) = (cross(fit.top), cross(fit.bottom));
        rows.top = top - (-delta).max(0.);
        rows.bottom = bottom + delta.max(0.);
        rows
    }

    fn norm(&self) -> f32 {
        self.fit.slope.hypot(1.)
    }

    fn sign(&self) -> f32 {
        if self.fit.reversed { -1. } else { 1. }
    }

    fn point(&self, along: f32, across: f32) -> [f32; 2] {
        let (slope, intercept) = (self.fit.slope, self.fit.intercept);
        let (norm, along) = (self.norm(), along * self.sign());
        let y = (across * norm - intercept * slope) / norm.powi(2);
        let x = slope * y + intercept;
        (self.original)(x + along / norm, y - along * slope / norm)
    }

    fn pixel(&self, along: f32, across: f32) -> Option<u8> {
        let (w, h) = self.size;
        let [x, y] = self.point(along, across);
        let x = usize::try_from(f32_isize(x.round())).ok()?;
        let y = usize::try_from(f32_isize(y.round())).ok()?;
        (x < w && y < h).then(|| self.gray[y * w + x])
    }

    /// The share of the contrast that a blurred start guard and a codeword after it leave
    /// unexplained in the gray levels between the guard's ends, averaged along it.
    pub(super) fn unexplained(&self) -> f32 {
        let lines = usize_f32(PROFILE_LINES);
        blurred::unexplained::<{ blurred::CODEWORD_END }>(|along| {
            let along = along * self.fit.module;
            let sum: f32 = (0..PROFILE_LINES)
                .map(|line| {
                    let part = (usize_f32(line) + 0.5) / lines;
                    let across = self.top + (self.bottom - self.top) * part;
                    f32::from(self.pixel(along, across).unwrap_or(u8::MAX))
                })
                .sum();
            sum / lines
        })
    }

    /// Whether the symbol is dark at a place, from the gray levels of the guard's wide
    /// bar and of the quiet zone beside it.
    fn darkness(&self) -> Option<impl Fn(f32, f32) -> bool + '_> {
        let mean = |along: f32| {
            let sum: f32 = (1..=5)
                .map(|line| {
                    let part = usize_f32(line) / 6.;
                    let across = self.top + (self.bottom - self.top) * part;
                    f32::from(self.pixel(along, across).unwrap_or(u8::MAX))
                })
                .sum();
            sum / 5.
        };
        let (dark, light) = (mean(self.fit.module * 4.), mean(self.fit.module * -1.5));
        let cut = f32::midpoint(dark, light);
        (light - dark >= 40.).then_some(move |along: f32, across: f32| {
            self.pixel(along, across)
                .is_some_and(|value| f32::from(value) <= cut)
        })
    }

    /// The last place along the rows before a light gap wider than any in the symbol, looked
    /// for from `end` up to `most` between the `edges` of the rows.
    fn end(
        &self,
        dark: &impl Fn(f32, f32) -> bool,
        edges: [[f32; 2]; 2],
        mut end: f32,
        most: f32,
    ) -> f32 {
        let module = self.fit.module;
        let mut along = end;
        while along - end <= module * END_MODULES && along < most {
            along += (module / 2.).max(1.);
            let [upper, lower] = edges.map(|[at, slope]| at + slope * along);
            let count = (0..END_LINES)
                .filter(|&line| {
                    let part = (usize_f32(line) + 0.5) / usize_f32(END_LINES);
                    dark(along, upper + (lower - upper) * part)
                })
                .count();
            if count >= END_DARK_LINES {
                end = along;
            }
        }
        end
    }

    /// The upper and lower edge of the rows as `[position, slope]`, and where the rows end:
    /// the guard's own ends, or lines through the edges found along the rows. A flat
    /// symbol's guard spans too few pixels to tell its direction; the long edges do.
    fn edges(&self, dark: &impl Fn(f32, f32) -> bool) -> ([[f32; 2]; 2], f32) {
        let module = self.fit.module;
        let own = [[self.top, 0.], [self.bottom, 0.]];
        let mut lines = own;
        let mut found: [Vec<[f32; 2]>; 2] = [Vec::new(), Vec::new()];
        // An edge that shows in fewer places than `least` runs along the other one.
        let fitted = |found: &[Vec<[f32; 2]>; 2], least: usize| {
            let fits = [0, 1].map(|side| {
                let places: &Vec<[f32; 2]> = &found[side];
                (places.len() >= least).then(|| fit_line(places.iter().copied()))
            });
            [0, 1].map(|side| match (&fits[side], &fits[1 - side]) {
                (Some(fit), _) => [fit.intercept, fit.slope],
                (None, Some(other)) => {
                    let [at, along] = found[side].last().copied().unwrap_or([own[side][0], 0.]);
                    [at - other.slope * along, other.slope]
                }
                (None, None) => own[side],
            })
        };
        let stride = (module / 2.).max(1.);
        let samples = f32_usize(EDGE_WINDOW * module / stride);
        let fine = (module / 3.).max(0.5);
        let mut along = module * EDGE_WINDOW / 2.;
        let mut end = module * START_MODULES;
        while along < module * MOST_MODULES {
            let [upper, lower] = lines.map(|[at, slope]| at + slope * along);
            let height = lower - upper;
            if height < module * 2. {
                break;
            }
            // Print after the rows has edges of its own.
            end = self.end(dark, lines, end, along + module * EDGE_WINDOW / 2.);
            if along > end {
                break;
            }
            let left = along - module * EDGE_WINDOW / 2.;
            // From inside the rows outwards, the last dark place before a light gap. Print
            // that goes on, such as a line of text close to the symbol, shows no edge.
            let last = |expected: f32, outward: f32| {
                let mut depth = -(height / 2.).min(module * 4.);
                let mut last = None;
                while depth - last.unwrap_or(0.) <= module * EDGE_GAP {
                    if last.is_some_and(|last| last > module * EDGE_GAP) {
                        return None;
                    }
                    let across = expected + outward * depth;
                    if (0..=samples).any(|i| dark(left + usize_f32(i) * stride, across)) {
                        last = Some(depth);
                    }
                    depth += fine;
                }
                last.map(|last| expected + outward * (last + fine / 2.))
            };
            for ((edge, expected), outward) in found.iter_mut().zip([upper, lower]).zip([-1., 1.]) {
                edge.extend(last(expected, outward).map(|at| [at, along]));
            }
            lines = fitted(&found, EDGE_TRACK);
            along += module * EDGE_WINDOW * 0.75;
        }
        let lines = fitted(&found, EDGE_POINTS);
        let end = self.end(dark, lines, module * START_MODULES, module * MOST_MODULES);
        (lines, end)
    }

    /// The outline from the guard to `beyond` modules after the rows end.
    pub(super) fn printed(&self, beyond: f32) -> Option<Quad> {
        let module = self.fit.module;
        let (edges, end) = self.edges(&self.darkness()?);
        let across = |side: usize, along: f32| edges[side][0] + edges[side][1] * along;
        // The row reader wants two light modules beside a guard, whatever blur and
        // print gain take from them.
        let (left, right) = (-4. * module, end + beyond * module);
        let margin = 2. * module;
        (end >= module * LEAST_MODULES).then(|| {
            [
                self.point(left, across(0, left) - margin),
                self.point(right, across(0, right) - margin),
                self.point(right, across(1, right) + margin),
                self.point(left, across(1, left) + margin),
            ]
        })
    }

    /// The outlines of a Compact and of a full symbol with the column count that the
    /// left row indicators agree on, `margin` pixels beyond the guard's ends.
    pub(super) fn counted(&self, margin: f32) -> Option<[Quad; 2]> {
        let module = self.fit.module;
        let (top, bottom) = (self.top - margin, self.bottom + margin);
        let width = f32_usize((module * 38.).ceil());
        if width < 38 {
            return None;
        }
        let mut votes = [[0usize; 30]; 3];
        let mut modules = Vec::new();
        let samples = f32_usize(((bottom - top) / module.max(1.)).ceil().clamp(3., 270.));
        let quarter = samples.div_ceil(4);
        let spread = (0..4).flat_map(|first| (first..samples).step_by(4));
        for (read, i) in spread.enumerate() {
            if read == quarter && read >= LEAST_LINES && modules.is_empty() {
                return None;
            }
            let across = top + (usize_f32(i) + 0.5) * (bottom - top) / usize_f32(samples);
            let row: Vec<u8> = (0..width)
                .map(|x| {
                    self.pixel(usize_f32(x) - module * 2., across)
                        .unwrap_or(u8::MAX)
                })
                .collect();
            if let Some((value, cluster, module)) =
                pdf417::left_indicator(&row, 0).or_else(|| pdf417::left_indicator(&row, 1))
            {
                votes[cluster][value % 30] += 1;
                modules.push(module);
            }
        }
        let mut metadata = [0; 3];
        for (i, counts) in votes.iter().enumerate() {
            let (value, &count) = counts.iter().enumerate().max_by_key(|(_, count)| *count)?;
            if count < 2 || count * 2 <= counts.iter().sum() {
                return None;
            }
            metadata[i] = value;
        }
        let columns = metadata[2] + 1;
        pdf417::metadata(metadata[0], metadata[1], columns)?;
        // Keep an extra module beyond the two-module quiet zone so resampling and
        // reversed scanline edge rounding cannot shorten it below the reader gate.
        modules.sort_by(f32::total_cmp);
        let read = modules[modules.len() / 2];
        let quad = |modules: usize| {
            let end = read * usize_f32(modules + 4);
            [
                self.point(-2. * module, top),
                self.point(end, top),
                self.point(end, bottom),
                self.point(-2. * module, bottom),
            ]
        };
        Some([quad((columns + 2) * 17), quad((columns + 3) * 17 + 18)])
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    use super::GuardRows;
    use crate::multiformat::numeric::{f32_usize, usize_f32};
    use crate::multiformat::pdf_localize::Fit;

    #[test]
    fn a_quarter_of_the_lines_tells_a_guard_without_row_indicators() {
        // Start guards of two pixels per module in 200 rows, with nothing beside them.
        let (w, h) = (120, 200);
        let modules = b"11111111010101000";
        let line = |x: usize| match x.checked_sub(20).and_then(|x| modules.get(x / 2)) {
            Some(b'1') => 0,
            _ => 255,
        };
        let gray: Vec<u8> = (0..w * h).map(|at| line(at % w)).collect();
        // One line is read for each module that the guard is high: every fourth, spread over
        // all of it, or each one of a guard so low that a quarter would be fewer than 16.
        for (height, step) in [(100, 4), (64, 4), (60, 1)] {
            let fit = Fit {
                start: true,
                reversed: false,
                module: 2.,
                slope: 0.,
                intercept: 20.,
                top: 0.,
                bottom: usize_f32(height * 2),
                support: height * 2,
            };
            let lines = RefCell::new(BTreeSet::new());
            let place = |x, y| {
                lines.borrow_mut().insert(f32_usize(y) / 2);
                [x, y]
            };
            let rows = GuardRows::new(&gray, (w, h), &fit, place);
            assert!(rows.counted(0.).is_none());
            assert!(lines.into_inner().into_iter().eq((0..height).step_by(step)));
        }
    }
}
