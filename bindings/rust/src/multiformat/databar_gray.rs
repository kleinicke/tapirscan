//! GS1 `DataBar` symbols read from the gray levels of rows across a patch of bars.
//!
//! Scan lines tell bars from spaces with a threshold, which a blur of half a module
//! defeats. Here a row is only searched for the wide elements of a finder; the finder and
//! the characters beside it are then compared with every pattern of their kind, drawn as
//! blurred as the finder looks. The best patterns make up a row of exact runs that the
//! readers of the scan lines check and assemble.
use crate::multiformat::bar_patches::{Patch, inside};
use crate::multiformat::blur::interpolate;
use crate::multiformat::databar::{Place, ScanLine, match_finder};
use crate::multiformat::databar_tables::{EXPANDED_FINDERS, OMNI_FINDERS};
use crate::multiformat::formats::{DATA_BAR, DATA_BAR_EXPANDED};
use crate::multiformat::numeric::{f32_u8, f32_usize, usize_f32};
use crate::multiformat::resample::cubic_weights;
use crate::multiformat::{Detection, databar, expanded, linear, paper, reverse_runs};
use std::array::from_fn;
use std::ops::Range;
use std::sync::OnceLock;

mod patterns;
#[cfg(test)]
pub(crate) mod tests;
use patterns::{BLURS, Bank, FINDER, Family, centre, family};

/// Samples of a row per pixel.
const PIXEL: usize = 3;
const SCALE: f32 = usize_f32(PIXEL);
/// How far a sample may lie beyond the pixels around it, as a share of their contrast: the
/// cubic surface overshoots at sharp edges, which would split wide elements.
const RINGING: f32 = 0.2;
/// Pixels between two rows.
const ROW: f32 = 1.;
/// Pixels around a symbol in which its finders lie.
const MARGIN: f32 = 2.;
/// Largest error of the runs of a finder that is compared.
const FINDER_ERROR: f32 = 0.22;
/// Least correlation of a row with a drawn finder at the place of its runs, before places
/// around it are tried.
const ROUGHLY_LIKE: f32 = 0.8;
/// Correlation of a row with a drawn finder and with a drawn character that reads it, and
/// with both where the row before reads them.
const FINDER_LIKE: f32 = 0.95;
const LIKE: f32 = 0.92;
const STILL_LIKE: f32 = 0.94;
/// Largest share of the misfit of the next best pattern that the best one may have.
const CLEAR: f32 = 0.7;
/// Rows between those searched first, and the rows around a find that are read too.
const APART: usize = 6;
const AROUND: usize = 9;
/// Finders without characters in a row of samples after which the rest of it is left: other
/// print looks like finders too.
const FAILURES: usize = 8;

/// A finder and its characters in a row.
#[derive(Clone, Debug)]
struct Piece {
    expanded: bool,
    /// Whether the finder is printed right to left.
    reverse: bool,
    /// Whether its first element is a bar.
    first_black: bool,
    level: usize,
    /// Where the pattern of the finder starts, in samples, and its module, negative if
    /// `reverse`.
    start: f32,
    module: f32,
    finder: usize,
    /// The characters before and after the finder: pattern and signed module.
    outer: Option<(usize, f32)>,
    inner: Option<(usize, f32)>,
}
impl Piece {
    fn family(&self) -> &'static Family {
        family(self.expanded)
    }
    /// Its first and last place in samples.
    fn ends(&self) -> [f32; 2] {
        let family = self.family();
        let far = self.outer.map_or(self.start, |(_, module)| {
            self.start - module * usize_f32(family.outer().units)
        });
        let end = self.start + self.module * usize_f32(FINDER);
        let near = self.inner.map_or(end, |(_, module)| {
            end - module * usize_f32(family.inner().units)
        });
        [far.min(near), far.max(near)]
    }
    /// The widths of its elements in modules, left to right.
    fn widths(&self) -> Vec<u8> {
        let family = self.family();
        let mut widths = Vec::new();
        if let Some((outer, _)) = self.outer {
            widths.extend(family.outer().widths[outer]);
        }
        widths.extend(&family.finders.widths[self.finder][..5]);
        if let Some((inner, _)) = self.inner {
            widths.extend(family.inner().widths[inner].iter().rev());
        }
        if self.reverse {
            widths.reverse();
        }
        widths
    }
}

/// The widths between the edges of a row.
fn runs(edges: &[f32]) -> Vec<f32> {
    edges.windows(2).map(|pair| pair[1] - pair[0]).collect()
}

/// The darkness of a row at each sample from sample `from` on.
struct Row {
    from: usize,
    dark: Vec<f32>,
}

impl Row {
    /// The row as if its paper were equally light all along.
    fn levelled(mut self) -> Self {
        let pixels = self.dark.iter().step_by(PIXEL);
        let light: Vec<f32> = pixels.map(|dark| 255. - dark).collect();
        // Eight of them are longer than a bar of nine modules of up to nine pixels in a row of half
        // a symbol, which has at least 50.
        let block = light.len().div_ceil(40).clamp(4, 10);
        if let Some(gains) = paper::gains(&light, block, PIXEL * block) {
            for (dark, gain) in self.dark.iter_mut().zip(gains) {
                *dark = 255. - (255. - *dark) * gain;
            }
        }
        self
    }

    /// The edges between bars and spaces, where the row crosses the middle between a
    /// darkest and a lightest place, from its first to its last place, and whether it
    /// starts with a bar.
    fn edges(&self) -> (Vec<f32>, bool) {
        let mut counts = [0_usize; 256];
        for &v in &self.dark {
            counts[usize::from(f32_u8(v))] += 1;
        }
        let level = |share: usize| {
            let mut left = self.dark.len() * share / 100;
            let place = counts.iter().position(|&count| {
                let found = count > left;
                left = left.saturating_sub(count);
                found
            });
            usize_f32(place.unwrap_or(255))
        };
        let turn = ((level(95) - level(5)) * 0.07).max(5.);
        let mut turns: Vec<(usize, f32)> = Vec::new();
        let (mut low, mut high) = ((0, self.dark[0]), (0, self.dark[0]));
        let mut rising = None;
        for (i, &v) in self.dark.iter().enumerate() {
            if v < low.1 {
                low = (i, v);
            }
            if v > high.1 {
                high = (i, v);
            }
            if rising != Some(true) && v > low.1 + turn {
                turns.push(low);
                rising = Some(true);
                high = (i, v);
            } else if rising != Some(false) && v < high.1 - turn {
                turns.push(high);
                rising = Some(false);
                low = (i, v);
            }
        }
        turns.extend(rising.map(|rising| if rising { high } else { low }));
        let mut edges = vec![usize_f32(self.from)];
        for pair in turns.windows(2) {
            let [(from, a), (to, b)] = [pair[0], pair[1]];
            let middle = f32::midpoint(a, b);
            let i = (from + 1..to)
                .find(|&i| (self.dark[i] >= middle) == (b > a))
                .unwrap_or(to);
            let (before, after) = (self.dark[i - 1], self.dark[i]);
            let part = (middle - before) / (after - before);
            edges.push(usize_f32(self.from + i) - 0.5 + part.clamp(0., 1.));
        }
        edges.push(usize_f32(self.from + self.dark.len()));
        (edges, turns.len() > 1 && turns[0].1 > turns[1].1)
    }

    /// Fills `seen` with the row over a pattern of `bank` that ends at `end`, in modules
    /// of `module` samples, with its sign turned if `inverse`, and takes its mean out.
    /// Returns its length after that.
    fn look(&self, bank: &Bank, end: f32, module: f32, inverse: bool, seen: &mut Vec<f32>) -> f32 {
        let sign = if inverse { -1. } else { 1. };
        let from = usize_f32(self.from) + 0.5;
        let places = bank.places(end, module);
        seen.clear();
        seen.extend(places.map(|x| sign * interpolate(&self.dark, x - from)));
        centre(seen)
    }

    /// How alike the row and pattern `pattern` of `bank`, ending at `end`, are.
    fn likeness(
        &self,
        bank: &Bank,
        [level, pattern]: [usize; 2],
        [end, module]: [f32; 2],
        inverse: bool,
        seen: &mut Vec<f32>,
    ) -> f32 {
        let length = self.look(bank, end, module, inverse, seen);
        bank.like(level, pattern, seen) / length
    }

    /// The piece of the row before, if this row shows it at the same place.
    fn same(&self, known: &Piece, seen: &mut Vec<f32>) -> bool {
        let family = known.family();
        let end = known.start + known.module * usize_f32(FINDER);
        let mut like = |bank: &Bank, pattern: usize, end: f32, module: f32| {
            self.likeness(
                bank,
                [known.level, pattern],
                [end, module],
                known.first_black,
                seen,
            ) >= STILL_LIKE
        };
        like(&family.finders, known.finder, end, known.module)
            && known
                .outer
                .is_none_or(|(outer, module)| like(family.outer(), outer, known.start, module))
            && known
                .inner
                .is_none_or(|(inner, module)| like(family.inner(), inner, end, module))
    }

    /// Fits the finder whose runs lie from `from` to `to`: where it starts, its signed
    /// module, blur level and pattern.
    fn finder(
        &self,
        bank: &Bank,
        [from, to]: [f32; 2],
        reverse: bool,
        inverse: bool,
        seen: &mut Vec<f32>,
    ) -> Option<(f32, f32, usize, usize)> {
        let sign = if reverse { -1. } else { 1. };
        let (middle, module) = (
            f32::midpoint(from, to),
            sign * (to - from) / usize_f32(FINDER),
        );
        let mut best = ((0., 0., 0, 0), -1.);
        let mut place = [0., 0.];
        // Closer and closer steps, the last ones for the blur of the pattern found.
        for (size, levels, enough) in [
            ([0.3, 0.04], 1..2, 0.85),
            ([0.15, 0.02], 1..2, 0.9),
            ([0.08, 0.01], 0..BLURS.len(), FINDER_LIKE),
        ] {
            let centre = place;
            let patterns = if levels.len() == 1 {
                0..bank.widths.len()
            } else {
                best.0.3..best.0.3 + 1
            };
            // The middle one comes first.
            for i in [4_u8, 0, 1, 2, 3, 5, 6, 7, 8] {
                let at = [f32::from(i % 3) - 1., f32::from(i / 3) - 1.];
                let at: [f32; 2] = from_fn(|i| centre[i] + size[i] * at[i]);
                let module = module * (1. + at[1]);
                let end = middle + module * (7.5 + at[0]);
                let length = self.look(bank, end, module, inverse, seen);
                for level in levels.clone() {
                    for pattern in patterns.clone() {
                        let like = bank.like(level, pattern, seen) / length;
                        if like > best.1 {
                            best = ((end - 15. * module, module, level, pattern), like);
                            place = at;
                        }
                    }
                }
                if best.1 < ROUGHLY_LIKE {
                    return None;
                }
            }
            if best.1 < enough {
                return None;
            }
        }
        Some(best.0)
    }

    /// The character that ends at `end` and its module, if one pattern fits it clearly
    /// best.
    fn character(
        &self,
        bank: &Bank,
        level: usize,
        [end, module]: [f32; 2],
        inverse: bool,
        seen: &mut Vec<f32>,
    ) -> Option<(usize, f32)> {
        let best = |module: f32, seen: &mut Vec<f32>| {
            let length = self.look(bank, end, module, inverse, seen);
            let (pattern, like, next) = bank.best(level, seen, length);
            ((pattern, module), like, next)
        };
        let (mut found, mut like, mut next) = best(module, seen);
        if (0.8..=0.99).contains(&like) {
            // The pattern found shows the module, with which all are compared again.
            let mut closest = (like, module);
            for stretch in [0.02, -0.02, 0.04, -0.04] {
                let module = module * (1. + stretch);
                let like = self.likeness(bank, [level, found.0], [end, module], inverse, seen);
                if like > closest.0 {
                    closest = (like, module);
                }
            }
            if closest.0 > like {
                (found, like, next) = best(closest.1, seen);
            }
        }
        (like >= LIKE && 1. - like <= CLEAR * (1. - next)).then_some(found)
    }

    /// The finders with characters beside them, but for those at places that are `taken`.
    /// `known` are those of the row before.
    fn pieces(
        &self,
        mask: u64,
        edges: &[f32],
        first_black: bool,
        known: &[Piece],
        taken: impl Fn(f32) -> bool,
    ) -> Vec<Piece> {
        let mut seen = Vec::new();
        let mut out: Vec<Piece> = known
            .iter()
            .filter(|piece| self.same(piece, &mut seen))
            .cloned()
            .collect();
        let runs = runs(edges);
        let mut failures = 0;
        for k in 1..runs.len().saturating_sub(5) {
            if failures == FAILURES {
                break;
            }
            let inverse = (k % 2 == 0) == first_black;
            let place = f32::midpoint(edges[k], edges[k + 5]);
            // The finders of Expanded include their mirror images.
            for (expanded, reverse) in [(false, false), (false, true), (true, false)] {
                let (format, patterns) = if expanded {
                    (DATA_BAR_EXPANDED, &EXPANDED_FINDERS[..])
                } else {
                    (DATA_BAR, &OMNI_FINDERS[..])
                };
                let near = |piece: &Piece| {
                    let middle = piece.start + 7.5 * piece.module;
                    (middle - place).abs() < 8. * piece.module.abs()
                };
                if mask & format == 0
                    || match_finder(&runs[k..], patterns, reverse)
                        .is_none_or(|(_, error)| error > FINDER_ERROR)
                    || out.iter().any(near)
                    || taken(place)
                {
                    continue;
                }
                let family = family(expanded);
                let Some((start, module, level, finder)) = self.finder(
                    &family.finders,
                    [edges[k], edges[k + 5]],
                    reverse,
                    inverse,
                    &mut seen,
                ) else {
                    continue;
                };
                failures += 1;
                let end = start + module * usize_f32(FINDER);
                let outer =
                    self.character(family.outer(), level, [start, module], inverse, &mut seen);
                if outer.is_none() && !expanded {
                    continue;
                }
                let inner =
                    self.character(family.inner(), level, [end, -module], inverse, &mut seen);
                if inner.is_some() || expanded && outer.is_some() {
                    failures = 0;
                    out.push(Piece {
                        expanded,
                        reverse,
                        first_black: inverse,
                        level,
                        start,
                        module,
                        finder,
                        outer,
                        inner,
                    });
                }
            }
        }
        out
    }
}

/// A line of exact runs.
struct Line {
    format: u64,
    start: f32,
    runs: Vec<f32>,
    first_black: bool,
}

/// The lines that the pieces of a row make up: neighbours are joined, and two modules of
/// guard are drawn on each side.
fn lines(mut pieces: Vec<Piece>) -> Vec<Line> {
    pieces.sort_by(|a, b| {
        let start = |piece: &Piece| piece.ends()[0];
        (a.expanded.cmp(&b.expanded)).then(start(a).total_cmp(&start(b)))
    });
    let mut out: Vec<Line> = Vec::new();
    // The end of the piece before, its module, and the colour that follows.
    let mut last = (f32::NEG_INFINITY, 1., false);
    for piece in &pieces {
        let widths = piece.widths();
        let [start, end] = piece.ends();
        let modules: u8 = widths.iter().sum();
        let module = (end - start) / f32::from(modules);
        let format = if piece.expanded {
            DATA_BAR_EXPANDED
        } else {
            DATA_BAR
        };
        let joins = |line: &Line| {
            line.format == format
                && (start - last.0).abs() < 0.8 * module
                && piece.first_black == last.2
        };
        let runs = widths.iter().map(|&width| f32::from(width) * module);
        if let Some(line) = out.last_mut().filter(|line| joins(line)) {
            line.runs.truncate(line.runs.len() - 2);
            line.runs.extend(runs);
        } else {
            out.push(Line {
                format,
                start: start - 2. * module,
                runs: [module; 2].into_iter().chain(runs).collect(),
                first_black: piece.first_black,
            });
        }
        out.last_mut().expect("a line").runs.extend([module; 2]);
        last = (end, module, piece.first_black == (widths.len() % 2 == 0));
    }
    out
}

/// A symbol whose text one row holds, and where the rows show it.
struct Direct {
    read: linear::Read,
    place: Place,
}

/// The symbols read so far on a patch.
#[derive(Default)]
struct Symbols {
    omni: databar::Stacked,
    expanded: expanded::Stacked,
    directs: Vec<Direct>,
}
impl Symbols {
    /// Adds the line of exact runs of row `line`, `cross` samples along the bars.
    fn observe(&mut self, row: &Line, line: usize, cross: f32) {
        let mut offsets = vec![0];
        let mut sum = 0.;
        for run in &row.runs {
            sum += run;
            offsets.push(f32_usize(sum.round()));
        }
        let length = f32_usize(sum.round());
        for reverse in [false, true] {
            let (mut runs, mut offsets) = (row.runs.clone(), offsets.clone());
            let mut first_black = row.first_black;
            if reverse {
                reverse_runs(&mut runs, &mut offsets, length);
                first_black = first_black == (runs.len() % 2 == 1);
            }
            let scan = ScanLine {
                runs: &runs,
                offsets: &offsets,
                first_black,
                // The margins of the runs are drawn: only dark symbols on a light ground.
                light: false,
                reverse,
                length,
                start: row.start,
                cross,
                line,
                step: ROW * SCALE,
            };
            if row.format == DATA_BAR {
                self.omni.observe(scan);
            } else {
                self.expanded.observe(scan);
            }
            for read in linear::decode_candidates(&runs, first_black, row.format, &mut false) {
                let place = Place::new(&scan, read.start, read.end);
                let known = self.directs.iter_mut().any(|direct| {
                    let reach = usize_f32(AROUND) * scan.step;
                    direct.read.text == read.text && direct.place.join(&place, reach)
                });
                if !known {
                    self.directs.push(Direct { read, place });
                }
            }
        }
    }

    fn finish(self) -> Vec<Detection> {
        let step = ROW * SCALE;
        // Two neighbouring rows share pixels.
        let directs = self.directs.into_iter();
        let directs = directs.filter(|direct| direct.place.support > 2);
        let directs = directs.map(|Direct { read, mut place }| {
            place.top -= step / 2.;
            place.bottom += step / 2.;
            Detection::from_linear(read, place.corners(), place.support)
        });
        directs
            .chain(self.omni.finish(step))
            // Without a tolerance: rows this dense tell stacked blocks from those side by side.
            .chain(self.expanded.finish(0.))
            .collect()
    }
}

/// The darkness of the places `columns` in steps of `step` from `from` on, on the cubic
/// surface through the pixels.
fn sample(
    gray: &[u8],
    [w, h]: [usize; 2],
    from: [f32; 2],
    step: [f32; 2],
    columns: Range<usize>,
) -> Row {
    static WEIGHTS: OnceLock<[[f32; 4]; 64]> = OnceLock::new();
    let weights = WEIGHTS.get_or_init(|| from_fn(|i| cubic_weights(usize_f32(i) / 64.)));
    let place = |v: f32, end: usize| {
        let v = f32_usize(v.clamp(0., usize_f32(end - 1)) * 64. + 0.5);
        (v / 64, &weights[v % 64])
    };
    let dark = columns.clone().map(|i| {
        let ((x, across), (y, down)) = (
            place(from[0] - 0.5 + step[0] * usize_f32(i), w),
            place(from[1] - 0.5 + step[1] * usize_f32(i), h),
        );
        let pixels: [[f32; 4]; 4] = if x > 0 && y > 0 && x + 2 < w && y + 2 < h {
            from_fn(|j| {
                let at = (y + j - 1) * w + x - 1;
                let line: [u8; 4] = gray[at..at + 4].try_into().expect("four pixels");
                line.map(f32::from)
            })
        } else {
            let near = |v: usize, i: usize, end: usize| (v + i).saturating_sub(1).min(end - 1);
            from_fn(|j| from_fn(|i| f32::from(gray[near(y, j, h) * w + near(x, i, w)])))
        };
        let mut columns = [0.; 4];
        for (line, down) in pixels.iter().zip(down) {
            for (sum, v) in columns.iter_mut().zip(line) {
                *sum += v * down;
            }
        }
        let light: f32 = columns
            .iter()
            .zip(across)
            .map(|(v, across)| v * across)
            .sum();
        let around = [pixels[1][1], pixels[1][2], pixels[2][1], pixels[2][2]];
        let low = around.into_iter().fold(f32::INFINITY, f32::min);
        let high = around.into_iter().fold(0., f32::max);
        let beyond = RINGING * (high - low);
        let light = light.clamp(low - beyond, high + beyond);
        (255. - light).clamp(0., 255.)
    });
    Row {
        from: columns.start,
        dark: dark.collect(),
    }
}

/// The rows across a patch of an image.
struct Rows<'a> {
    gray: &'a [u8],
    size: [usize; 2],
    patch: &'a Patch,
    mask: u64,
}

/// Whether a symbol of `known` lies at `place` in the image.
fn is_known(known: &[[[f32; 2]; 4]], place: [f32; 2]) -> bool {
    known.iter().any(|quad| inside(quad, place, MARGIN))
}

/// Whether two reads are of one symbol: they have the same text and overlap or touch in the
/// middle of their bars, as those of two slopes or patches do that each show a part of it.
pub fn same_symbol(a: &Detection, b: &Detection) -> bool {
    let starts_in = |read: &Detection, other: &Detection| {
        let [from, to, ..] = read.polygon;
        let start = from_fn(|i| f32::midpoint(from[i], to[i]));
        inside(&other.polygon, start, 2. * MARGIN)
    };
    a.text == b.text && (starts_in(a, b) || starts_in(b, a))
}
impl Rows<'_> {
    fn count(&self) -> usize {
        let [from, to] = self.patch.along;
        f32_usize((to - from) / ROW)
    }
    /// Samples in a row.
    fn columns(&self) -> usize {
        let [from, to] = self.patch.across;
        f32_usize((to - from) * SCALE)
    }
    fn along(&self, line: usize) -> f32 {
        self.patch.along[0] + (usize_f32(line) + 0.5) * ROW
    }
    /// The place in the image `u` across the bars and `v` along them on rows of `slope`.
    fn to_image(&self, [u, v]: [f32; 2], slope: f32) -> [f32; 2] {
        let [from, to] = self.patch.across;
        let v = v + slope * (u - f32::midpoint(from, to));
        self.patch.to_image([u, v])
    }

    /// Reads row `line` beside the symbols `known`. `last` are the pieces of the row before.
    fn look(&self, line: usize, slope: f32, last: &[Piece], known: &[[[f32; 2]; 4]]) -> Vec<Piece> {
        let start = self.patch.across[0];
        let place =
            |sample: f32| self.to_image([start + (sample + 0.5) / SCALE, self.along(line)], slope);
        let (from, to) = (place(0.), place(1.));
        let step = from_fn(|i| to[i] - from[i]);
        // Only the part of the row on the image is read, if a finder has room there.
        let mut ends = [0., usize_f32(self.columns())];
        for i in 0..2 {
            let [a, b] = [0., usize_f32(self.size[i])].map(|end| (end - from[i]) / step[i]);
            ends = [ends[0].max(a.min(b)), ends[1].min(a.max(b))];
        }
        let [start, end] = ends.map(f32_usize);
        if end < start + FINDER {
            return Vec::new();
        }
        let row = sample(self.gray, self.size, from, step, start..end).levelled();
        let (edges, first_black) = row.edges();
        let taken = |sample: f32| is_known(known, place(sample));
        row.pieces(self.mask, &edges, first_black, last, taken)
    }

    /// The symbols that the rows of `slope` make up, their places in samples across the
    /// patch and along it, and the places of all finders in pixels.
    fn symbols(&self, seen: Vec<(usize, Vec<Piece>)>) -> (Vec<Detection>, Vec<(usize, f32)>) {
        let mut symbols = Symbols::default();
        let mut finders = Vec::new();
        for (line, pieces) in seen {
            let centre = |piece: &Piece| (piece.start + 7.5 * piece.module) / SCALE;
            finders.extend(pieces.iter().map(|piece| (line, centre(piece))));
            for row in lines(pieces) {
                symbols.observe(&row, line, self.along(line) * SCALE);
            }
        }
        (symbols.finish(), finders)
    }
}

/// The `DataBar` symbols of the formats in `mask` on a patch of the image, which has less
/// than `left` pixels, beside the symbols `known`, to which they are added. Takes the pixels
/// of the rows read off `left` and stops at zero. `slopes` are the drops of the rows of a
/// symbol per pixel across its bars that are tried, since a tilted one is no rectangle: the
/// later ones where finders of the earlier ones are left over.
pub fn read(
    gray: &[u8],
    size: [usize; 2],
    patch: &Patch,
    mask: u64,
    slopes: &[f32],
    left: &mut f32,
    known: &mut Vec<[[f32; 2]; 4]>,
) -> Vec<Detection> {
    let rows = Rows {
        gray,
        size,
        patch,
        mask,
    };
    let count = rows.count();
    let mut wanted = vec![false; count];
    let around = |wanted: &mut [bool], line: usize| {
        wanted[line.saturating_sub(AROUND)..(line + AROUND + 1).min(count)].fill(true);
    };
    // The rows searched first, with the first slope.
    let mut first: Vec<Option<Vec<Piece>>> = (0..count).map(|_| None).collect();
    *left -= patch.area();
    for line in (APART / 2..count).step_by(APART) {
        let seen = rows.look(line, slopes[0], &[], known);
        if !seen.is_empty() {
            around(&mut wanted, line);
        }
        first[line] = Some(seen);
    }
    let mut reads: Vec<Detection> = Vec::new();
    for &slope in slopes {
        let mut seen: Vec<(usize, Vec<Piece>)> = Vec::new();
        for line in (0..count).filter(|&line| wanted[line]) {
            if *left <= 0. {
                break;
            }
            *left -= usize_f32(rows.columns()) / SCALE * ROW;
            let last = seen.last().map_or(&[][..], |(_, pieces)| pieces);
            let row = first.get_mut(line).and_then(Option::take);
            seen.push((
                line,
                row.unwrap_or_else(|| rows.look(line, slope, last, known)),
            ));
        }
        first.clear();
        let (symbols, finders) = rows.symbols(seen);
        let to_image = |[u, v]: [f32; 2]| rows.to_image([patch.across[0] + u, v], slope);
        for mut read in symbols {
            read.polygon = read.polygon.map(|place| to_image(place.map(|v| v / SCALE)));
            known.push(read.polygon);
            if !reads.iter().any(|known| same_symbol(known, &read)) {
                reads.push(read);
            }
        }
        wanted.fill(false);
        for (line, u) in finders {
            if !is_known(known, to_image([u, rows.along(line)])) {
                around(&mut wanted, line);
            }
        }
    }
    reads
}
