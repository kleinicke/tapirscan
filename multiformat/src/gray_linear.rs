//! Code 128, Code 93, Code 39, ITF, Codabar and MSI read from gray levels, for symbols
//! whose bars and spaces are about one pixel wide: blur and resampling then hide the
//! narrow elements from a threshold.
//!
//! Every character of these starts with a bar and ends with a space, so each one is
//! matched alone against all patterns blurred by a Gaussian. The symbol length and a
//! perspective change of the pitch are fitted to the start and stop patterns at the
//! two ends, then refined over all characters; characters of variable width take the
//! widths that fill the length best. A read needs the best pattern of every
//! character to pass the check characters on their own, or without them a closer fit
//! and light quiet zones.
use crate::linear::Read;
use crate::numeric::{isize_f32, usize_f32};
use std::sync::OnceLock;

/// Samples per module.
const SUB: usize = 2;
const SUB_I: isize = 2;
/// Gaussian blur in modules. The length search tries the sharper ones.
const SIGMAS: [f32; 6] = [0.35, 0.5, 0.65, 0.8, 1.0, 1.3];
const LENGTH_SIGMAS: usize = 4;
/// The blur at which the length search shortlists starts that carry data.
const START_SIGMA: usize = 1;
/// Neighbouring pitches that share that shortlist.
const START_GROUP: usize = 4;
/// Longest data in characters of most symbologies, and the module widths in pixels
/// this reader tries: wider modules leave the threshold readers enough to work with.
const MAX_DATA: usize = 40;
const PITCH: [f32; 2] = [0.6, 2.5];
/// Ratio of neighbouring pitches in the search grid.
const PITCH_RATIO: f32 = 1.015;
/// Samples that [`read_wide`] averages into one, and the ratio of neighbouring
/// pitches it searches: coarse samples place the ends less precisely anyway.
const WIDE: usize = 3;
const WIDE_PITCH_RATIO: f32 = 1.03;
/// Widest space in modules, with some room for noise.
const MAX_SPACE: f32 = 4.5;
/// Blocks, in modules of the widest pitch, whose light and dark levels a profile is
/// read against, since glare and shading shift both along a symbol, and the least
/// share of the box's contrast between those levels.
const LEVEL_MODULES: f32 = 5.;
const LEVEL_FLOOR: f32 = 0.3;
/// Least variation of those levels along a box, in shares of its contrast, for which
/// the local levels are tried: under less, the local read would repeat the plain one.
const LEVEL_SPREAD: f32 = 0.15;
/// Least mean distance between the crossings of a profile's middle level, in
/// multiples of the widest pitch, for [`read_wide`]: blur that hides the narrow
/// elements of wide modules leaves few crossings, sharp wide modules are read from
/// thresholded runs, and most other textures cross more often. A crossing is
/// counted once the profile passes the middle by [`CROSSING_BAND`] of the contrast.
const WIDE_SPACING: f32 = 3.;
const CROSSING_BAND: f32 = 0.1;
/// Fewest such crossings within the box for [`read_wide`]: fewer bars cannot make up
/// the start, a character and the stop.
const WIDE_CROSSINGS: f32 = 8.;
/// Lengths refined over all characters, the largest mean residual of a read, and
/// the smallest lead of every character's best pattern over its runner-up.
const REFINED_LENGTHS: usize = 3;
/// Modules more or fewer, and the perspectives, that a candidate length of
/// characters of variable width is compared with.
const NEARBY_MODULES: usize = 4;
const NEARBY_TAUS: [f32; 5] = [-1., -0.5, 0., 0.5, 1.];
const MAX_COST: f32 = 0.12;
const MIN_MARGIN: f32 = 0.02;
/// The same limits for symbologies without a check character.
const UNCHECKED_MAX_COST: f32 = 0.1;
const UNCHECKED_MIN_MARGIN: f32 = 0.1;
/// The lead of every character that admits a read up to a spec's `strong_cost`.
const STRONG_MARGIN: f32 = 0.2;
/// Values per character the refinement chooses among, and its rounds of picking them.
const SHORTLIST: usize = 4;
const ROUNDS: usize = 4;
/// Middle offsets in modules that model a perspective change of the pitch.
const MAX_TAU: f32 = 4.;
const MAX_SHIFT: f32 = 0.75;
/// Dark edges tried as each symbol end, from this fraction of the box outside it.
const END_CANDIDATES: usize = 3;
const END_MARGIN: f32 = 0.05;
/// Modules inside the outermost ends of a symbol where the length search also places
/// the first edge of its start and stop patterns, at the blurs from `INSET_SIGMA` on:
/// with light background in the box, the light level is the background's, and heavy
/// blur spreads an outer bar's darkness so far that the threshold crossing found as
/// the end lies outside the bar.
const END_INSET: f32 = 0.6;
const INSET_SIGMA: usize = 2;
/// End residuals at each blur of the length search, with the pattern's first edge at
/// the end found, and the lesser of that and the residual with it inset.
type EndCosts = [[f32; LENGTH_SIGMAS]; 2];

/// A read and the ends of its symbol, in samples of the profile.
#[derive(Debug)]
pub struct Found {
    pub read: Read,
    pub ends: [f32; 2],
}

/// The linear symbologies read here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symbology {
    Code128,
    Code93,
    Code39,
    Itf,
    Codabar,
    Msi,
}

impl Symbology {
    /// Whether symbols carry a check character, which every read must pass.
    #[must_use]
    pub fn has_check(self) -> bool {
        !matches!(self, Self::Code39 | Self::Itf | Self::Codabar | Self::Msi)
    }
}

/// A symbology: `N` samples per character, `S` per stop and `L` per start pattern.
struct Spec<const N: usize, const S: usize, const L: usize> {
    /// Modules per character, the widest and the narrowest, and of the start and stop
    /// patterns. Characters of variable width are matched over `N` samples of the
    /// narrowest, which keeps the blur of a wide bar of the next character out.
    width: usize,
    narrowest: usize,
    start_modules: usize,
    stop_modules: usize,
    /// Values of the start pattern and of the characters.
    starts: std::ops::Range<usize>,
    values: std::ops::Range<usize>,
    /// Values besides the data: the start and the check characters.
    extra: usize,
    /// Bar and space widths of each value, and of the stop patterns.
    pattern: fn(usize) -> Vec<u8>,
    stops: &'static [&'static [u8]],
    /// Darkness, from the light to the dark level, at which candidate ends are
    /// taken: lower for symbols that start and end with a narrow bar.
    edge: f32,
    /// Light modules required beyond both ends, for symbologies without a check
    /// character; zero otherwise.
    quiet: f32,
    /// Darkness, from the light to the dark level, that the quiet zones stay below.
    quiet_edge: f32,
    /// Symbols of up to this many values, and the lower darkness their quiet zones
    /// stay below: the shortest symbols are the likeliest to be read inside others.
    short_quiet: (usize, f32),
    /// Longest data, in symbol characters.
    max_data: usize,
    /// Largest residual sum of the start and stop patterns of a length worth
    /// refining: true symbols of most symbologies fit their ends well.
    max_end_cost: f32,
    /// Largest mean residual of a read without a check character whose every
    /// character leads its runner-up by [`STRONG_MARGIN`]: zero where blurred
    /// characters of other values can lead that far.
    strong_cost: f32,
    /// Largest relative residual of the whole symbol after [`rescore`] picked its
    /// characters again; zero for symbologies without check characters, which would
    /// not catch a wrong pick.
    whole_residual: f32,
    /// The read of values from the start up to the last check character and of the
    /// stop pattern's index, if they pass the checks.
    accept: fn(&[usize], usize, f32) -> Option<Read>,
    banks: OnceLock<Vec<Bank<N, S, L>>>,
}

impl<const N: usize, const S: usize, const L: usize> Spec<N, S, L> {
    /// Module counts of symbols with one to `max_data` data characters.
    fn totals(&self) -> impl Iterator<Item = usize> {
        let ends = self.start_modules + self.stop_modules;
        let step = if self.narrowest == self.width {
            self.width
        } else {
            1
        };
        (ends + self.narrowest * self.extra..=self.longest()).step_by(step)
    }
    fn longest(&self) -> usize {
        self.start_modules + self.width * (self.max_data + self.extra - 1) + self.stop_modules
    }
}

static CODE128: Spec<22, 26, 22> = Spec {
    width: 11,
    narrowest: 11,
    start_modules: 11,
    stop_modules: 13,
    starts: 103..106,
    values: 0..103,
    extra: 2,
    pattern: |v| crate::linear_tables::C128[v].map(|d| d - b'0').to_vec(),
    stops: &[&[2, 3, 3, 1, 1, 1, 2]],
    edge: 0.5,
    quiet: 0.,
    quiet_edge: 0.,
    short_quiet: (0, 0.),
    max_data: MAX_DATA,
    max_end_cost: f32::INFINITY,
    strong_cost: 0.,
    whole_residual: 0.14,
    accept: |values, _, error| {
        let (check, values) = values.split_last()?;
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
        crate::linear::code128_read(values, error)
    },
    banks: OnceLock::new(),
};

/// Code 39 with wide elements twice the narrow ones and a one-module gap.
static CODE39: Spec<26, 24, 26> = Spec {
    width: 13,
    narrowest: 13,
    start_modules: 13,
    stop_modules: 12,
    starts: 43..44,
    values: 0..43,
    extra: 1,
    pattern: c39_pattern,
    stops: &[&[1, 2, 1, 1, 2, 1, 2, 1, 1]],
    edge: 0.4,
    quiet: 3.,
    quiet_edge: 0.4,
    short_quiet: (0, 0.),
    max_data: MAX_DATA,
    max_end_cost: 0.55,
    strong_cost: 0.2,
    whole_residual: 0.,
    accept: |values, _, error| {
        let text: String = values[1..]
            .iter()
            .map(|&v| char::from(crate::linear::C39_ALPHABET[v]))
            .collect();
        (text.len() >= MIN_UNCHECKED).then_some(Read {
            decoded: true,
            addon: None,
            codabar_start_stop: None,
            format: "Code39",
            text,
            start: 0,
            end: 0,
            error,
            gs1: false,
            reader_initialization: false,
            linked: false,
        })
    },
    banks: OnceLock::new(),
};

/// Code 39 with wide elements three times the narrow ones, as many printers make them:
/// templates of the narrower ratio no longer fit symbols of one-pixel modules.
static CODE39_WIDE: Spec<32, 30, 32> = Spec {
    width: 16,
    narrowest: 16,
    start_modules: 16,
    stop_modules: 15,
    starts: 43..44,
    values: 0..43,
    extra: 1,
    pattern: |v| c39_pattern_with(v, 3),
    stops: &[&[1, 3, 1, 1, 3, 1, 3, 1, 1]],
    edge: 0.4,
    quiet: 3.,
    quiet_edge: 0.4,
    short_quiet: (0, 0.),
    max_data: MAX_DATA,
    max_end_cost: 0.55,
    strong_cost: 0.2,
    whole_residual: 0.,
    accept: |values, _, error| {
        let text: String = values[1..]
            .iter()
            .map(|&v| char::from(crate::linear::C39_ALPHABET[v]))
            .collect();
        (text.len() >= MIN_UNCHECKED).then_some(Read {
            decoded: true,
            addon: None,
            codabar_start_stop: None,
            format: "Code39",
            text,
            start: 0,
            end: 0,
            error,
            gs1: false,
            reader_initialization: false,
            linked: false,
        })
    },
    banks: OnceLock::new(),
};

/// Fewest characters of a symbol without check characters.
const MIN_UNCHECKED: usize = 4;

fn c39_pattern(v: usize) -> Vec<u8> {
    c39_pattern_with(v, 2)
}

/// Bar and space widths of Code 39 value `v` with wide elements `wide` modules wide.
fn c39_pattern_with(v: usize, wide: u8) -> Vec<u8> {
    let mask = crate::linear_tables::C39[v];
    (0..9)
        .rev()
        .map(|i| if (mask >> i) & 1 == 1 { wide } else { 1 })
        .chain([1])
        .collect()
}

/// Interleaved 2 of 5 with wide elements three times the narrow ones: each value
/// is a digit pair, the first in the bars and the second in the spaces. The start
/// pattern, four narrow elements that blur to an even gray, takes in the first pair.
static ITF: Spec<36, 10, 44> = Spec {
    width: 18,
    narrowest: 18,
    start_modules: 22,
    stop_modules: 5,
    starts: 100..200,
    values: 0..100,
    extra: 1,
    pattern: itf_pattern,
    stops: &[&[3, 1, 1]],
    edge: 0.4,
    quiet: 3.,
    quiet_edge: 0.4,
    short_quiet: (MIN_ITF_PAIRS, SHORT_ITF_QUIET_EDGE),
    max_data: MAX_DATA,
    max_end_cost: 0.5,
    strong_cost: 0.,
    whole_residual: 0.,
    accept: |values, _, error| {
        let text: String = std::iter::once(values[0] - 100)
            .chain(values[1..].iter().copied())
            .flat_map(|v| [v / 10, v % 10])
            .map(|d| char::from(b"0123456789"[d]))
            .collect();
        (values.len() >= MIN_ITF_PAIRS).then_some(Read {
            decoded: true,
            addon: None,
            codabar_start_stop: None,
            format: "ITF",
            text,
            start: 0,
            end: 0,
            error,
            gs1: false,
            reader_initialization: false,
            linked: false,
        })
    },
    banks: OnceLock::new(),
};

/// Interleaved 2 of 5 with wide elements twice the narrow ones, which the standard
/// allows too.
static ITF_NARROW: Spec<28, 8, 36> = Spec {
    width: 14,
    narrowest: 14,
    start_modules: 18,
    stop_modules: 4,
    starts: 100..200,
    values: 0..100,
    extra: 1,
    pattern: |v| itf_pattern_with(v, 2),
    stops: &[&[2, 1, 1]],
    edge: 0.4,
    quiet: 3.,
    quiet_edge: 0.4,
    short_quiet: (MIN_ITF_PAIRS, SHORT_ITF_QUIET_EDGE),
    max_data: MAX_DATA,
    max_end_cost: 0.5,
    strong_cost: 0.,
    whole_residual: 0.,
    accept: |values, _, error| {
        let text: String = std::iter::once(values[0] - 100)
            .chain(values[1..].iter().copied())
            .flat_map(|v| [v / 10, v % 10])
            .map(|d| char::from(b"0123456789"[d]))
            .collect();
        (values.len() >= MIN_ITF_PAIRS).then_some(Read {
            decoded: true,
            addon: None,
            codabar_start_stop: None,
            format: "ITF",
            text,
            start: 0,
            end: 0,
            error,
            gs1: false,
            reader_initialization: false,
            linked: false,
        })
    },
    banks: OnceLock::new(),
};

/// Fewest digit pairs of an ITF symbol.
const MIN_ITF_PAIRS: usize = 3;
/// Darkness, from the light to the dark level, that the quiet zones of an ITF symbol
/// of [`MIN_ITF_PAIRS`] stay below: such a read also fits inside a blurred EAN or
/// UPC symbol, between spaces wider than three of its modules.
const SHORT_ITF_QUIET_EDGE: f32 = 0.25;

/// A digit pair, or from 100 on the start pattern and the pair `v - 100`.
fn itf_pattern(v: usize) -> Vec<u8> {
    itf_pattern_with(v, 3)
}

/// [`itf_pattern`] with wide elements `wide` modules wide.
fn itf_pattern_with(v: usize, wide: u8) -> Vec<u8> {
    if v >= 100 {
        let mut out = vec![1; 4];
        out.extend(itf_pattern_with(v - 100, wide));
        return out;
    }
    let digits = crate::linear::ITF_DIGITS;
    let (bars, spaces) = (digits[v / 10], digits[v % 10]);
    (0..5)
        .flat_map(|i| [bars, spaces].map(|d| if d & (16 >> i) != 0 { wide } else { 1 }))
        .collect()
}

/// MSI Plessey: four bits per digit, each a bar and a space of three modules (2:1 for
/// 1, 1:2 for 0), after a start bit 1 and before a stop of a 0 and a narrow bar. A
/// check digit, if any, is returned with the data. The stop is matched with two light
/// modules beyond it, which place its short pattern ending in a narrow bar.
static MSI: Spec<24, 12, 30> = Spec {
    width: 12,
    narrowest: 12,
    start_modules: 15,
    stop_modules: 4,
    starts: 10..20,
    values: 0..10,
    extra: 1,
    pattern: msi_pattern,
    stops: &[&[1, 2, 1]],
    edge: 0.3,
    quiet: 3.,
    // Blurred, runs of narrow bars and wide spaces look like a light gray quiet zone.
    quiet_edge: 0.18,
    short_quiet: (0, 0.),
    max_data: MAX_DATA,
    max_end_cost: 0.5,
    strong_cost: 0.,
    whole_residual: 0.,
    accept: |values, _, error| {
        let text: String = std::iter::once(values[0] - 10)
            .chain(values[1..].iter().copied())
            .map(|d| char::from(b"0123456789"[d]))
            .collect();
        (text.len() >= MIN_UNCHECKED).then_some(Read {
            decoded: true,
            addon: None,
            codabar_start_stop: None,
            format: "MSIPlessey",
            text,
            start: 0,
            end: 0,
            error,
            gs1: false,
            reader_initialization: false,
            linked: false,
        })
    },
    banks: OnceLock::new(),
};

/// A digit, or from 10 on the start bit and the digit `v - 10`.
fn msi_pattern(v: usize) -> Vec<u8> {
    if v >= 10 {
        let mut out = vec![2, 1];
        out.extend(msi_pattern(v - 10));
        return out;
    }
    (0..4)
        .rev()
        .flat_map(|bit| if v & (1 << bit) != 0 { [2, 1] } else { [1, 2] })
        .collect()
}

/// Codabar with wide elements twice the narrow ones and a one-module gap: digits
/// and `-$` take ten modules, `:/.+` and the start and stop characters `A-D` eleven.
static CODABAR: Spec<20, 24, 20> = Spec {
    width: 11,
    narrowest: 10,
    start_modules: 11,
    stop_modules: 10,
    starts: 16..20,
    values: 0..16,
    extra: 1,
    pattern: codabar_pattern,
    stops: &[
        &[1, 1, 2, 2, 1, 2, 1],
        &[1, 2, 1, 2, 1, 1, 2],
        &[1, 1, 1, 2, 1, 2, 2],
        &[1, 1, 1, 2, 2, 2, 1],
    ],
    edge: 0.4,
    quiet: 2.5,
    quiet_edge: 0.4,
    short_quiet: (0, 0.),
    max_data: MAX_DATA,
    max_end_cost: 0.4,
    strong_cost: 0.,
    whole_residual: 0.,
    accept: |values, stop, error| {
        let text: String = values[1..]
            .iter()
            .map(|&v| char::from(crate::linear::CODA_ALPHABET[v]))
            .collect();
        (text.len() >= MIN_UNCHECKED).then_some(Read {
            decoded: true,
            addon: None,
            codabar_start_stop: Some(crate::linear::CODA_START_STOP[(values[0] - 16) * 4 + stop]),
            format: "Codabar",
            text,
            start: 0,
            end: 0,
            error,
            gs1: false,
            reader_initialization: false,
            linked: false,
        })
    },
    banks: OnceLock::new(),
};

fn codabar_pattern(v: usize) -> Vec<u8> {
    let mask = crate::linear_tables::CODA[v];
    (0..7)
        .rev()
        .map(|i| if (mask >> i) & 1 == 1 { 2 } else { 1 })
        .chain([1])
        .collect()
}

/// Code 93; its stop, ending in a one-module bar, is matched with two light modules
/// beyond it.
static CODE93: Spec<18, 24, 18> = Spec {
    width: 9,
    narrowest: 9,
    start_modules: 9,
    stop_modules: 10,
    starts: 47..48,
    values: 0..47,
    extra: 3,
    pattern: |v| crate::linear::c93_pattern(crate::linear_tables::C93[v]).to_vec(),
    stops: &[&[1, 1, 1, 1, 4, 1, 1]],
    edge: 0.4,
    quiet: 0.,
    quiet_edge: 0.,
    short_quiet: (0, 0.),
    // Full ASCII takes two symbol characters for most characters.
    max_data: 2 * MAX_DATA,
    max_end_cost: 0.4,
    strong_cost: 0.,
    whole_residual: 0.16,
    accept: |values, _, error| {
        let data = &values[1..];
        if !crate::linear::code93_checks(data) {
            return None;
        }
        let text = crate::linear::code93_text(&data[..data.len() - 2])?;
        (!text.is_empty() && !text.chars().any(char::is_control)).then_some(Read {
            decoded: true,
            addon: None,
            codabar_start_stop: None,
            format: "Code93",
            text,
            start: 0,
            end: 0,
            error,
            gs1: false,
            reader_initialization: false,
            linked: false,
        })
    },
    banks: OnceLock::new(),
};

struct Bank<const N: usize, const S: usize, const L: usize> {
    chars: Vec<[f32; N]>,
    norms: Vec<f32>,
    /// Start patterns, from the first start value on.
    starts: Vec<[f32; L]>,
    start_norms: Vec<f32>,
    stops: Vec<[f32; S]>,
    stop_norms: Vec<f32>,
    /// Modules of each value.
    widths: Vec<usize>,
}

fn modules(pattern: &[u8]) -> Vec<f32> {
    let mut out = Vec::new();
    for (i, &width) in pattern.iter().enumerate() {
        let dark = if i % 2 == 0 { 1. } else { 0. };
        out.extend(std::iter::repeat_n(dark, usize::from(width)));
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

fn banks<const N: usize, const S: usize, const L: usize>(
    spec: &'static Spec<N, S, L>,
) -> &'static [Bank<N, S, L>] {
    spec.banks.get_or_init(|| {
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
                let (chars, norms) = (0..spec.values.end)
                    .map(|v| blurred::<N>(&modules(&(spec.pattern)(v)), 1., &edge))
                    .unzip();
                let (starts, start_norms) = spec
                    .starts
                    .clone()
                    .map(|v| blurred::<L>(&modules(&(spec.pattern)(v)), 1., &edge))
                    .unzip();
                let (stops, stop_norms) = spec
                    .stops
                    .iter()
                    .map(|stop| blurred::<S>(&modules(stop), 0., &edge))
                    .unzip();
                let widths = (0..spec.values.end)
                    .map(|v| (spec.pattern)(v).iter().map(|&w| usize::from(w)).sum())
                    .collect();
                Bank {
                    chars,
                    norms,
                    starts,
                    start_norms,
                    stops,
                    stop_norms,
                    widths,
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
        let mean = dot(&values, &[1.; N]) / usize_f32(N);
        for v in &mut values {
            *v -= mean;
        }
        let energy = dot(&values, &values).max(1e-6);
        Self { values, energy }
    }
    /// Relative residual after the best non-negative gain of a centred `template`.
    fn residual(&self, template: &[f32; N], norm: f32) -> f32 {
        let dot = dot(&self.values, template);
        let explained = if dot > 0. { dot * dot / norm } else { 0. };
        (self.energy - explained) / self.energy
    }
}

/// Sum of the products of `a` and `b`, added in eight lanes, which vectorizes.
pub(crate) fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut lanes = [0.; 8];
    let ((a_chunks, a_tail), (b_chunks, b_tail)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    for (x, y) in a_chunks.iter().zip(b_chunks) {
        for (lane, (x, y)) in lanes.iter_mut().zip(x.iter().zip(y)) {
            *lane += x * y;
        }
    }
    let tail: f32 = a_tail.iter().zip(b_tail).map(|(x, y)| x * y).sum();
    lanes.iter().sum::<f32>() + tail
}

/// Module positions along the profile: a 1D projective map through both ends whose
/// middle module lies `tau` modules off the middle of the ends.
#[derive(Clone, Copy)]
pub(crate) struct Geometry {
    left: f32,
    right: f32,
    modules: f32,
    bend: f32,
}

impl Geometry {
    pub(crate) fn new(left: f32, right: f32, modules: f32, tau: f32) -> Self {
        let middle = 0.5 + tau / modules;
        Self {
            left,
            right,
            modules,
            bend: (2. * middle - 1.) / (1. - middle),
        }
    }
    pub(crate) fn at(self, module: f32) -> f32 {
        let t = module / self.modules;
        self.left + (self.right - self.left) * t * (1. + self.bend) / (1. + self.bend * t)
    }
}

pub(crate) fn interpolate(dark: &[f32], x: f32) -> f32 {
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

/// A length between two ends: (end cost, modules, blur, tau), the direction and the
/// ends in samples of that direction's profile.
type Candidate = ((f32, usize, usize, f32), usize, [f32; 2]);

/// A character: its first module and its shortlisted values.
type Choice = (usize, [usize; SHORTLIST]);

/// The `SHORTLIST` best values of every character of a symbol of `modules`, the
/// mean residual of the best, stop included, the smallest lead of a best data
/// character over the next, and the best stop pattern. Characters follow the
/// widths of their best values up to the stop and must end where it starts. With
/// `choices`, each character takes the best of its choices and only the mean is
/// meaningful.
fn characters<const N: usize, const S: usize, const L: usize>(
    spec: &'static Spec<N, S, L>,
    dark: &[f32],
    geometry: Geometry,
    bank: &Bank<N, S, L>,
    modules: usize,
    choices: Option<&[Choice]>,
) -> (Vec<Choice>, f32, f32, usize) {
    let end = modules - spec.stop_modules;
    let stop = observe::<S>(dark, geometry, end);
    let (stop_index, mut total) = bank
        .stops
        .iter()
        .zip(&bank.stop_norms)
        .map(|(pattern, &norm)| stop.residual(pattern, norm))
        .enumerate()
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((0, f32::INFINITY));
    let start = observe::<L>(dark, geometry, 0);
    // A character at module 0 is the start.
    let observed = |at: usize| (at > 0).then(|| observe::<N>(dark, geometry, at));
    let cost = |observed: Option<&Observed<N>>, v: usize| {
        if let Some(observed) = observed {
            observed.residual(&bank.chars[v], bank.norms[v])
        } else {
            let k = v - spec.starts.start;
            start.residual(&bank.starts[k], bank.start_norms[k])
        }
    };
    if let Some(choices) = choices {
        for &(at, list) in choices {
            let observed = observed(at);
            total += list
                .iter()
                .map(|&v| cost(observed.as_ref(), v))
                .fold(f32::INFINITY, f32::min);
        }
        let mean = total / usize_f32(choices.len() + 1);
        return (Vec::new(), mean, 0., stop_index);
    }
    // Each character's first module, and for variable widths the width of the
    // character there.
    let layout: Vec<(usize, Option<usize>)> = if spec.narrowest == spec.width {
        std::iter::once(0)
            .chain((spec.start_modules..end).step_by(spec.width))
            .map(|at| (at, None))
            .collect()
    } else {
        let Some(path) = widths_path(spec, dark, geometry, bank, end) else {
            return (Vec::new(), f32::INFINITY, 0., stop_index);
        };
        std::iter::once((0, None))
            .chain(path.into_iter().map(|(at, width)| (at, Some(width))))
            .collect()
    };
    let mut margin = f32::INFINITY;
    let mut best = Vec::with_capacity(layout.len());
    for &(at, width) in &layout {
        let observed = observed(at);
        let values = if at == 0 {
            spec.starts.clone()
        } else {
            spec.values.clone()
        };
        let list = shortlist(
            values.filter(|&v| width.is_none_or(|w| bank.widths[v] == w)),
            |v| cost(observed.as_ref(), v),
        );
        // A start may have fewer values than the shortlist; it repeats the best.
        let first = list[0].0;
        best.push((at, list.map(|(v, c)| if c.is_finite() { v } else { first })));
        total += list[0].1;
        // Starts that carry data, more than the shortlist holds, count as data.
        if at > 0 || spec.starts.len() > SHORTLIST {
            margin = margin.min(list[1].1 - list[0].1);
        }
    }
    let mean = total / usize_f32(best.len() + 1);
    (best, mean, margin, stop_index)
}

/// The data characters of least total residual that fill the modules from the
/// start to `end` with characters of variable width: their first modules and
/// widths.
fn widths_path<const N: usize, const S: usize, const L: usize>(
    spec: &'static Spec<N, S, L>,
    dark: &[f32],
    geometry: Geometry,
    bank: &Bank<N, S, L>,
    end: usize,
) -> Option<Vec<(usize, usize)>> {
    let span = end.checked_sub(spec.start_modules)?;
    // Least cost of filling the first `m` modules, and its last character.
    let mut least = vec![(f32::INFINITY, 0, 0); span + 1];
    least[0].0 = 0.;
    for m in 0..span {
        let before = least[m].0;
        if !before.is_finite() {
            continue;
        }
        let observed = observe::<N>(dark, geometry, spec.start_modules + m);
        for v in spec.values.clone() {
            let next = m + bank.widths[v];
            if next <= span {
                let cost = before + observed.residual(&bank.chars[v], bank.norms[v]);
                if cost < least[next].0 {
                    least[next] = (cost, m, bank.widths[v]);
                }
            }
        }
    }
    let mut path = Vec::new();
    let mut m = span;
    while m > 0 {
        let (cost, from, width) = least[m];
        if !cost.is_finite() || path.len() >= spec.max_data {
            return None;
        }
        path.push((spec.start_modules + from, width));
        m = from;
    }
    path.reverse();
    Some(path)
}

/// Candidate symbol ends: the first dark edges (at darkness `edge`) met from just
/// outside each end of the located box (`inner`, in samples) inwards. Boxes often
/// take in some margin.
fn ends(dark: &[f32], inner: [f32; 2], edge: f32) -> (Vec<f32>, Vec<f32>, [f32; 2]) {
    let last = dark.len() - 1;
    let a = crate::numeric::f32_usize(inner[0].max(0.));
    let b = crate::numeric::f32_usize(inner[1]).min(last);
    let Some(mut inside) = dark.get(a..=b).map(<[f32]>::to_vec) else {
        return (Vec::new(), Vec::new(), [0.; 2]);
    };
    if inside.len() < 20 {
        return (Vec::new(), Vec::new(), [0.; 2]);
    }
    inside.sort_unstable_by(f32::total_cmp);
    let quantile = |q: f32| inside[crate::numeric::f32_usize(q * usize_f32(inside.len() - 1))];
    let levels = [quantile(0.05), quantile(0.95)];
    let middle = edge.mul_add(levels[1] - levels[0], levels[0]);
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
    (lefts, rights, levels)
}

/// Whether nothing reaches darkness `edge` from 1.5 to `modules` modules beyond
/// either end of `geometry`, within `dark`.
fn quiet_zones(dark: &[f32], geometry: Geometry, edge: f32, modules: f32) -> bool {
    let near = 1.5;
    let spans = [
        (geometry.at(-modules), geometry.at(-near)),
        (
            geometry.at(geometry.modules + near),
            geometry.at(geometry.modules + modules),
        ),
    ];
    spans.into_iter().all(|(from, to)| {
        let from = crate::numeric::f32_usize(from.max(0.).ceil());
        let to = crate::numeric::f32_usize(to.max(0.)).min(dark.len().saturating_sub(1));
        dark.get(from..=to)
            .unwrap_or_default()
            .iter()
            .all(|&v| v <= edge)
    })
}

/// The widest run in samples between `from` and `to` no darker than `light`.
fn widest_space(dark: &[f32], from: f32, to: f32, light: f32) -> usize {
    let (from, to) = (
        crate::numeric::f32_usize(from),
        crate::numeric::f32_usize(to),
    );
    dark.get(from..to.min(dark.len()))
        .unwrap_or_default()
        .split(|&v| v > light)
        .map(<[f32]>::len)
        .max()
        .unwrap_or(0)
}

struct Fit {
    margin: f32,
    cost: f32,
    values: Vec<usize>,
    stop: usize,
    geometry: Geometry,
    /// Every character's shortlist, and the blur's index in [`SIGMAS`].
    lists: Vec<Choice>,
    sigma: usize,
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

/// The length and perspective to refine a candidate at. The end patterns barely
/// tell lengths of characters of variable width a few modules apart, nor their
/// perspective, and descent cannot move characters that absorbed the difference:
/// characters of variable width take the nearby length and perspective whose
/// characters fit best.
fn settle<const N: usize, const S: usize, const L: usize>(
    spec: &'static Spec<N, S, L>,
    dark: &[f32],
    ends: [f32; 2],
    (total, sigma, tau): (usize, usize, f32),
) -> (usize, f32) {
    if spec.narrowest == spec.width {
        return (total, tau);
    }
    let bank = &banks(spec)[sigma];
    let lengths = (total.saturating_sub(NEARBY_MODULES)..=total + NEARBY_MODULES)
        .filter(|&t| t > spec.start_modules + spec.stop_modules && t <= spec.longest());
    lengths
        .flat_map(|t| NEARBY_TAUS.iter().map(move |&tau| (t, tau)))
        .map(|(t, tau)| {
            let geometry = Geometry::new(ends[0], ends[1], usize_f32(t), tau);
            (characters(spec, dark, geometry, bank, t, None).1, (t, tau))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or((total, tau), |(_, best)| best)
}

/// Refine blur, perspective and both ends of one length: coordinate descent with
/// each character limited to its shortlist, then the shortlists picked again, until
/// the best values settle.
fn refine<const N: usize, const S: usize, const L: usize>(
    spec: &'static Spec<N, S, L>,
    dark: &[f32],
    ends: [f32; 2],
    (total, sigma, tau): (usize, usize, f32),
) -> Fit {
    let modules = usize_f32(total);
    let pitch = (ends[1] - ends[0]) / modules;
    let geometry = |(_, tau, left, right): State| {
        Geometry::new(
            ends[0] + left * pitch,
            ends[1] + right * pitch,
            modules,
            tau,
        )
    };
    let fit = |state: State, choices: Option<&[Choice]>| {
        characters(
            spec,
            dark,
            geometry(state),
            &banks(spec)[state.0],
            total,
            choices,
        )
    };
    let mut state: State = (sigma, tau, 0., 0.);
    let (mut lists, mut cost, mut margin, mut stop) = fit(state, None);
    for _ in 0..ROUNDS {
        let held = |m: State| fit(m, Some(&lists)).1;
        state = descend(state, held(state), held).0;
        let next;
        (next, cost, margin, stop) = fit(state, None);
        let settled = next.len() == lists.len()
            && next
                .iter()
                .zip(&lists)
                .all(|(a, b)| (a.0, a.1[0]) == (b.0, b.1[0]));
        lists = next;
        if settled {
            break;
        }
    }
    Fit {
        margin,
        cost,
        values: lists.iter().map(|list| list.1[0]).collect(),
        stop,
        geometry: geometry(state),
        lists,
        sigma: state.0,
    }
}

/// The standard normal distribution function, interpolated in a table.
pub(crate) fn phi(z: f32) -> f32 {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        (0..=640_usize)
            .map(|i| crate::retail_gray::normal_cdf(usize_f32(i) / 64. - 5.))
            .collect()
    });
    if z <= -5. {
        return 0.;
    }
    if z >= 5. {
        return 1.;
    }
    let at = (z + 5.) * 64.;
    let i = crate::numeric::f32_usize(at).min(639);
    let t = at - usize_f32(i);
    table[i] * (1. - t) + table[i + 1] * t
}

/// One minus the squared correlation of `dark`, [`RESCORE_QUIET`] modules beyond both
/// ends included, with `bars` (from and to, in modules) blurred by `sigma` modules:
/// the relative residual after the best gain and offset.
fn whole_residual(dark: &[f32], geometry: Geometry, bars: &[[f32; 2]], sigma: f32) -> f32 {
    let from = crate::numeric::f32_usize(geometry.at(-RESCORE_QUIET).max(0.).ceil());
    let to = crate::numeric::f32_usize(geometry.at(geometry.modules + RESCORE_QUIET).max(0.));
    let (span, bend, reach) = (geometry.right - geometry.left, geometry.bend, 5. * sigma);
    let mut first = 0;
    let mut count = 0.;
    // Sums of the drawn and the seen darkness, their squares and their product.
    let mut sums = [0_f32; 5];
    for (i, &seen) in dark.iter().enumerate().take(to + 1).skip(from) {
        let u = (usize_f32(i) - geometry.left) / span;
        let at = geometry.modules * u / (1. + bend - u * bend);
        while first < bars.len() && bars[first][1] < at - reach {
            first += 1;
        }
        let drawn: f32 = bars[first..]
            .iter()
            .take_while(|bar| bar[0] <= at + reach)
            .map(|bar| phi((bar[1] - at) / sigma) - phi((bar[0] - at) / sigma))
            .sum();
        count += 1.;
        for (sum, term) in
            sums.iter_mut()
                .zip([drawn, seen, drawn * drawn, seen * seen, drawn * seen])
        {
            *sum += term;
        }
    }
    let [drawn, seen, drawn2, seen2, product] = sums;
    let covariance = product - drawn * seen / count;
    let variances = (drawn2 - drawn * drawn / count) * (seen2 - seen * seen / count);
    if covariance <= 0. || variances <= 0. {
        return 1.;
    }
    1. - covariance * covariance / variances
}

/// Largest mean residual of a candidate whose characters [`rescore`] picks again, and
/// the characters it may change, one in this many: a symbol whose characters mostly
/// change was not read in the first place, but found among the shortlists.
const RESCORE_MAX_COST: f32 = 0.2;
const RESCORE_CHANGED: usize = 4;
/// Light modules beyond both ends that count in the whole fit: a stretch inside a
/// longer symbol has bars there.
const RESCORE_QUIET: f32 = 5.;

/// The shortlisted values of a symbol with check characters that, rendered whole and
/// blurred, fit `dark` best, if they fit within `spec.whole_residual`: coordinate
/// descent over the characters' shortlists and the blur. Characters matched one at a
/// time miss the blur their neighbours spread into them, which picks a wrong value
/// where modules are about a pixel wide.
fn rescore<const N: usize, const S: usize, const L: usize>(
    spec: &'static Spec<N, S, L>,
    dark: &[f32],
    fit: &Fit,
) -> Option<Vec<usize>> {
    let stop = spec.stops.get(fit.stop)?;
    let score = |values: &[usize], sigma: f32| {
        let mut bars = Vec::new();
        let mut at = 0.;
        for (i, width) in values
            .iter()
            .flat_map(|&v| (spec.pattern)(v))
            .chain(stop.iter().copied())
            .enumerate()
        {
            let width = f32::from(width);
            if i % 2 == 0 {
                bars.push([at, at + width]);
            }
            at += width;
        }
        whole_residual(dark, fit.geometry, &bars, sigma)
    };
    let mut values = fit.values.clone();
    let mut sigma = SIGMAS[fit.sigma];
    let mut best = score(&values, sigma);
    for _ in 0..ROUNDS {
        let mut improved = false;
        for s in (2..=15_usize).map(|k| usize_f32(k) / 10.) {
            let residual = score(&values, s);
            if residual < best {
                (best, sigma) = (residual, s);
                improved = true;
            }
        }
        for (i, (_, list)) in fit.lists.iter().enumerate() {
            for &v in list {
                if v == values[i] {
                    continue;
                }
                let old = std::mem::replace(&mut values[i], v);
                let residual = score(&values, sigma);
                if residual < best {
                    best = residual;
                    improved = true;
                } else {
                    values[i] = old;
                }
            }
        }
        let changed = values.iter().zip(&fit.values).filter(|(a, b)| a != b);
        if changed.count() * RESCORE_CHANGED > values.len() {
            return None;
        }
        if !improved {
            break;
        }
    }
    (best < spec.whole_residual).then_some(values)
}

/// Blur index, tau and the shifts of both ends in modules.
type State = (usize, f32, f32, f32);

/// Pixels per profile sample and the ratio of neighbouring pitches searched.
#[derive(Clone, Copy)]
struct Sampling {
    px_per_sample: f32,
    pitch_ratio: f32,
}

/// Pitches (samples per module) of the end tables: a geometric grid.
struct Pitches {
    first: f32,
    ratio: f32,
    count: usize,
}

impl Pitches {
    fn new(sampling: Sampling) -> Self {
        let ratio = sampling.pitch_ratio;
        let first = PITCH[0] / sampling.px_per_sample;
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
    /// Grid steps between two pitches `factor` apart.
    fn steps(&self, factor: f32) -> f32 {
        factor.ln() / self.ratio.ln()
    }
    /// The pitch nearest a fractional index, if on the grid.
    fn nearest(&self, place: f32) -> Option<usize> {
        let index = place.round();
        (index >= 0. && index < usize_f32(self.count)).then(|| crate::numeric::f32_usize(index))
    }
}

/// Residuals of the start (`stop` false, from `end` on) or the stop pattern (up to
/// `end`) at each pitch, for the blurs of the length search; with the pattern's first
/// edge also inset by [`END_INSET`] at the `outermost` ends.
fn end_table<const N: usize, const S: usize, const L: usize>(
    spec: &'static Spec<N, S, L>,
    dark: &[f32],
    end: f32,
    stop: bool,
    pitches: &Pitches,
    outermost: bool,
) -> Vec<EndCosts> {
    let banks = banks(spec);
    if stop {
        let observe = |pitch: f32, inset: f32| {
            Observed::<S>::new(std::array::from_fn(|j| {
                let module =
                    usize_f32(spec.stop_modules) + inset - (usize_f32(j) + 0.5) / usize_f32(SUB);
                interpolate(dark, end - pitch * module)
            }))
        };
        let cost = |observed: &Observed<S>, sigma: usize| {
            let bank = &banks[sigma];
            bank.stops
                .iter()
                .zip(&bank.stop_norms)
                .map(|(stop, &norm)| observed.residual(stop, norm))
                .fold(f32::INFINITY, f32::min)
        };
        return (0..pitches.count)
            .map(|index| {
                let pitch = pitches.pitch(index);
                let observed = observe(pitch, 0.);
                let mut costs = [std::array::from_fn(|sigma| cost(&observed, sigma)); 2];
                if outermost {
                    let observed = observe(pitch, END_INSET);
                    for (sigma, least) in costs[1].iter_mut().enumerate().skip(INSET_SIGMA) {
                        *least = least.min(cost(&observed, sigma));
                    }
                }
                costs
            })
            .collect();
    }
    let observe = |index: usize, inset: f32| {
        let pitch = pitches.pitch(index);
        Observed::<L>::new(std::array::from_fn(|j| {
            interpolate(
                dark,
                end + pitch * (inset + (usize_f32(j) + 0.5) / usize_f32(SUB)),
            )
        }))
    };
    let cost = |observed: &Observed<L>, sigma: usize, k: usize| {
        observed.residual(&banks[sigma].starts[k], banks[sigma].start_norms[k])
    };
    let count = spec.starts.len();
    // Few starts are all tried. Of many, only the best at one blur and the middle
    // pitch of a group are tried at each pitch of the group and the other blurs.
    let mut list: [usize; SHORTLIST] = std::array::from_fn(|k| k.min(count - 1));
    (0..pitches.count)
        .map(|index| {
            if count > SHORTLIST && index % START_GROUP == 0 {
                let middle = observe((index + START_GROUP / 2).min(pitches.count - 1), 0.);
                list = shortlist(0..count, |k| cost(&middle, START_SIGMA, k)).map(|e| e.0);
            }
            let best = |observed: &Observed<L>, sigma: usize| {
                list.iter()
                    .map(|&k| cost(observed, sigma, k))
                    .fold(f32::INFINITY, f32::min)
            };
            let observed = observe(index, 0.);
            let mut costs = [std::array::from_fn(|sigma| best(&observed, sigma)); 2];
            if outermost {
                let observed = observe(index, END_INSET);
                for (sigma, least) in costs[1].iter_mut().enumerate().skip(INSET_SIGMA) {
                    *least = least.min(best(&observed, sigma));
                }
            }
            costs
        })
        .collect()
}

/// The `SHORTLIST` values of least cost, cheapest first; missing entries have an
/// infinite cost.
fn shortlist(
    values: impl Iterator<Item = usize>,
    cost: impl Fn(usize) -> f32,
) -> [(usize, f32); SHORTLIST] {
    let mut list = [(0, f32::INFINITY); SHORTLIST];
    for v in values {
        let cost = cost(v);
        if cost < list[SHORTLIST - 1].1 {
            let at = list.partition_point(|e| e.1 <= cost);
            list.copy_within(at..SHORTLIST - 1, at + 1);
            list[at] = (v, cost);
        }
    }
    list
}

/// Candidate lengths between two ends: (end cost, modules, blur, tau). The
/// pitch at each end of a perspective geometry selects the tabulated end residuals.
fn lengths<const N: usize, const S: usize, const L: usize>(
    spec: &'static Spec<N, S, L>,
    ends: [f32; 2],
    tables: [&[EndCosts]; 2],
    pitches: &Pitches,
) -> Vec<(f32, usize, usize, f32)> {
    let mut out = Vec::new();
    let width = ends[1] - ends[0];
    for total in spec.totals() {
        let modules = usize_f32(total);
        // The blur and perspective of least cost at the ends as found, which the
        // refinement starts from, and the least cost with the ends inset, which ranks.
        let mut best = (f32::INFINITY, total, 0, 0.);
        let mut ranked = f32::INFINITY;
        let mean = pitches.steps(width / modules / pitches.first);
        for step in 0..17 {
            let tau = usize_f32(step).mul_add(0.5, -MAX_TAU);
            let bend = Geometry::new(ends[0], ends[1], modules, tau).bend;
            // The end pitches are the mean pitch times and over 1 + `bend`.
            let shift = pitches.steps(1. + bend);
            let (Some(left), Some(right)) =
                (pitches.nearest(mean + shift), pitches.nearest(mean - shift))
            else {
                continue;
            };
            let [start, stop] = [&tables[0][left], &tables[1][right]];
            for sigma in 0..LENGTH_SIGMAS {
                let cost = start[0][sigma] + stop[0][sigma];
                if cost < best.0 {
                    best = (cost, total, sigma, tau);
                }
                ranked = ranked.min(start[1][sigma] + stop[1][sigma]);
            }
        }
        if best.0.is_finite() {
            out.push((ranked, best.1, best.2, best.3));
        }
    }
    out
}

/// Read a symbol of `symbology` from `profile` (gray levels, light high) sampled
/// along its axis; `inner` holds the sample positions of the located box ends. The
/// profile is read against the box's light and dark levels, then, if that fails,
/// against local ones (see [`darkness`]).
#[must_use]
pub fn read(
    symbology: Symbology,
    profile: &[f32],
    inner: [f32; 2],
    px_per_sample: f32,
) -> Option<Found> {
    let sampling = Sampling {
        px_per_sample,
        pitch_ratio: PITCH_RATIO,
    };
    read_sampled(symbology, profile, inner, sampling)
}

/// [`read`] on the pitch grid of `sampling`.
fn read_sampled(
    symbology: Symbology,
    profile: &[f32],
    inner: [f32; 2],
    sampling: Sampling,
) -> Option<Found> {
    let plain: Vec<f32> = profile.iter().map(|v| 255. - v).collect();
    read_dark(symbology, &plain, inner, sampling).or_else(|| {
        let local = darkness(profile, inner, sampling.px_per_sample)?;
        read_dark(symbology, &local, inner, sampling)
    })
}

/// [`read`] from darkness `dark`.
fn read_dark(
    symbology: Symbology,
    dark: &[f32],
    inner: [f32; 2],
    sampling: Sampling,
) -> Option<Found> {
    match symbology {
        Symbology::Code128 => read_one(&CODE128, dark, inner, sampling),
        Symbology::Code93 => read_one(&CODE93, dark, inner, sampling),
        Symbology::Code39 => read_either(&CODE39, &CODE39_WIDE, dark, inner, sampling),
        Symbology::Itf => read_either(&ITF, &ITF_NARROW, dark, inner, sampling),
        Symbology::Codabar => read_one(&CODABAR, dark, inner, sampling),
        Symbology::Msi => read_one(&MSI, dark, inner, sampling),
    }
}

/// [`read`] with modules up to [`WIDE`] times the widest pitch: blur or motion wider
/// than a few pixels leaves wide modules to this reader too. The profile is read at
/// one in [`WIDE`] samples as if its modules were that much narrower, if its middle
/// level is crossed rarely enough, but often enough for a symbol (see
/// [`WIDE_SPACING`] and [`WIDE_CROSSINGS`]).
#[must_use]
pub fn read_wide(
    symbology: Symbology,
    profile: &[f32],
    inner: [f32; 2],
    px_per_sample: f32,
) -> Option<Found> {
    let spacing = crossing_spacing(profile, inner) * px_per_sample;
    if spacing < WIDE_SPACING * PITCH[1]
        || (inner[1] - inner[0]) * px_per_sample < WIDE_CROSSINGS * spacing
    {
        return None;
    }
    let scale = usize_f32(WIDE);
    let shift = (scale - 1.) / 2.;
    let coarse: Vec<f32> = profile
        .chunks(WIDE)
        .map(|chunk| chunk.iter().sum::<f32>() / usize_f32(chunk.len()))
        .collect();
    let sampling = Sampling {
        px_per_sample,
        pitch_ratio: WIDE_PITCH_RATIO,
    };
    let mut found = read_sampled(
        symbology,
        &coarse,
        inner.map(|end| (end - shift) / scale),
        sampling,
    )?;
    found.ends = found.ends.map(|end| end.mul_add(scale, shift));
    Some(found)
}

/// Candidate lengths between the candidate ends in both directions, best first, and
/// each direction's light and dark levels; none if a light run is too wide for a
/// symbol.
fn candidates<const N: usize, const S: usize, const L: usize>(
    spec: &'static Spec<N, S, L>,
    directions: &[(Vec<f32>, [f32; 2]); 2],
    sampling: Sampling,
) -> Option<(Vec<Candidate>, [[f32; 2]; 2])> {
    let pitches = Pitches::new(sampling);
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut levels = [[0.; 2]; 2];
    for (direction, (dark, inner)) in directions.iter().enumerate() {
        let (lefts, rights, [light, full]) = ends(dark, *inner, spec.edge);
        levels[direction] = [light, full];
        // Blur grays narrow spaces but keeps none wider than four modules light:
        // a wider light run between the innermost candidate ends means wider
        // modules or no symbol.
        if let (Some(&left), Some(&right)) = (lefts.last(), rights.last())
            && usize_f32(widest_space(
                dark,
                left,
                right,
                light + 0.25 * (full - light),
            )) * sampling.px_per_sample
                > MAX_SPACE * PITCH[1]
        {
            return None;
        }
        // The outermost ends border what the box takes in beyond the symbol. A
        // length's end cost is at least its start's and its stop's, so ends whose
        // pattern fits nowhere within `max_end_cost` are dropped, and without a stop
        // the starts are not tabulated.
        let tables = |ends: &[f32], stop| -> Vec<(f32, Vec<EndCosts>)> {
            ends.iter()
                .enumerate()
                .map(|(at, &end)| (end, end_table(spec, dark, end, stop, &pitches, at == 0)))
                .filter(|(_, table)| {
                    table
                        .iter()
                        .flat_map(|costs| costs[1])
                        .any(|cost| cost < spec.max_end_cost)
                })
                .collect()
        };
        let stops = tables(&rights, true);
        if stops.is_empty() {
            continue;
        }
        let starts = tables(&lefts, false);
        for (left, start) in &starts {
            let left = *left;
            for (right, stop) in &stops {
                let right = *right;
                if right > left + 20. {
                    for length in lengths(spec, [left, right], [start, stop], &pitches) {
                        candidates.push((length, direction, [left, right]));
                    }
                }
            }
        }
    }
    candidates.sort_by(|a, b| a.0.0.total_cmp(&b.0.0));
    Some((candidates, levels))
}

/// Read a symbol of `first`'s symbology from `profile`, or with `second`, the same
/// symbology at the other common ratio of wide to narrow elements. Templates of one
/// ratio may pass on a symbol of the other, with a wrong character or only from a
/// start-like pattern inside it, so the reads of both compete. `second` is tried
/// only where the start and stop patterns of `first` fit, which keeps its cost off
/// boxes of other textures, and no read of `first` fits within [`CLOSE_FIT`].
fn read_either<
    const N: usize,
    const S: usize,
    const L: usize,
    const N2: usize,
    const S2: usize,
    const L2: usize,
>(
    first: &'static Spec<N, S, L>,
    second: &'static Spec<N2, S2, L2>,
    dark: &[f32],
    inner: [f32; 2],
    sampling: Sampling,
) -> Option<Found> {
    let mut ends_fit = false;
    let mut reads = read_with(first, dark, inner, sampling, &mut ends_fit);
    if ends_fit && reads.iter().all(|read| read.1 >= CLOSE_FIT) {
        reads.extend(read_with(second, dark, inner, sampling, &mut ends_fit));
    }
    choose(reads)
}

/// A read whose templates fit this closely leaves no room for another ratio's.
const CLOSE_FIT: f32 = 0.025;

/// Read a symbol of `spec` from darkness `dark`.
fn read_one<const N: usize, const S: usize, const L: usize>(
    spec: &'static Spec<N, S, L>,
    dark: &[f32],
    inner: [f32; 2],
    sampling: Sampling,
) -> Option<Found> {
    choose(read_with(spec, dark, inner, sampling, &mut false))
}

/// A read, its mean residual, modules and characters.
type Scored = (Found, f32, usize, usize);

/// Darkness of `profile` below its local light level, scaled to the contrast within
/// `inner`. The light level is the brightest of each block of [`LEVEL_MODULES`] and
/// its neighbours, interpolated between block centres, but no darker than the paper
/// at the ends of `inner`, interpolated between them: blur keeps the spaces of a
/// symbol darker than paper, and a plain background beyond a label stays dark. The
/// dark level is the darkest of the blocks, at least [`LEVEL_FLOOR`] of the contrast
/// below the light level, so light quiet zones stay light.
fn darkness(profile: &[f32], inner: [f32; 2], px_per_sample: f32) -> Option<Vec<f32>> {
    let last = profile.len() - 1;
    let window =
        crate::numeric::f32_usize((LEVEL_MODULES * PITCH[1] / px_per_sample).round()).max(4);
    let start = crate::numeric::f32_usize(inner[0].max(0.)).min(last);
    let end = crate::numeric::f32_usize(inner[1].max(0.)).clamp(start, last);
    let mut inside = profile[start..=end].to_vec();
    inside.sort_unstable_by(f32::total_cmp);
    let quantile =
        |share: f32| inside[crate::numeric::f32_usize(share * usize_f32(inside.len() - 1))];
    let contrast = (quantile(0.95) - quantile(0.05)).max(1.);
    let brightest = |values: &[f32]| values.iter().copied().fold(f32::MIN, f32::max);
    let paper = |at: usize| {
        brightest(&profile[at.saturating_sub(window / 2)..=(at + window / 2).min(last)])
    };
    let paper = [paper(start), paper(end)];
    let extremes: Vec<[f32; 2]> = profile
        .chunks(window)
        .map(|chunk| {
            [
                chunk.iter().copied().fold(f32::MAX, f32::min),
                brightest(chunk),
            ]
        })
        .collect();
    let blocks = extremes.len();
    let levels: Vec<[f32; 2]> = (0..blocks)
        .map(|block| {
            extremes[block.saturating_sub(1)..=(block + 1).min(blocks - 1)]
                .iter()
                .fold([f32::MAX, f32::MIN], |[dark, light], extreme| {
                    [dark.min(extreme[0]), light.max(extreme[1])]
                })
        })
        .collect();
    let width = usize_f32(window);
    let length = usize_f32((end - start).max(1));
    let level = |index: usize| {
        let position = ((usize_f32(index) + 0.5) / width - 0.5).max(0.);
        let block = crate::numeric::f32_usize(position).min(blocks - 1);
        let [dark0, light0] = levels[block];
        let [dark1, light1] = levels[(block + 1).min(blocks - 1)];
        let between = (position - usize_f32(block)).min(1.);
        let along = ((usize_f32(index) - usize_f32(start)) / length).clamp(0., 1.);
        let light = (light1 - light0)
            .mul_add(between, light0)
            .max((paper[1] - paper[0]).mul_add(along, paper[0]));
        [light, (dark1 - dark0).mul_add(between, dark0)]
    };
    let local: Vec<[f32; 2]> = (0..profile.len()).map(level).collect();
    let range = |side: usize| {
        let (low, high) = local[start..=end]
            .iter()
            .fold((f32::MAX, f32::MIN), |(low, high), level| {
                (low.min(level[side]), high.max(level[side]))
            });
        high - low
    };
    (range(0).max(range(1)) >= LEVEL_SPREAD * contrast).then(|| {
        profile
            .iter()
            .zip(&local)
            .map(|(&value, &[light, dark])| {
                (light - value) / (light - dark).max(LEVEL_FLOOR * contrast) * contrast
            })
            .collect()
    })
}

/// Mean distance in samples between the crossings of `profile`'s middle level within
/// `inner`, counted with a band of [`CROSSING_BAND`] of the contrast.
fn crossing_spacing(profile: &[f32], inner: [f32; 2]) -> f32 {
    let last = profile.len() - 1;
    let start = crate::numeric::f32_usize(inner[0].max(0.)).min(last);
    let end = crate::numeric::f32_usize(inner[1].max(0.)).clamp(start, last);
    let mut inside = profile[start..=end].to_vec();
    inside.sort_unstable_by(f32::total_cmp);
    let quantile =
        |share: f32| inside[crate::numeric::f32_usize(share * usize_f32(inside.len() - 1))];
    let (low, high) = (quantile(0.05), quantile(0.95));
    let (middle, band) = (f32::midpoint(low, high), CROSSING_BAND * (high - low));
    let mut light = profile[start] > middle;
    let mut crossings = 0;
    for &value in &profile[start..=end] {
        let crossed = if light {
            value < middle - band
        } else {
            value > middle + band
        };
        if crossed {
            light = !light;
            crossings += 1;
        }
    }
    usize_f32(end - start) / usize_f32(crossings.max(1))
}

/// Of the best read and those whose ends take in its own with more characters, the
/// best of the latter: a stop-like pattern inside a symbol may fit better than the
/// true stop.
fn choose(mut reads: Vec<Scored>) -> Option<Found> {
    reads.sort_by(|a, b| a.1.total_cmp(&b.1));
    let (best, _, modules, count) = reads.first()?;
    let (ends, count) = (best.ends, *count);
    let pitch = (ends[1] - ends[0]) / usize_f32(*modules);
    let index = reads
        .iter()
        .position(|(found, _, _, longer)| *longer > count && takes_in(found.ends, ends, pitch))
        .unwrap_or(0);
    Some(reads.swap_remove(index).0)
}

/// Whether ends `outer` take in ends `inner` to within `pitch`.
fn takes_in(outer: [f32; 2], inner: [f32; 2], pitch: f32) -> bool {
    outer[0] <= inner[0] + pitch && outer[1] >= inner[1] - pitch
}

/// Reads of a symbol of `spec` from darkness `dark`, for [`choose`]; `ends_fit` tells
/// whether any candidate start and stop patterns fit within `spec.max_end_cost`.
fn read_with<const N: usize, const S: usize, const L: usize>(
    spec: &'static Spec<N, S, L>,
    dark: &[f32],
    inner: [f32; 2],
    sampling: Sampling,
    ends_fit: &mut bool,
) -> Vec<Scored> {
    let Some(last) = dark.len().checked_sub(1).map(usize_f32) else {
        return Vec::new();
    };
    // Boxes may take in some margin, but not this much.
    if 0.8 * (inner[1] - inner[0]) * sampling.px_per_sample > usize_f32(spec.longest()) * PITCH[1] {
        return Vec::new();
    }
    let backward: Vec<f32> = dark.iter().rev().copied().collect();
    let directions = [
        (dark.to_vec(), inner),
        (backward, [last - inner[1], last - inner[0]]),
    ];
    let Some((candidates, levels)) = candidates(spec, &directions, sampling) else {
        return Vec::new();
    };
    *ends_fit = candidates
        .first()
        .is_some_and(|candidate| candidate.0.0 < spec.max_end_cost);
    let [max_cost, min_margin] = if spec.quiet > 0. {
        [UNCHECKED_MAX_COST, UNCHECKED_MIN_MARGIN]
    } else {
        [MAX_COST, MIN_MARGIN]
    };
    let forward_ends = |direction: usize, ends: [f32; 2]| {
        if direction == 1 {
            [last - ends[1], last - ends[0]]
        } else {
            ends
        }
    };
    let gated = || {
        candidates
            .iter()
            .take_while(|candidate| candidate.0.0 < spec.max_end_cost)
    };
    let mut settled = Vec::new();
    let mut read_at = |&((_, total, sigma, tau), direction, ends): &Candidate| {
        let dark = &directions[direction].0;
        let (total, tau) = settle(spec, dark, ends, (total, sigma, tau));
        let key = (direction, total, tau.to_bits(), ends.map(f32::to_bits));
        if settled.contains(&key) {
            return None;
        }
        settled.push(key);
        let fit = refine(spec, dark, ends, (total, sigma, tau));
        let strong = fit.cost < spec.strong_cost && fit.margin >= STRONG_MARGIN;
        let clear = fit.cost < max_cost && fit.margin >= min_margin || strong;
        let rescored = spec.whole_residual > 0. && fit.cost < RESCORE_MAX_COST;
        if !clear && !rescored {
            return None;
        }
        if spec.quiet > 0. {
            let (short, short_edge) = spec.short_quiet;
            let share = if fit.values.len() <= short {
                short_edge
            } else {
                spec.quiet_edge
            };
            let [light, full] = levels[direction];
            if !quiet_zones(
                dark,
                fit.geometry,
                share.mul_add(full - light, light),
                spec.quiet,
            ) {
                return None;
            }
        }
        let accept = |values: &[usize]| (spec.accept)(values, fit.stop, fit.cost);
        let read = clear
            .then(|| accept(&fit.values))
            .flatten()
            .or_else(|| accept(&rescored.then(|| rescore(spec, dark, &fit)).flatten()?))?;
        let ends = forward_ends(
            direction,
            [fit.geometry.at(0.), fit.geometry.at(fit.geometry.modules)],
        );
        Some((Found { read, ends }, fit.cost, total, fit.values.len()))
    };
    let mut reads: Vec<Scored> = gated()
        .take(REFINED_LENGTHS)
        .filter_map(&mut read_at)
        .collect();
    // The whole symbol may not be among the lengths refined: the next length whose
    // ends take in the best read's is refined too.
    let best = reads.iter().min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some(&(Found { ends, .. }, _, modules, _)) = best {
        let pitch = (ends[1] - ends[0]) / usize_f32(modules);
        let wider = gated()
            .skip(REFINED_LENGTHS)
            .find(|&&((_, total, _, _), direction, outer)| {
                total > modules && takes_in(forward_ends(direction, outer), ends, pitch)
            });
        if let Some(read) = wider.and_then(&mut read_at) {
            reads.push(read);
        }
    }
    reads
}

#[cfg(test)]
mod tests {
    use super::Symbology;
    use crate::linear_tables::{C93, C128};
    use crate::numeric::usize_f32;

    const C93_ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";

    /// Bar and space widths of `text` (Code 128 Code Set B, or Code 93), the
    /// first check character (Code 39: first character) offset by `wrong`.
    fn widths(symbology: Symbology, text: &str, wrong: usize) -> Vec<u8> {
        let mut out = Vec::new();
        match symbology {
            Symbology::Code128 => {
                // Code set A for control characters, B otherwise.
                let set_a = text.bytes().any(|c| c < 32);
                let values: Vec<usize> = std::iter::once(if set_a { 103 } else { 104 })
                    .chain(
                        text.bytes()
                            .map(|c| usize::from(if c < 32 { c + 64 } else { c - 32 })),
                    )
                    .collect();
                let sum = values[0]
                    + values
                        .iter()
                        .enumerate()
                        .skip(1)
                        .map(|(i, &v)| i * v)
                        .sum::<usize>();
                for v in values.into_iter().chain([(sum + wrong) % 103]) {
                    out.extend(C128[v].map(|d| d - b'0'));
                }
                out.extend([2, 3, 3, 1, 1, 1, 2]);
            }
            Symbology::Code93 => {
                let mut values: Vec<usize> = text
                    .bytes()
                    .map(|c| C93_ALPHABET.iter().position(|&a| a == c).unwrap())
                    .collect();
                for (cap, offset) in [(20, wrong), (15, 0)] {
                    let sum: usize = values
                        .iter()
                        .rev()
                        .enumerate()
                        .map(|(i, &v)| v * (i % cap + 1))
                        .sum();
                    values.push((sum + offset) % 47);
                }
                for v in std::iter::once(47).chain(values) {
                    out.extend(crate::linear::c93_pattern(C93[v]));
                }
                out.extend([1, 1, 1, 1, 4, 1, 1]);
            }
            Symbology::Code39 => {
                let alphabet = crate::linear::C39_ALPHABET;
                let mut values = vec![43];
                values.extend(
                    text.bytes()
                        .map(|c| alphabet.iter().position(|&a| a == c).unwrap()),
                );
                values[1] = (values[1] + wrong) % 43;
                for v in values {
                    out.extend(super::c39_pattern(v));
                }
                out.extend(&super::c39_pattern(43)[..9]);
            }
            Symbology::Codabar => {
                let alphabet = b"0123456789-$:/.+";
                let mut values = vec![16];
                values.extend(
                    text.bytes()
                        .map(|c| alphabet.iter().position(|&a| a == c).unwrap()),
                );
                values[1] = (values[1] + wrong) % 16;
                for v in values {
                    out.extend(super::codabar_pattern(v));
                }
                out.extend(&super::codabar_pattern(17)[..7]);
            }
            Symbology::Msi => {
                let mut values: Vec<usize> = text.bytes().map(|d| usize::from(d - b'0')).collect();
                values[0] = 10 + (values[0] + wrong) % 10;
                for v in values {
                    out.extend(super::msi_pattern(v));
                }
                out.extend([1, 2, 1]);
            }
            Symbology::Itf => {
                let mut values: Vec<usize> = text
                    .as_bytes()
                    .chunks(2)
                    .map(|p| usize::from(p[0] - b'0') * 10 + usize::from(p[1] - b'0'))
                    .collect();
                values[0] = 100 + (values[0] + wrong) % 100;
                for v in values {
                    out.extend(super::itf_pattern(v));
                }
                out.extend([3, 1, 1]);
            }
        }
        out
    }

    /// Gray levels of a symbol with modules `pitch` pixels wide, blurred, with a
    /// little ripple; and the sample positions of its ends.
    fn profile(widths: &[u8], pitch: f32) -> (Vec<f32>, [f32; 2]) {
        blurred_profile(widths, pitch, 0.8)
    }

    /// Gray levels of bars and spaces `widths` modules of `pitch` samples wide, blurred
    /// by `sigma` samples, and box ends just outside the symbol.
    fn blurred_profile(widths: &[u8], pitch: f32, sigma: f32) -> (Vec<f32>, [f32; 2]) {
        let quiet = 12. * pitch;
        let mut edges = vec![quiet];
        for &w in widths {
            edges.push(edges[edges.len() - 1] + f32::from(w) * pitch);
        }
        let length = crate::numeric::f32_usize((edges[edges.len() - 1] + quiet).ceil());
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
        for (symbology, text, pitch) in [
            (Symbology::Code128, "Tapir-128", 1.15),
            (Symbology::Code128, "small 1px code", 1.0),
            (Symbology::Code128, "x7", 1.4),
            (Symbology::Code93, "TAPIR-93", 1.15),
            (Symbology::Code93, "CODE 93 1PX", 1.0),
            (Symbology::Code39, "TAPIR-39", 1.15),
            (Symbology::Code39, "CODE 39 1PX", 1.0),
            (Symbology::Itf, "12345678", 1.15),
            (Symbology::Itf, "00987654321098", 1.0),
            (Symbology::Codabar, "31117013206375", 1.15),
            (Symbology::Codabar, "40156:$/.+-9", 1.0),
            (Symbology::Msi, "8075213", 1.15),
            (Symbology::Msi, "0115203479866", 1.0),
        ] {
            let (mut gray, ends) = profile(&widths(symbology, text, 0), pitch);
            let found = super::read(symbology, &gray, ends, 1.).expect(text);
            assert_eq!(found.read.text, text);
            assert!(
                (found.ends[0] - ends[0] - 3.).abs() < pitch,
                "{:?}",
                found.ends
            );
            gray.reverse();
            let last = usize_f32(gray.len() - 1);
            let found = super::read(symbology, &gray, [last - ends[1], last - ends[0]], 1.);
            assert_eq!(found.expect(text).read.text, text);
        }
    }

    #[test]
    fn characters_blurred_into_their_neighbours_read_as_a_whole() {
        for (symbology, text, pitch) in [
            (Symbology::Code128, "small 1px code", 1.),
            (Symbology::Code93, "TAPIR-93", 1.2),
            (Symbology::Code93, "PALLET 0042", 2.2),
        ] {
            let (gray, ends) = blurred_profile(&widths(symbology, text, 0), pitch, pitch * 1.2);
            let found = super::read(symbology, &gray, ends, 1.).expect(text);
            assert_eq!(found.read.text, text);
        }
        // With a wrong check character, an inner stretch must not read instead.
        for blur in [1.1, 1.2] {
            let bars = widths(Symbology::Code128, "Tapir-128", 40);
            let (gray, ends) = blurred_profile(&bars, 1., blur);
            assert!(super::read(Symbology::Code128, &gray, ends, 1.).is_none());
        }
    }

    #[test]
    fn blurred_codabar_in_a_box_with_margins_reads() {
        // Paper inside the box sets the light level, so the ends found lie outside
        // the blurred outer bars.
        let pitch = 2.6;
        for text in ["52601815", "11471049", "98682828"] {
            let (gray, ends) = blurred_profile(&widths(Symbology::Codabar, text, 0), pitch, pitch);
            let margin = 8. * pitch;
            let found = super::read(
                Symbology::Codabar,
                &gray,
                [ends[0] - margin, ends[1] + margin],
                0.5,
            )
            .expect(text);
            assert_eq!(found.read.text, text);
        }
    }

    #[test]
    fn code_39_at_three_to_one_and_itf_at_two_to_one_read() {
        for (symbology, text, from, to) in [
            (Symbology::Code39, "TAPIR-39", 2, 3),
            (Symbology::Code39, "CODE 39 1PX", 2, 3),
            (Symbology::Itf, "12345678", 3, 2),
            (Symbology::Itf, "00987654321098", 3, 2),
        ] {
            let widths: Vec<u8> = widths(symbology, text, 0)
                .into_iter()
                .map(|w| if w == from { to } else { w })
                .collect();
            for pitch in [1., 1.15] {
                let (gray, ends) = profile(&widths, pitch);
                let found = super::read(symbology, &gray, ends, 1.).expect(text);
                assert_eq!(found.read.text, text);
            }
        }
    }

    #[test]
    fn blurred_symbols_of_the_other_ratio_read_whole_and_right() {
        // The templates of the usual ratio pass on these with a wrong or a missing
        // character.
        for (symbology, text, from, to, pitch, sigma) in [
            (Symbology::Code39, "QERVIRA", 2, 3, 1.05, 0.8),
            (Symbology::Code39, "HASQEB94HC", 2, 3, 1.05, 0.8),
            (Symbology::Itf, "91996985", 3, 2, 0.9, 0.7),
            (Symbology::Itf, "561318591823", 3, 2, 1.2, 0.9),
        ] {
            let widths: Vec<u8> = widths(symbology, text, 0)
                .into_iter()
                .map(|w| if w == from { to } else { w })
                .collect();
            let (gray, ends) = blurred_profile(&widths, pitch, sigma);
            let found = super::read(symbology, &gray, ends, 1.).expect(text);
            assert_eq!(found.read.text, text);
        }
    }

    #[test]
    fn a_wrong_check_another_symbology_or_a_blank_reads_nothing() {
        for symbology in [Symbology::Code128, Symbology::Code93] {
            let (gray, ends) = profile(&widths(symbology, "TAPIR", 1), 1.15);
            assert!(super::read(symbology, &gray, ends, 1.).is_none());
            assert!(super::read(symbology, &vec![200.; gray.len()], ends, 1.).is_none());
        }
        let all = [
            Symbology::Code128,
            Symbology::Code93,
            Symbology::Code39,
            Symbology::Itf,
            Symbology::Codabar,
            Symbology::Msi,
        ];
        for written in all {
            let text = match written {
                Symbology::Itf => "13572468",
                Symbology::Codabar => "123-456",
                Symbology::Msi => "4071529",
                _ => "TAPIR",
            };
            let (gray, ends) = profile(&widths(written, text, 0), 1.15);
            for read in all.into_iter().filter(|&s| s != written) {
                assert!(
                    super::read(read, &gray, ends, 1.).is_none(),
                    "{written:?} as {read:?}"
                );
            }
        }
        for (symbology, text) in [
            (Symbology::Code39, "TAP"),
            (Symbology::Itf, "1234"),
            (Symbology::Codabar, "123"),
            (Symbology::Msi, "123"),
        ] {
            let (gray, ends) = profile(&widths(symbology, text, 0), 1.15);
            assert!(super::read(symbology, &gray, ends, 1.).is_none());
        }
    }

    #[test]
    fn the_shortest_itf_symbols_need_lighter_quiet_zones() {
        // A gray band in both quiet zones, as blurred bars beyond the spaces around
        // an ITF-like stretch of an EAN symbol leave, stops reads of three pairs only.
        let pitch = 1.2;
        for (text, band, reads) in [
            ("123456", 0., true),
            ("123456", 0.32, false),
            ("12345678", 0.32, true),
        ] {
            let (mut gray, ends) = profile(&widths(Symbology::Itf, text, 0), pitch);
            let symbol = [ends[0] + 3., ends[1] - 3.];
            for (i, value) in gray.iter_mut().enumerate() {
                let x = usize_f32(i) + 0.5;
                let beyond = (symbol[0] - x).max(x - symbol[1]) / pitch;
                if (1.5..=3.).contains(&beyond) {
                    *value -= band * 170.;
                }
            }
            let found = super::read(Symbology::Itf, &gray, ends, 1.);
            assert_eq!(found.is_some(), reads, "{text} {band}");
        }
    }

    #[test]
    fn stop_patterns_inside_a_symbol_give_way_to_the_whole_symbol() {
        // The last pair starts with a wide bar, two narrow elements and a wide space,
        // like the stop and a quiet zone; the six pairs before it fit slightly better.
        let text = "12291190272282";
        let (gray, ends) = profile(&widths(Symbology::Itf, text, 0), 1.);
        let found = super::read(Symbology::Itf, &gray, ends, 1.).expect("read");
        assert_eq!(found.read.text, text);
    }

    #[test]
    fn symbols_under_glare_or_shading_read() {
        // Glare lightens the bars near one end above the paper elsewhere, and shading
        // darkens the spaces near the other end below the bars elsewhere.
        let pitch = 2.4;
        for (symbology, text) in [
            (Symbology::Code128, "Tapir-128"),
            (Symbology::Code39, "TAPIR-39"),
            (Symbology::Itf, "12345678"),
            (Symbology::Codabar, "31117013206375"),
        ] {
            let (gray, ends) = blurred_profile(&widths(symbology, text, 0), pitch, 0.6 * pitch);
            let last = usize_f32(gray.len() - 1);
            let lit = |light: &dyn Fn(f32, f32) -> f32| -> Vec<f32> {
                gray.iter()
                    .enumerate()
                    .map(|(i, &v)| light(v, usize_f32(i) / last).min(255.))
                    .collect()
            };
            let glare = lit(&|v, x| v + 100. * (-((x - 0.8) / 0.18).powi(2)).exp());
            let shade = lit(&|v, x| v * (1. - 0.6 * x));
            for gray in [glare, shade] {
                let found = super::read(symbology, &gray, ends, 0.5).expect(text);
                assert_eq!(found.read.text, text);
            }
        }
    }

    #[test]
    fn code_128_with_control_characters_reads() {
        let text = "\x04TAPIR\t128\x1f";
        let (gray, ends) = profile(&widths(Symbology::Code128, text, 0), 1.2);
        let found = super::read(Symbology::Code128, &gray, ends, 1.).expect("read");
        assert_eq!(found.read.text, text);
    }

    #[test]
    fn code_93_of_more_than_forty_characters_reads() {
        // Full ASCII text of 30 characters may take 60 symbol characters.
        let text = "TAPIRSCAN-93 0123456789 READS LONG CODE 93 SYMBOLS/$+%.";
        let (gray, ends) = blurred_profile(&widths(Symbology::Code93, text, 0), 1.5, 0.5);
        let found = super::read(Symbology::Code93, &gray, ends, 1.).expect("read");
        assert_eq!(found.read.text, text);
    }

    #[test]
    fn wide_modules_read_wide() {
        // Modules of 3.75 pixels, blurred by most of a module to a whole one; with less
        // blur the bars stay apart for the thresholded runs.
        let pitch = 1.5 * super::PITCH[1] / 0.5;
        let (gray, ends) = blurred_profile(
            &widths(Symbology::Code39, "TAPIR-39", 0),
            pitch,
            0.6 * pitch,
        );
        assert!(super::read_wide(Symbology::Code39, &gray, ends, 0.5).is_none());
        for (symbology, text, blur) in [
            (Symbology::Code39, "TAPIR-39", 0.8),
            (Symbology::Code128, "Tapir-128", 1.),
            (Symbology::Itf, "12345678", 1.),
            (Symbology::Codabar, "123-456", 1.),
        ] {
            let (gray, ends) = blurred_profile(&widths(symbology, text, 0), pitch, blur * pitch);
            assert!(super::read(symbology, &gray, ends, 0.5).is_none());
            let found = super::read_wide(symbology, &gray, ends, 0.5).expect(text);
            assert_eq!(found.read.text, text);
            // The box ends lie three samples outside the symbol.
            assert!(
                (found.ends[0] - ends[0] - 3.).abs() < pitch,
                "{:?}",
                found.ends
            );
            assert!(
                (ends[1] - 3. - found.ends[1]).abs() < pitch,
                "{:?}",
                found.ends
            );
        }
    }

    #[test]
    fn plain_backgrounds_keep_their_darkness_and_quiet_zones_stay_light() {
        // A dark background, a light quiet zone and bars that the blur keeps from
        // the paper's level: levels that barely vary leave the plain read alone, a
        // glare that rises along the box does not.
        let bars: Vec<f32> = (0..60)
            .map(|i| if i % 4 < 2 { 60. } else { 170. })
            .collect();
        let flat: Vec<f32> = [vec![50.; 40], vec![220.; 30], bars, vec![220.; 30]].concat();
        assert!(super::darkness(&flat, [35., 125.], 0.5).is_none());
        let gray: Vec<f32> = (0..)
            .zip(&flat)
            .map(|(i, value)| value + 0.4 * usize_f32(i))
            .collect();
        let dark = super::darkness(&gray, [35., 125.], 0.5).expect("varying levels");
        let mean = |range: std::ops::Range<usize>| {
            dark[range.clone()].iter().sum::<f32>() / usize_f32(range.len())
        };
        let (background, quiet, spaces) = (mean(0..30), mean(45..65), mean(100..102));
        assert!(background > 0.8 * mean(73..75), "{background}");
        assert!(quiet.abs() < 0.1 * background, "{quiet}");
        assert!(spaces > 0.2 * background, "{spaces}");
    }
}
