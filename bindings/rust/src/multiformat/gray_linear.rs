//! Code 128, Code 93, Telepen, Code 39, ITF, Codabar, MSI, Code 11, the other 2 of 5 codes
//! and Pharmacode read from the gray levels of a row averaged along the bars, where blur or
//! modules about a pixel wide leave no edges to threshold.
//!
//! Start patterns drawn with a few amounts of blur are compared with the row where light
//! turns to dark near its start, or further on after a light gap as beside other print, at
//! every module width. From each match the characters are followed one by one: the best one
//! at the place expected corrects that place and the module width, whose change along the
//! row is followed too, as on a round or tilted surface. Wherever a stop pattern fits, the
//! characters so far make a symbol; the few that fit best are fitted as a [`whole`],
//! which decides.
mod whole;

use crate::Format;
use crate::multiformat::blur::{bell, dot, interpolate, phi, sample};
use crate::multiformat::ground::on_paper;
use crate::multiformat::linear::{Read, c93_pattern};
use crate::multiformat::linear_tables::{C39, C93, C128, CODA};
use crate::multiformat::numeric::{f32_usize, usize_f32};
use crate::multiformat::{code11, telepen};
use std::{array::from_fn, cell::OnceCell, ops::Range, sync::OnceLock};
use whole::{Failed, Whole};

/// The linear symbologies read here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symbology {
    Code128,
    Code93,
    Code39,
    Itf,
    Codabar,
    Msi,
    Industrial25,
    Iata25,
    Matrix25,
    Datalogic25,
    /// Has no direction: its value is that from `ends[0]` to `ends[1]` of the read.
    Pharmacode,
    Code11,
    Telepen,
}

impl Symbology {
    /// Whether symbols carry a check character, which every read must pass.
    pub fn has_check(self) -> bool {
        matches!(self, Self::Code128 | Self::Code93 | Self::Telepen)
    }
}

/// A read, and where its symbol starts and ends in samples of the row.
#[derive(Debug)]
pub struct Found {
    pub read: Read,
    pub ends: [f32; 2],
    /// Whether a character was computed from the checks.
    pub repaired: bool,
}

/// The first of `reads` without a repaired character, or else the first.
pub fn surest(reads: impl IntoIterator<Item = Found>) -> Option<Found> {
    let mut repaired = None;
    for read in reads {
        if !read.repaired {
            return Some(read);
        }
        repaired.get_or_insert(read);
    }
    repaired
}

/// Samples per module.
const SUB: usize = 2;
/// Light modules compared beyond the start and stop patterns.
const QUIET: usize = 3;
/// Blur of the templates, in modules.
const SIGMAS: [f32; 3] = [0.4, 0.7, 1.05];
/// Module widths looked for, in pixels, and the ratio from one to the next.
const PITCH: [f32; 2] = [0.55, 12.];
const PITCH_RATIO: f32 = 1.07;
const MAX_VALUES: usize = 90;
/// Least range of gray levels of a row with a symbol.
const MIN_CONTRAST: f32 = 10.;

// Costs are the shares of the gray levels' variation that a template leaves unexplained.

/// Largest cost of a start pattern, and at the middle blur of one worth trying others.
const START: f32 = 0.3;
const NEAR_START: f32 = 0.42;
/// Largest cost of the elements that many start patterns share, and how many places of
/// those are tried.
const SHARED: f32 = 0.2;
const SHARED_KEPT: usize = 24;
/// Light modules before a start further on in the box than its first fifth.
const CLEAR: f32 = 5.;
/// The first elements of ITF and of other codes: a search of a row for these serves them all.
const NARROW_START: usize = 4;
/// Modules of the widest start pattern among those codes: every symbol is longer.
const NARROW_MODULES: f32 = 18.;
/// Cost of a character that is right without trying other module widths.
const CLOSE: f32 = 0.12;
/// Mean cost from which other module widths are not worth trying.
const POOR: f32 = 0.2;
/// Cost of a character that may be a scratch; the second in a row ends the symbol.
const BAD: f32 = 0.45;
/// Largest mean cost of the characters, and that of a symbology with as many as [`MANY`], of which
/// one or another resembles any print.
const MEAN: [f32; 2] = [0.3, 0.2];
const MANY: usize = 100;
/// Modules that wide gaps between characters are wider than a narrow space.
const GAPS: [f32; 2] = [0.3, 5.];
/// Largest cost of the stop pattern.
const STOP: f32 = 0.3;
/// Least lead of the characters of a read, all but one, after another one failed the check:
/// wrong ones have a second chance to pass it.
const AGAIN_LEAD: f32 = 15.;
/// Symbols fitted as a whole.
const KEPT: usize = 3;
/// Largest mean cost of a short symbol worth that.
const SHORT: f32 = 0.12;

/// An element: narrow modules, and wide elements whose width is a property of the symbol.
#[derive(Clone, Copy)]
struct Element {
    narrow: f32,
    wide: f32,
}

type Pattern = Vec<Element>;

fn width(pattern: &[Element], ratio: f32) -> f32 {
    pattern.iter().map(|e| e.narrow + e.wide * ratio).sum()
}

/// Elements of whole modules.
fn modules(widths: &[u8]) -> Pattern {
    let element = |&w: &u8| Element {
        narrow: f32::from(w),
        wide: 0.,
    };
    widths.iter().map(element).collect()
}

/// Narrow and wide elements from the last `count` bits of `bits`, first the highest.
fn elements(bits: u16, count: usize) -> Pattern {
    let element = |i| {
        let wide = f32::from(bits >> i & 1);
        Element {
            narrow: 1. - wide,
            wide,
        }
    };
    (0..count).rev().map(element).collect()
}

/// Widths of wide elements that keep every printed one within a tenth or so.
const RATIOS: &[f32] = &[2., 2.5, 3.];

const NARROW: Element = Element {
    narrow: 1.,
    wide: 0.,
};

/// Digits with two wide ones of five elements, bars and spaces in turn, and a space.
fn two_of_five() -> impl Iterator<Item = Pattern> {
    let digits = crate::multiformat::linear::ITF_DIGITS.into_iter();
    digits.map(|digit| elements(u16::from(digit) << 1, 6))
}

/// The same digits in five bars with narrow spaces.
fn two_of_five_bars() -> impl Iterator<Item = Pattern> {
    let bars = two_of_five().map(|digit| digit.into_iter().take(5));
    bars.map(|bars| bars.flat_map(|bar| [bar, NARROW]).collect())
}

/// Bars of three modules for ones among the last `count` bits of `bits` and of one module
/// for zeros, each with the space after it.
fn pharmacode_bars(bits: u8, count: usize) -> Pattern {
    let bars = (0..count).rev().map(|i| 1 + 2 * (bits >> i & 1));
    modules(&bars.flat_map(|bar| [bar, 2]).collect::<Vec<_>>())
}

/// How a symbology is printed, and its templates.
struct Code {
    /// Of every value: start patterns, some with the first character, and characters.
    patterns: Vec<Pattern>,
    starts: Range<usize>,
    data: Range<usize>,
    stops: Vec<Pattern>,
    /// First elements that all start patterns share, where there are many or other
    /// symbologies share them too.
    shared: usize,
    /// Whether these are [`NARROW_START`] narrow elements, whose places in a row are found
    /// once for all symbologies that start with them.
    narrow_start: bool,
    /// Starts followed in either direction.
    tried: usize,
    /// Widths of wide elements in modules, or 0 without such.
    ratios: &'static [f32],
    /// Whether the last space of every value only parts it from the next one, and may be wider
    /// than the narrow ones.
    gaps: bool,
    /// Fewest values, the start included.
    least: usize,
    /// For every ratio and blur.
    banks: Vec<Bank>,
}

struct Bank {
    ratio: f32,
    sigma: f32,
    /// Modules that start templates begin before their pattern.
    lead: f32,
    shared: Option<Template>,
    starts: Vec<Template>,
    data: Vec<Template>,
    /// Characters before a wide gap, where there may be one.
    apart: Vec<Template>,
    stops: Vec<Template>,
}

impl Code {
    fn of(symbology: Symbology) -> &'static Self {
        static CODES: [OnceLock<Code>; 14] = [const { OnceLock::new() }; 14];
        CODES[symbology as usize].get_or_init(|| {
            let mut code = Self::new(symbology);
            for &ratio in code.ratios {
                let banks = SIGMAS.map(|sigma| code.bank(ratio, sigma));
                code.banks.extend(banks);
            }
            code
        })
    }

    fn new(symbology: Symbology) -> Self {
        let mut code = Self {
            patterns: Vec::new(),
            starts: 0..0,
            data: 0..0,
            stops: Vec::new(),
            shared: 0,
            narrow_start: false,
            tried: 10,
            ratios: RATIOS,
            gaps: false,
            least: 2,
            banks: Vec::new(),
        };
        match symbology {
            Symbology::Code128 => {
                let widths = C128[..106].iter().map(|v| v.map(|d| d - b'0'));
                code.patterns = widths.map(|w| modules(&w)).collect();
                (code.starts, code.data) = (103..106, 0..103);
                code.stops = vec![modules(&[2, 3, 3, 1, 1, 1, 2])];
                (code.ratios, code.least) = (&[0.], 3);
            }
            Symbology::Code93 => {
                let widths = C93.iter().map(|&v| c93_pattern(v));
                code.patterns = widths.map(|w| modules(&w)).collect();
                (code.starts, code.data) = (47..48, 0..47);
                code.stops = vec![modules(&[1, 1, 1, 1, 4, 1, 1])];
                (code.ratios, code.least) = (&[0.], 4);
            }
            Symbology::Code39 => {
                code.with_gaps(C39.iter().copied(), 9);
                (code.starts, code.data) = (43..44, 0..43);
                code.stops = vec![elements(C39[43], 9)];
            }
            Symbology::Itf => {
                // Pairs of digits, the first in the bars and the second in the spaces, and
                // from 100 on the start pattern with a pair.
                let digits = crate::multiformat::linear::ITF_DIGITS.map(u16::from);
                let pair = |v: usize| -> u16 {
                    let (bars, spaces) = (digits[v / 10], digits[v % 10]);
                    let bit =
                        |i: u16| ((bars >> i & 1) << (2 * i + 1)) | ((spaces >> i & 1) << (2 * i));
                    (0..5).map(bit).sum()
                };
                let patterns =
                    [10, 14].map(|count| (0..100).map(move |v| elements(pair(v), count)));
                code.patterns = patterns.into_iter().flatten().collect();
                (code.starts, code.data) = (100..200, 0..100);
                code.stops = vec![elements(0b100, 3)];
                (code.shared, code.narrow_start, code.least) = (NARROW_START, true, 1);
            }
            Symbology::Codabar => {
                code.with_gaps(CODA.iter().map(|&bits| bits.into()), 7);
                (code.starts, code.data) = (16..20, 0..16);
                code.stops = CODA[16..].iter().map(|&v| elements(v.into(), 7)).collect();
            }
            Symbology::Msi => {
                // Digits of four bits, a wide bar for 1 and a wide space for 0, and from 10
                // on the start bit with a digit.
                let digit = |v: u16| {
                    (0..5)
                        .map(|i| if (v | 16) >> i & 1 == 1 { 0b10 } else { 0b01 } << (2 * i))
                        .sum()
                };
                let patterns = [8, 10].map(|count| (0..10).map(move |v| elements(digit(v), count)));
                code.patterns = patterns.into_iter().flatten().collect();
                (code.starts, code.data) = (10..20, 0..10);
                code.stops = vec![elements(0b010, 3)];
                // One ratio finds the starts of all: the fit of the whole symbol moves it.
                (code.ratios, code.shared) = (&[2.3], 2);
            }
            Symbology::Industrial25 => {
                code.patterns = two_of_five_bars().collect();
                code.patterns.push(elements(0b10_10_00, 6));
                (code.starts, code.data, code.least) = (10..11, 0..10, 5);
                code.stops = vec![elements(0b1_00_01, 5)];
            }
            Symbology::Iata25 | Symbology::Datalogic25 => {
                // From 10 on the start pattern with a digit.
                code.patterns = match symbology {
                    Symbology::Iata25 => two_of_five_bars().collect(),
                    _ => two_of_five().collect(),
                };
                code.with_starts(&[NARROW; NARROW_START], true);
                // Print other than these codes looks like shorter ones.
                (code.least, code.stops) = (4, vec![elements(0b100, 3)]);
            }
            Symbology::Matrix25 => {
                code.patterns = two_of_five().collect();
                code.with_starts(&modules(&[4, 1, 1, 1, 1, 1]), false);
                code.stops = vec![modules(&[4, 1, 1, 1, 1])];
            }
            Symbology::Pharmacode => {
                // From 2 on three bars as a start.
                code.patterns = (0..2).map(|v| pharmacode_bars(v, 1)).collect();
                code.patterns.extend((0..8).map(|v| pharmacode_bars(v, 3)));
                (code.starts, code.data, code.ratios) = (2..10, 0..2, &[0.]);
                code.stops = vec![modules(&[1]), modules(&[3])];
            }
            Symbology::Code11 => {
                // The start is the last.
                let characters = code11::PATTERNS.iter().chain([&code11::START_STOP]);
                code.with_gaps(characters.map(|&bits| bits.into()), 5);
                (code.starts, code.data, code.least) = (11..12, 0..11, 4);
                code.stops = vec![elements(code11::START_STOP.into(), 5)];
            }
            Symbology::Telepen => code.with_words(),
        }
        code
    }

    /// Characters of `count` elements, each with the narrow gap to the next one.
    fn with_gaps(&mut self, characters: impl Iterator<Item = u16>, count: usize) {
        let character = |bits| elements(bits << 1, count + 1);
        self.patterns = characters.map(character).collect();
        self.gaps = true;
    }

    /// The codewords of Telepen, and from 128 on its start patterns.
    fn with_words(&mut self) {
        let words = (0..128).map(|value| modules(&telepen::widths(value)));
        let starts = telepen::STARTS.iter();
        self.patterns = words.chain(starts.clone().map(|s| modules(s))).collect();
        (self.starts, self.data) = (128..131, 0..128);
        let stop =
            |start: &[u8; 12]| modules(&start[1..].iter().rev().copied().collect::<Vec<_>>());
        self.stops = starts.map(stop).collect();
        (self.ratios, self.least) = (&[0.], 3);
        // So long a start pattern is rarely found but where it is.
        self.tried = 3;
        (self.shared, self.narrow_start) = (NARROW_START, true);
    }

    /// Add the ten digits so far with `start` before them as start patterns, which is
    /// `narrow` or not.
    fn with_starts(&mut self, start: &[Element], narrow: bool) {
        for digit in 0..10 {
            let digit = [start, &self.patterns[digit]].concat();
            self.patterns.push(digit);
        }
        (self.starts, self.data) = (10..20, 0..10);
        (self.shared, self.narrow_start) = (start.len(), narrow);
    }

    /// The edges of the character after another as modules after its start, each with its
    /// share of all characters, as far as blur reaches back.
    fn next(&self, ratio: f32) -> Vec<(f32, f32)> {
        const REACH: f32 = 5.;
        let data = &self.patterns[self.data.clone()];
        let share = 1. / usize_f32(data.len());
        let mut edges: Vec<(f32, f32)> = Vec::new();
        for pattern in data {
            let (mut at, mut sign) = (0., share);
            for e in pattern {
                match edges.iter_mut().find(|edge| (edge.0 - at).abs() < 0.01) {
                    Some(edge) => edge.1 += sign,
                    None => edges.push((at, sign)),
                }
                at += e.narrow + e.wide * ratio;
                sign = -sign;
                if at > REACH {
                    break;
                }
            }
        }
        edges
    }

    fn bank(&self, ratio: f32, sigma: f32) -> Bank {
        let quiet = usize_f32(QUIET);
        let lead = quiet + spread(&self.patterns[self.starts.start], ratio, sigma);
        let narrowest = |values: &Range<usize>| {
            let widths = self.patterns[values.clone()]
                .iter()
                .map(|p| width(p, ratio));
            widths.fold(f32::INFINITY, f32::min)
        };
        let length = narrowest(&self.data) + 1.;
        let next = self.next(ratio);
        let start = |p: &Pattern| {
            let length = quiet + narrowest(&self.starts) + 0.5;
            Template::new(p, ratio, sigma, lead, length, &next)
        };
        Bank {
            ratio,
            sigma,
            lead,
            shared: (self.shared > 0).then(|| {
                let elements = &self.patterns[self.starts.start][..self.shared];
                let length = quiet + width(elements, ratio) + 0.7;
                Template::new(elements, ratio, sigma, lead, length, &[(0., 1.)])
            }),
            starts: self.patterns[self.starts.clone()]
                .iter()
                .map(start)
                .collect(),
            data: self.patterns[self.data.clone()]
                .iter()
                .map(|p| Template::new(p, ratio, sigma, 0.5, length, &next))
                .collect(),
            apart: self.patterns[self.data.clone()]
                .iter()
                .filter(|_| self.gaps)
                .map(|p| Template::new(p, ratio, sigma, 0.5, length, &[]))
                .collect(),
            stops: self
                .stops
                .iter()
                .map(|p| {
                    let length = 0.5 + width(p, ratio) + quiet;
                    Template::new(p, ratio, sigma, 0.5, length, &[])
                })
                .collect(),
        }
    }
}

/// How many modules before the first bar of `pattern` its blurred edge is steepest.
fn spread(pattern: &[Element], ratio: f32, sigma: f32) -> f32 {
    let steepness = |before: f32| {
        let (mut end, mut sign, mut sum) = (0., 1., 0.);
        for e in pattern {
            sum += sign * bell((end + before) / sigma);
            end += e.narrow + e.wide * ratio;
            sign = -sign;
        }
        sum
    };
    let places = (0..=30).map(|i| usize_f32(i) * 0.05);
    let steepest = places
        .map(|at| (steepness(at), at))
        .fold((0., 0.), |a: (f32, f32), b| if b.0 > a.0 { b } else { a });
    steepest.1
}

/// Samples of the next character that a character's blur reaches.
const TAIL: usize = 8;

/// The darkness of a blurred pattern.
struct Template {
    width: f32,
    /// Without its mean and scaled to length 1.
    shape: Vec<f32>,
    /// Change of the shape with the module at a sample.
    slope: Vec<f32>,
    /// The length of the shape before.
    norm: f32,
    /// Darkness that the pattern adds from half a module before its end on.
    tail: [f32; TAIL],
}

impl Template {
    /// `length` modules from `before` modules before the pattern on; `next` holds the edges
    /// that follow it, as modules after its end and their share.
    fn new(
        pattern: &[Element],
        ratio: f32,
        sigma: f32,
        before: f32,
        length: f32,
        next: &[(f32, f32)],
    ) -> Self {
        let n = f32_usize((length * usize_f32(SUB)).round());
        let mut end = 0.;
        let mut sign = 1.;
        let mut edges = Vec::new();
        for e in pattern {
            edges.push((end, sign));
            end += e.narrow + e.wide * ratio;
            sign = -sign;
        }
        // Patterns followed by another end in a space.
        if sign < 0. {
            edges.push((end, sign));
        }
        let own = edges.len();
        edges.extend(next.iter().map(|&(at, share)| (end + at, share)));
        let sum = |edges: &[(f32, f32)], at: f32, of: &dyn Fn(f32) -> f32| -> f32 {
            edges
                .iter()
                .map(|&(e, sign)| sign * of((at - e) / sigma))
                .sum()
        };
        let place = |i: usize| (usize_f32(i) + 0.5) / usize_f32(SUB);
        let mut shape: Vec<f32> = (0..n)
            .map(|i| sum(&edges, place(i) - before, &phi))
            .collect();
        let slope = |i| sum(&edges, place(i) - before, &|z| bell(z) / sigma);
        let mut slope: Vec<f32> = (0..n).map(slope).collect();
        let norm = centre(&mut shape).sqrt().max(1e-6);
        centre(&mut slope);
        shape.iter_mut().chain(&mut slope).for_each(|v| *v /= norm);
        Self {
            width: end,
            shape,
            slope,
            norm,
            tail: from_fn(|i| sum(&edges[..own], end + place(i) - 0.5, &phi)),
        }
    }
}

/// Take the mean out of `row` and return the energy left.
fn centre(row: &mut [f32]) -> f32 {
    let mean = row.iter().sum::<f32>() / usize_f32(row.len());
    for v in row.iter_mut() {
        *v -= mean;
    }
    dot(row, row)
}

/// Cost and index of the template that fits `seen`, centred and of energy `energy`, best.
fn best(templates: &[Template], seen: &[f32], energy: f32) -> (f32, usize) {
    let mut best = (0., 0);
    for (i, t) in templates.iter().enumerate() {
        let product = dot(&t.shape, seen);
        if product > best.0 {
            best = (product, i);
        }
    }
    (1. - best.0 * best.0 / energy, best.1)
}

/// The darkness of a row, and averaged over two, four … samples.
struct Row(Vec<Vec<f32>>);

impl Row {
    fn new(dark: Vec<f32>) -> Self {
        let mut levels = vec![dark];
        while levels.len() < 6 && levels[levels.len() - 1].len() >= 32 {
            let (pairs, _) = levels[levels.len() - 1].as_chunks();
            levels.push(pairs.iter().map(|&[a, b]| f32::midpoint(a, b)).collect());
        }
        Self(levels)
    }
    /// The level for samples of modules `pitch` samples wide, about as blurred as the
    /// sharpest templates even where the symbol is not.
    fn level(&self, pitch: f32) -> usize {
        let mut step = pitch / usize_f32(SUB);
        let mut level = 0;
        while step >= 1.3 && level + 1 < self.0.len() {
            step /= 2.;
            level += 1;
        }
        level
    }
    fn at(&self, level: usize, x: f32) -> f32 {
        interpolate(&self.0[level], (x + 0.5) / usize_f32(1 << level) - 0.5)
    }
    /// Add to `out` the darkness in the middle of each of `n` steps from `from` on.
    fn sample(&self, level: usize, from: f32, step: f32, n: usize, out: &mut Vec<f32>) {
        let scale = 1. / usize_f32(1 << level);
        let place = |i| (from + (usize_f32(i) + 0.5) * step + 0.5) * scale - 0.5;
        sample(&self.0[level], n, place, out);
    }
    fn len(&self) -> usize {
        self.0[0].len()
    }
}

/// A row in one direction, with its box ends.
struct Side {
    row: Row,
    /// The row with the dark ground around a label.
    ground: Row,
    inner: [f32; 2],
    /// Module widths tried.
    widths: [f32; 2],
    reversed: bool,
    /// Where [`NARROW_START`] elements begin that a symbol may start with, and their module
    /// widths, once a symbology asked for them.
    narrow: OnceCell<Vec<(f32, f32)>>,
}

/// The first of `symbologies` that reads in `profile`, gray levels of a row across the
/// bars whose box ends lie at samples `inner` and whose samples are `px_per_sample`
/// pixels apart. A module is as many samples wide as `widths` says.
pub fn read(
    symbologies: impl IntoIterator<Item = Symbology>,
    profile: &[f32],
    inner: [f32; 2],
    px_per_sample: f32,
    widths: [f32; 2],
) -> Option<Found> {
    let last = usize_f32(profile.len().checked_sub(2)? + 1);
    let mut sorted = profile[f32_usize(inner[0])..=f32_usize(inner[1])].to_vec();
    sorted.sort_unstable_by(f32::total_cmp);
    let contrast = sorted[sorted.len() * 19 / 20] - sorted[sorted.len() / 20];
    if contrast < MIN_CONTRAST {
        return None;
    }
    let mut forward: Vec<f32> = profile.iter().map(|v| 255. - v).collect();
    let reversed = |row: &[f32]| Row::new(row.iter().rev().copied().collect());
    let grounds = [Row::new(forward.clone()), reversed(&forward)];
    on_paper(&mut forward, inner);
    let backward = reversed(&forward);
    let [ground, ground_backward] = grounds;
    let widths = [
        widths[0].max(PITCH[0] / px_per_sample),
        widths[1].min(PITCH[1] / px_per_sample),
    ];
    let sides = [
        Side {
            row: Row::new(forward),
            ground,
            inner,
            widths,
            reversed: false,
            narrow: OnceCell::new(),
        },
        Side {
            row: backward,
            ground: ground_backward,
            inner: [last - inner[1], last - inner[0]],
            widths,
            reversed: true,
            narrow: OnceCell::new(),
        },
    ];
    let symbologies = symbologies.into_iter();
    surest(symbologies.filter_map(|s| read_one(s, &sides, 0.05 * contrast)))
}

fn read_one(symbology: Symbology, sides: &[Side; 2], faint: f32) -> Option<Found> {
    let code = Code::of(symbology);
    let mut paths = Vec::new();
    for side in sides {
        let mut follower = Follower {
            code,
            row: &side.row,
            faint: faint * faint,
            level: 0,
            seen: Vec::new(),
            shared: Vec::new(),
        };
        let mut found = Vec::new();
        for start in follower.starts(side) {
            follower.follow(start, &mut found);
        }
        paths.extend(found.into_iter().map(|path| (side, path)));
    }
    paths.sort_by(|a, b| a.1.cost.total_cmp(&b.1.cost));
    let mut tried: Vec<(bool, &Path)> = Vec::new();
    let mut found: Option<Found> = None;
    let mut failed = None;
    for (side, path) in &paths {
        if tried
            .iter()
            .any(|&(reversed, other)| reversed == side.reversed && path.like(other))
        {
            continue;
        }
        if tried.len() == KEPT {
            break;
        }
        tried.push((side.reversed, path));
        if path.cost > SHORT
            && decode(symbology, &path.values, path.stop).is_some_and(|r| short(symbology, &r))
        {
            continue;
        }
        let whole = Whole::new(code, side, path);
        let Some(new) = whole.and_then(|w| w.read(symbology, &mut failed)) else {
            continue;
        };
        if found.as_ref().is_none_or(|f| new.read.error < f.read.error) {
            found = Some(new);
        }
    }
    // The characters that fit far better are the printed ones, though their checks fail.
    let residual = failed.as_ref().map_or(f32::INFINITY, Failed::residual);
    match found {
        Some(found) => (residual > 0.4 * found.read.error).then_some(found),
        None => failed.filter(|_| repairable(symbology))?.repair(symbology),
    }
}

/// Whether the checks may stand for a covered character, so that nothing checks the others any
/// more. A thin line over a character of Telepen makes a different one that reads as clearly.
fn repairable(symbology: Symbology) -> bool {
    matches!(symbology, Symbology::Code128 | Symbology::Code93)
}

/// Whether a read without a check has so few characters that other print looks like it. The
/// limit is higher where the start and stop patterns are short. Any even stripes look like
/// MSI Plessey of only fives, however many.
fn short(symbology: Symbology, read: &Read) -> bool {
    let least = match symbology {
        Symbology::Itf | Symbology::Iata25 | Symbology::Datalogic25 => 6,
        // With one or two check digits.
        Symbology::Code11 => 5,
        _ => 4,
    };
    let stripes = symbology == Symbology::Msi && read.text.bytes().all(|digit| digit == b'5');
    !symbology.has_check() && (read.text.len() < least || stripes)
}

/// The read of `values` from the start on and of a stop pattern, if they pass the checks.
fn decode(symbology: Symbology, values: &[usize], stop: usize) -> Option<Read> {
    let characters = |alphabet: &[u8]| -> String {
        values[1..]
            .iter()
            .map(|&v| char::from(alphabet[v]))
            .collect()
    };
    // The first value holds the start pattern too.
    let digits = || values.iter().map(|v| (v % 10).to_string()).collect();
    let (format, text) = match symbology {
        Symbology::Code128 => {
            let (check, values) = values.split_last()?;
            let weighted = values.iter().enumerate().map(|(i, v)| i.max(1) * v);
            return (weighted.sum::<usize>() % 103 == *check)
                .then(|| crate::multiformat::linear::code128_read(values, 0.))?;
        }
        Symbology::Code93 => {
            let data = &values[1..];
            if !crate::multiformat::linear::code93_checks(data) {
                return None;
            }
            let text = crate::multiformat::linear::code93_text(&data[..data.len() - 2])?;
            if text.is_empty() {
                return None;
            }
            (Format::Code93, text)
        }
        Symbology::Code39 => (
            Format::Code39,
            characters(crate::multiformat::linear::C39_ALPHABET),
        ),
        Symbology::Codabar => (
            Format::Codabar,
            characters(crate::multiformat::linear::CODA_ALPHABET),
        ),
        Symbology::Itf => {
            let pairs = values.iter().map(|v| format!("{:02}", v % 100));
            (Format::Itf, pairs.collect())
        }
        Symbology::Msi => (Format::MsiPlessey, digits()),
        Symbology::Industrial25 => (Format::Industrial25, characters(b"0123456789")),
        Symbology::Iata25 => (Format::Iata25, digits()),
        Symbology::Matrix25 => (Format::Matrix25, digits()),
        Symbology::Datalogic25 => (Format::Datalogic25, digits()),
        Symbology::Pharmacode => {
            let code = Code::of(symbology);
            let characters = values.iter().map(|&v| &code.patterns[v]);
            let elements = characters.chain([&code.stops[stop]]).flatten();
            let bars: Vec<bool> = elements.step_by(2).map(|e| e.narrow > 2.).collect();
            (
                Format::Pharmacode,
                crate::multiformat::pharmacode::value(&bars)?.to_string(),
            )
        }
        Symbology::Code11 => (Format::Code11, code11::text(&values[1..])?),
        Symbology::Telepen => {
            let words = values[1..].iter().map(|&v| u8::try_from(v).ok());
            let words: Vec<u8> = words.collect::<Option<_>>()?;
            if values[0] != 128 + stop {
                return None;
            }
            let (text, syntax) = telepen::text(&words, stop)?;
            return Some(Read {
                syntax,
                ..Read::new(Format::Telepen, text, [0; 2], 0.)
            });
        }
    };
    Some(Read {
        codabar_start_stop: (symbology == Symbology::Codabar)
            .then(|| crate::multiformat::linear::CODA_START_STOP[(values[0] - 16) * 4 + stop]),
        ..Read::new(format, text, [0; 2], 0.)
    })
}

/// A start pattern: where it begins, its module width and its templates' bank.
#[derive(Clone, Copy)]
struct Start {
    cost: f32,
    left: f32,
    pitch: f32,
    bank: usize,
}

/// A symbol followed from its start to a stop pattern.
struct Path {
    /// Mean of its characters and the stop pattern.
    cost: f32,
    values: Vec<usize>,
    stop: usize,
    /// Where its characters and its stop pattern begin and where that ends, in samples.
    places: Vec<f32>,
    ratio: f32,
    sigma: f32,
    /// Modules that the gaps between its characters are wider than a narrow space.
    gap: f32,
}

impl Path {
    fn ends(&self) -> [f32; 2] {
        [self.places[0], self.places[self.places.len() - 1]]
    }
    /// Whether `other` has as many characters in the same place.
    fn like(&self, other: &Self) -> bool {
        let (ends, others) = (self.ends(), other.ends());
        let near = (ends[1] - ends[0]) / usize_f32(4 * self.places.len());
        self.values.len() == other.values.len()
            && (0..2).all(|i| (ends[i] - others[i]).abs() < near)
    }
}

/// A character's darkness beyond its end.
struct Tail {
    shape: &'static [f32; TAIL],
    gain: f32,
}

/// The template that fits best, and the place that it gives.
struct Fit {
    cost: f32,
    value: usize,
    place: Place,
}

/// Follows symbols along a row.
struct Follower<'a> {
    code: &'static Code,
    row: &'a Row,
    /// Least mean energy of a sample.
    faint: f32,
    level: usize,
    /// The samples compared last.
    seen: Vec<f32>,
    /// Those that the start patterns of all ratios share.
    shared: Vec<f32>,
}

impl Follower<'_> {
    /// Look at `n` samples from `from` on.
    fn sample(&mut self, from: f32, pitch: f32, n: usize) {
        self.seen.clear();
        self.row
            .sample(self.level, from, pitch / usize_f32(SUB), n, &mut self.seen);
    }

    /// Centre the samples and return their energy unless they are all alike.
    fn energy(&mut self) -> Option<f32> {
        let energy = centre(&mut self.seen);
        (energy >= self.faint * usize_f32(self.seen.len())).then_some(energy)
    }

    /// Look at `n` samples from `from` on, without what the character before adds, and
    /// return their energy.
    fn look(&mut self, from: f32, pitch: f32, n: usize, before: Option<&Tail>) -> Option<f32> {
        self.sample(from, pitch, n);
        if let Some(tail) = before {
            for (seen, dark) in self.seen.iter_mut().zip(tail.shape) {
                *seen -= tail.gain * dark;
            }
        }
        self.energy()
    }

    /// Edges from light to dark where a symbol may start in a box from `inner[0]` to
    /// `inner[1]`, and how many samples before them are light: the strongest in the first
    /// fifth of the box, whatever is before them, and those further on after the longest
    /// light gaps, as beside other print.
    fn edges(&self, level: usize, inner: [f32; 2]) -> Vec<(f32, f32)> {
        const MOST: usize = 12;
        const FURTHER: usize = 4;
        let row = &self.row.0[level];
        let scale = usize_f32(1 << level);
        let last = row.len().saturating_sub(2);
        let index = |share: f32| f32_usize((inner[0] + share * (inner[1] - inner[0])) / scale) + 2;
        let rise = |i: usize| {
            if i < last {
                row[i + 1] - row[i - 1]
            } else {
                0.
            }
        };
        let mut edges: Vec<(f32, usize, f32)> = (2..last.min(index(0.8)))
            .filter_map(|i| {
                let [a, b, c] = [rise(i - 1), rise(i), rise(i + 1)];
                let bend = a - 2. * b + c;
                (b * b > self.faint && b > 0. && b >= a && b > c).then(|| {
                    let shift = (0.5 * (a - c) / bend).clamp(-0.5, 0.5);
                    (b, i, (usize_f32(i) + shift + 0.5) * scale - 0.5)
                })
            })
            .collect();
        let near = edges.partition_point(|e| e.1 < index(0.2));
        let mut gaps: Vec<(f32, f32)> = edges
            .drain(near..)
            .map(|(_, i, at)| {
                // Back over the foot of the edge, and on where it stays as light.
                let foot = (1..=i).rev().find(|&i| row[i - 1] >= row[i]).unwrap_or(0);
                let dark = row[foot] + 3. * self.faint.sqrt();
                let light = row[..foot].iter().rev().take_while(|&&v| v < dark);
                (at, usize_f32(light.count()) * scale)
            })
            .collect();
        gaps.sort_by(|a, b| b.1.total_cmp(&a.1));
        gaps.truncate(FURTHER);
        edges.sort_by(|a, b| b.0.total_cmp(&a.0));
        edges.truncate(MOST);
        let near = edges.into_iter().map(|e| (e.2, f32::INFINITY));
        near.chain(gaps).collect()
    }

    /// The best start patterns of the box.
    fn starts(&mut self, side: &Side) -> Vec<Start> {
        /// Module widths tried around that of the shared elements.
        const NEAR: [f32; 3] = [0.95, 1., 1.05];
        let code = self.code;
        let mut found = Vec::new();
        if code.shared == 0 {
            let narrowest = width(&code.patterns[code.starts.start], code.ratios[0]);
            self.places(side, narrowest, |follower, left, pitch| {
                follower.compare_starts(left, pitch, &mut found);
            });
        } else {
            let own;
            let places = if code.narrow_start {
                side.narrow.get_or_init(|| self.shared_places(side))
            } else {
                own = self.shared_places(side);
                &own
            };
            for &(left, pitch) in places {
                for share in NEAR {
                    let pitch = pitch * share;
                    self.level = self.row.level(pitch);
                    self.compare_starts(left, pitch, &mut found);
                }
            }
        }
        found.retain(|start| start.cost < START);
        apart(found, code.tried)
    }

    /// Call `look` with every edge where a symbol may start and every module width that a
    /// pattern of `modules` modules can have in the box.
    fn places(&mut self, side: &Side, modules: f32, mut look: impl FnMut(&mut Self, f32, f32)) {
        let ([mut pitch, widest], inner) = (side.widths, side.inner);
        let widest = widest.min(0.8 * (inner[1] - inner[0]) / modules);
        let mut edges = vec![None; self.row.0.len()];
        while pitch < widest {
            self.level = self.row.level(pitch);
            let lefts = edges[self.level].get_or_insert_with(|| self.edges(self.level, inner));
            for &(left, light) in &*lefts {
                if light >= CLEAR * pitch {
                    look(self, left, pitch);
                }
            }
            pitch *= PITCH_RATIO;
        }
    }

    /// Where the elements that all start patterns share begin, and their module widths.
    fn shared_places(&mut self, side: &Side) -> Vec<(f32, f32)> {
        let mut found = Vec::new();
        self.places(side, NARROW_MODULES, |follower, left, pitch| {
            found.extend(follower.shared_start(left, pitch));
        });
        let kept = apart(found, SHARED_KEPT).into_iter();
        kept.filter_map(|start| self.shared_place(start)).collect()
    }

    /// The first edge and module width of the shared elements of `start` by least squares.
    fn shared_place(&mut self, start: Start) -> Option<(f32, f32)> {
        self.level = self.row.level(start.pitch);
        let bank = &self.code.banks[start.bank];
        let shared = std::slice::from_ref(bank.shared.as_ref()?);
        let before = bank.lead - usize_f32(QUIET);
        let place = Place::new(&Start {
            left: start.left + before * start.pitch,
            ..start
        });
        let place = self.fit(shared, bank.lead, &place, None, &[0.])?.place;
        Some((place.at - before * place.pitch, place.pitch))
    }

    /// The elements that all start patterns share at one place.
    fn shared_start(&mut self, left: f32, pitch: f32) -> Option<Start> {
        let shared = |bank: &'static Bank| bank.shared.as_ref();
        let banks = &self.code.banks[..SIGMAS.len()];
        let n = shared(&banks[0])?.shape.len();
        let energy = self.look(left - usize_f32(QUIET) * pitch, pitch, n, None)?;
        let costs = banks
            .iter()
            .filter_map(shared)
            .map(|t| best(std::slice::from_ref(t), &self.seen, energy).0);
        let (bank, cost) = costs.enumerate().min_by(|a, b| a.1.total_cmp(&b.1))?;
        (cost < SHARED).then_some(Start {
            cost,
            left,
            pitch,
            bank,
        })
    }

    /// Compare every start pattern at one place.
    fn compare_starts(&mut self, left: f32, pitch: f32, found: &mut Vec<Start>) {
        let code = self.code;
        let length = |bank: &Bank| bank.starts[0].shape.len();
        // Those of the widest ratio, listed last, take in the samples of the others.
        let longest = code.banks.last().map_or(0, length);
        self.sample(left - usize_f32(QUIET) * pitch, pitch, longest);
        std::mem::swap(&mut self.seen, &mut self.shared);
        for (r, banks) in code.banks.chunks(SIGMAS.len()).enumerate() {
            self.seen.clear();
            self.seen.extend(&self.shared[..length(&banks[0])]);
            let Some(energy) = self.energy() else {
                continue;
            };
            // The middle blur first: the others are no better where that is far off.
            for b in [1, 0, 2] {
                let (cost, _) = best(&banks[b].starts, &self.seen, energy);
                if cost < NEAR_START {
                    let bank = r * SIGMAS.len() + b;
                    found.push(Start {
                        cost,
                        left: left + (banks[b].lead - usize_f32(QUIET)) * pitch,
                        pitch,
                        bank,
                    });
                } else if b == 1 {
                    break;
                }
            }
        }
    }

    /// Fit the best of `templates`, which begin `lead` modules before their pattern, near
    /// `from`, with its module width changed by each of `turns` until one fits closely.
    fn fit(
        &mut self,
        templates: &'static [Template],
        lead: f32,
        from: &Place,
        before: Option<&Tail>,
        turns: &[f32],
    ) -> Option<Fit> {
        let n = templates[0].shape.len();
        let mut chosen: Option<Fit> = None;
        for &turn in turns {
            if chosen.as_ref().is_some_and(|c| c.cost < CLOSE) {
                break;
            }
            let mut moved = [0., turn];
            let mut place = from.clone();
            place.pitch *= 1. + turn;
            let mut found: Option<Fit> = None;
            for _ in 0..2 {
                let energy = self.look(place.at - lead * place.pitch, place.pitch, n, before)?;
                let (cost, value) = best(templates, &self.seen, energy);
                if found.as_ref().is_some_and(|f| cost > f.cost) {
                    break;
                }
                let step = from.correct(
                    &mut place,
                    &mut moved,
                    &templates[value],
                    &self.seen,
                    cost,
                    lead,
                );
                found = Some(Fit {
                    cost,
                    value,
                    place: place.clone(),
                });
                let settled =
                    step[0].abs() < 0.1 && (step[1] * templates[value].width).abs() < 0.15;
                if settled || chosen.as_ref().is_some_and(|c| cost > c.cost) {
                    break;
                }
            }
            if let Some(f) = found
                && chosen.as_ref().is_none_or(|c| f.cost < c.cost)
            {
                chosen = Some(f);
            }
        }
        chosen
    }

    /// Follow the characters from a start and collect the symbols that a stop pattern ends. If
    /// there is none, the gaps between the characters may be wide.
    fn follow(&mut self, start: Start, found: &mut Vec<Path>) {
        let before = found.len();
        self.follow_with(false, start, found);
        if self.code.gaps && found.len() == before {
            self.follow_with(true, start, found);
        }
    }

    fn follow_with(&mut self, wide_gaps: bool, start: Start, found: &mut Vec<Path>) {
        const TURNS: [f32; 5] = [0., 0.035, -0.035, 0.07, -0.07];
        let code = self.code;
        let mean = MEAN[usize::from(code.data.len() >= MANY)];
        self.level = self.row.level(start.pitch);
        // The banks of the start's ratio, and the one whose blur fits best so far.
        let banks = &code.banks[start.bank / SIGMAS.len() * SIGMAS.len()..][..SIGMAS.len()];
        let mut blur = start.bank % SIGMAS.len();
        let mut costs = [0.; SIGMAS.len()];
        let mut values = Vec::new();
        let mut places = Vec::new();
        let mut place = Place::new(&start);
        let mut before: Option<Tail> = None;
        let mut total = 0.;
        let mut bad = false;
        let mut gap = 0.;
        while values.len() <= MAX_VALUES {
            let first = values.is_empty();
            let templates = |blur: usize| {
                if first {
                    &banks[blur].starts
                } else if wide_gaps {
                    &banks[blur].apart
                } else {
                    &banks[blur].data
                }
            };
            let lead = |blur: usize| if first { banks[blur].lead } else { 0.5 };
            let poor = first || total > POOR * usize_f32(values.len());
            let turns = &TURNS[..if poor { 1 } else { TURNS.len() }];
            let Some(fit) = self.fit(templates(blur), lead(blur), &place, before.as_ref(), turns)
            else {
                return;
            };
            if wide_gaps && !first {
                // The mean of those so far.
                gap += (fit.place.at - place.at) / fit.place.pitch / usize_f32(values.len());
                gap = gap.clamp(GAPS[0], GAPS[1]);
            }
            place = fit.place;
            let n = templates(blur)[fit.value].shape.len();
            let clear = fit.cost < 0.3;
            before = clear
                .then(|| {
                    let mut gains = [0.; SIGMAS.len()];
                    let mut energy = 0.;
                    for bank in 0..SIGMAS.len() {
                        if first || bank == 0 {
                            let from = place.at - lead(bank) * place.pitch;
                            energy = self.look(from, place.pitch, n, before.as_ref())?;
                        }
                        let t = &templates(bank)[fit.value];
                        let product = dot(&t.shape, &self.seen);
                        costs[bank] += 1. - product * product / energy;
                        gains[bank] = product / t.norm;
                    }
                    let least = |a: &usize, b: &usize| costs[*a].total_cmp(&costs[*b]);
                    blur = (0..SIGMAS.len()).min_by(least).unwrap_or(blur);
                    Some(Tail {
                        shape: &templates(blur)[fit.value].tail,
                        gain: gains[blur],
                    })
                })
                .flatten();
            if first {
                places.push(place.at);
            }
            let range = if first { &code.starts } else { &code.data };
            values.push(range.start + fit.value);
            total += fit.cost;
            let count = usize_f32(values.len());
            if (bad && fit.cost > BAD) || (values.len() >= 3 && total > mean * count) {
                return;
            }
            bad = fit.cost > BAD;
            let width = templates(blur)[fit.value].width;
            if wide_gaps && first {
                gap = self.gap(place.at + width * place.pitch, place.pitch);
                if gap < GAPS[0] {
                    return;
                }
            }
            place.advance(width + gap);
            places.push(place.at);
            if place.at > usize_f32(self.row.len()) + place.pitch {
                return;
            }
            if values.len() < code.least {
                continue;
            }
            for (stop, end) in self.stops(&banks[blur].stops, &place, before.as_ref()) {
                let places = places[..places.len() - 1].iter().copied();
                found.push(Path {
                    cost: (total + stop.cost) / (count + 1.),
                    values: values.clone(),
                    stop: stop.value,
                    places: places.chain([stop.place.at, end]).collect(),
                    ratio: banks[blur].ratio,
                    sigma: banks[blur].sigma,
                    gap,
                });
            }
        }
    }

    /// Modules from sample `from` on to the edge of the next bar: the first place where it gets
    /// darker by a good share of what it does most.
    fn gap(&self, from: f32, pitch: f32) -> f32 {
        /// Half modules looked at, and the share.
        const STEPS: usize = 11;
        const SHARE: f32 = 0.3;
        let dark = |i: usize| {
            let place = from + (usize_f32(i) - 1.) * 0.5 * pitch;
            self.row.at(self.level, place)
        };
        let rises: [f32; STEPS + 1] = from_fn(|i| dark(i + 1) - dark(i));
        let least = SHARE * rises.iter().copied().fold(0., f32::max);
        let edge = |i: &usize| rises[*i] >= least && rises[*i] >= rises[i + 1];
        let first = (0..STEPS).find(edge);
        first.map_or(0., |i| (usize_f32(i) - 0.5) * 0.5)
    }

    /// The best of the stop patterns `all` of each width that fits at `place`, and where it
    /// ends.
    fn stops(
        &mut self,
        all: &'static [Template],
        place: &Place,
        before: Option<&Tail>,
    ) -> Vec<(Fit, f32)> {
        const TURNS: [f32; 3] = [0., 0.04, -0.04];
        let mut found = Vec::new();
        let mut first = 0;
        for stops in all.chunk_by(|a, b| a.shape.len() == b.shape.len()) {
            if let Some(mut stop) = self.fit(stops, 0.5, place, before, &TURNS)
                && stop.cost < STOP
            {
                let end = stop.place.at + stops[stop.value].width * stop.place.pitch;
                stop.value += first;
                found.push((stop, end));
            }
            first += stops.len();
        }
        found
    }
}

/// The best `count` starts that differ in place or module width. Wide ones count for more: a
/// single edge of the print looks like a blurred start of narrow modules.
fn apart(mut found: Vec<Start>, count: usize) -> Vec<Start> {
    found.sort_by(|a, b| (a.cost / a.pitch).total_cmp(&(b.cost / b.pitch)));
    let mut kept: Vec<Start> = Vec::new();
    for s in found {
        let like = |k: &Start| {
            (k.left - s.left).abs() < 0.5 * s.pitch && (k.pitch / s.pitch).ln().abs() < 0.1
        };
        if !kept.iter().any(like) {
            kept.push(s);
            if kept.len() == count {
                break;
            }
        }
    }
    kept
}

/// Where a character begins and how wide its modules are, in samples, and by what share
/// that width grows with each character: a Kalman filter's state.
#[derive(Clone)]
struct Place {
    at: f32,
    pitch: f32,
    drift: f32,
    /// Covariance of the three, the place in modules and the module width as a share.
    errors: [[f32; 3]; 3],
}

impl Place {
    fn new(start: &Start) -> Self {
        Self {
            at: start.left,
            pitch: start.pitch,
            drift: 0.,
            errors: [[0.1, 0., 0.], [0., 0.0012, 0.], [0., 0., 0.0003]],
        }
    }

    /// Correct `place`, by now `moved` from here by modules and by a share of the module
    /// width, by how the samples `seen` there differ from `template`, which fits them at
    /// `cost`. Returns the step made.
    fn correct(
        &self,
        place: &mut Self,
        moved: &mut [f32; 2],
        template: &Template,
        seen: &[f32],
        cost: f32,
        lead: f32,
    ) -> [f32; 2] {
        /// Least noise of a sample as a share of the template's energy.
        const NOISE: f32 = 0.03;
        // Place and module width by least squares from these samples alone.
        let gain = dot(&template.shape, seen).max(1e-3);
        let mut squares = [0.; 3];
        let mut right = [0.; 2];
        for (i, ((shape, slope), seen)) in template
            .shape
            .iter()
            .zip(&template.slope)
            .zip(seen)
            .enumerate()
        {
            let module = (usize_f32(i) + 0.5) / usize_f32(SUB) - lead;
            let rest = seen / gain - shape;
            let row = [-slope, -slope * module];
            squares[0] += row[0] * row[0];
            squares[1] += row[0] * row[1];
            squares[2] += row[1] * row[1];
            right[0] += row[0] * rest;
            right[1] += row[1] * rest;
        }
        let noise = (cost / (1. - cost).max(0.1)).max(NOISE) / usize_f32(seen.len());
        let alone = inverse(squares.map(|v| v / noise), 1e-6);
        let right = right.map(|v| v / noise);
        let measured: [f32; 2] =
            from_fn(|r| moved[r] + alone[r][0] * right[0] + alone[r][1] * right[1]);
        // And with what was expected.
        let old = &self.errors;
        let sum = [
            old[0][0] + alone[0][0],
            old[0][1] + alone[0][1],
            old[1][1] + alone[1][1],
        ];
        let sum = inverse(sum, 1e-12);
        let gains: [[f32; 2]; 3] = old.map(|e| from_fn(|c| e[0] * sum[0][c] + e[1] * sum[1][c]));
        let by = gains.map(|g| g[0] * measured[0] + g[1] * measured[1]);
        let step = [
            (by[0] - moved[0]).clamp(-1., 1.),
            (by[1] - moved[1]).clamp(-0.1, 0.1),
        ];
        *moved = [moved[0] + step[0], moved[1] + step[1]];
        place.at += step[0] * place.pitch;
        place.pitch *= 1. + step[1];
        place.drift = self.drift + by[2];
        place.errors =
            from_fn(|r| from_fn(|c| old[r][c] - gains[r][0] * old[0][c] - gains[r][1] * old[1][c]));
        step
    }

    /// Go on to the next character, `modules` further.
    fn advance(&mut self, modules: f32) {
        const GROWTH: [f32; 3] = [0.002, 0.00003, 0.00003];
        let step = [[1., modules, 0.], [0., 1., 1.], [0., 0., 1.]];
        let half: [[f32; 3]; 3] =
            step.map(|row| from_fn(|c| (0..3).map(|k| row[k] * self.errors[k][c]).sum()));
        self.errors = half.map(|row| from_fn(|c| (0..3).map(|k| row[k] * step[c][k]).sum()));
        for (i, growth) in GROWTH.into_iter().enumerate() {
            self.errors[i][i] += growth;
        }
        self.at += modules * self.pitch;
        self.pitch *= self.drift.clamp(-0.15, 0.15).exp();
    }
}

/// Inverse of a symmetric matrix given by its first row and last element.
fn inverse([a, b, c]: [f32; 3], least: f32) -> [[f32; 2]; 2] {
    let determinant = (a * c - b * b).max(least);
    [
        [c / determinant, -b / determinant],
        [-b / determinant, a / determinant],
    ]
}

#[cfg(test)]
pub(crate) mod tests;
