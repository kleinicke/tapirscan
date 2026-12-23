//! Independent run-length decoders. Tables describe standardized symbol patterns;
//! no `ZXing` reader implementation or runtime is used.

use crate::linear_tables::{C39, C93, C128, CODA};

// Format bits as the linear decoders name them; the values come from the
// generated `crate::formats`.
pub const EAN13: u64 = crate::formats::EAN13;
pub const UPCA: u64 = crate::formats::UPCA;
pub const EAN8: u64 = crate::formats::EAN8;
pub const UPCE: u64 = crate::formats::UPCE;
pub const CODE128: u64 = crate::formats::CODE128;
pub const CODE39: u64 = crate::formats::CODE39;
pub const ITF: u64 = crate::formats::ITF;
pub const CODABAR: u64 = crate::formats::CODABAR;
pub const CODE93: u64 = crate::formats::CODE93;
pub const DATABAR: u64 = crate::formats::DATA_BAR;
pub const DATABAR_EXPANDED: u64 = crate::formats::DATA_BAR_EXPANDED;
pub const DATABAR_LIMITED: u64 = crate::formats::DATA_BAR_LIMITED;
pub const MSI_PLESSEY: u64 = crate::formats::MSI_PLESSEY;
pub const INDUSTRIAL25: u64 = crate::formats::INDUSTRIAL25;
pub const IATA25: u64 = crate::formats::IATA25;
pub const MATRIX25: u64 = crate::formats::MATRIX25;
pub const DATALOGIC25: u64 = crate::formats::DATALOGIC25;
pub const TELEPEN: u64 = crate::formats::TELEPEN;
pub const TELEPEN_NUMERIC: u64 = crate::formats::TELEPEN_NUMERIC;
/// Pharmacode has no start or stop: callers select it only for runs in the image's
/// reading direction (see [`pharmacode_direction`]).
pub const PHARMACODE: u64 = crate::formats::PHARMACODE;
pub const CODE11: u64 = crate::formats::CODE11;
pub const KOREA_POST: u64 = crate::formats::KOREA_POST;

/// The opt-in bar codes with no check or only a weak one. Their reads need a
/// third agreeing line.
const UNCHECKED_OPT_IN: [(u64, &str); 7] = [
    (INDUSTRIAL25, "Industrial25"),
    (IATA25, "IATA25"),
    (MATRIX25, "Matrix25"),
    (DATALOGIC25, "Datalogic25"),
    (PHARMACODE, "Pharmacode"),
    (CODE11, "Code11"),
    (KOREA_POST, "KoreaPost"),
];

/// The format bits of [`is_unchecked_opt_in`].
pub const UNCHECKED_OPT_IN_MASK: u64 = {
    let mut mask = 0;
    let mut index = 0;
    while index < UNCHECKED_OPT_IN.len() {
        mask |= UNCHECKED_OPT_IN[index].0;
        index += 1;
    }
    mask
};

/// Whether `format` names an opt-in bar code with no check or only a weak one.
#[must_use]
pub fn is_unchecked_opt_in(format: &str) -> bool {
    UNCHECKED_OPT_IN.iter().any(|&(_, name)| name == format)
}

/// EAN/UPC add-on (supplement) policy, passed beside the format mask.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AddOn {
    /// Report retail symbols without looking for an add-on.
    #[default]
    Ignore,
    /// Attach a confirmed add-on when one follows the symbol.
    Read,
    /// Report retail symbols only with a confirmed add-on.
    Require,
}

/// Whether runs sampled along image direction `(dx, dy)` (y downward) are in
/// Pharmacode reading order. A Pharmacode value depends on the reading direction, which
/// the symbol does not show, so the image defines it: along the diagonal half-plane
/// `dx + dy > 0`, that is left to right for horizontal symbols and top to bottom for
/// vertical ones. Each scan line is read in exactly one direction; the switch lies at
/// symbols read along the 45-degree diagonal from bottom left to top right on the
/// screen (their bars run from top left to bottom right), away from the upright and
/// quarter-turn orientations.
#[must_use]
pub fn pharmacode_direction(dx: f64, dy: f64) -> bool {
    let along = dx + dy;
    along > 0. || (along >= 0. && dx > 0.)
}

pub(crate) const DIGITS: [[u8; 4]; 10] = [
    [3, 2, 1, 1],
    [2, 2, 2, 1],
    [2, 1, 2, 2],
    [1, 4, 1, 1],
    [1, 1, 3, 2],
    [1, 2, 3, 1],
    [1, 1, 1, 4],
    [1, 3, 1, 2],
    [1, 2, 1, 3],
    [3, 1, 1, 2],
];
/// Left-half parity of EAN-13 per leading digit; bit 5 is the first digit, set for G codes.
pub(crate) const PARITY: [u8; 10] = [0, 11, 13, 14, 19, 25, 28, 21, 22, 26];
/// UPC-E parity per check digit (number system 0); bit 5 is the first digit, set for G codes.
pub(crate) const UPC_PARITY: [u8; 10] = [56, 52, 50, 49, 44, 38, 35, 42, 41, 37];
/// EAN-5 parity pattern per check value; bit 4 is the first digit, set for G codes.
pub(crate) const EAN5_PARITY: [u8; 10] = [24, 20, 18, 17, 12, 6, 3, 10, 9, 5];

/// Parity pattern an EAN-2 or EAN-5 supplement of `digits` must show (bit 1 or 4
/// is the first digit, set for G codes); `None` for other lengths.
pub(crate) fn supplement_parity(digits: &[u8]) -> Option<u8> {
    let d: Vec<u32> = digits.iter().map(|&x| u32::from(x)).collect();
    match d.len() {
        2 => u8::try_from((d[0] * 10 + d[1]) % 4).ok(),
        5 => {
            let check = (3 * (d[0] + d[2] + d[4]) + 9 * (d[1] + d[3])) % 10;
            Some(EAN5_PARITY[check as usize])
        }
        _ => None,
    }
}
pub(crate) const C39_ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%*";
/// Smallest module width, in pixels, that the run-length matchers accept.
pub(crate) const MIN_MODULE: f32 = 0.65;
pub(crate) const ITF_DIGITS: [u8; 10] = [6, 17, 9, 24, 5, 20, 12, 3, 18, 10];
pub(crate) const CODA_ALPHABET: &[u8] = b"0123456789-$:/.+ABCD";
/// Codabar start and stop characters in reading order, indexed by
/// `(start - 16) * 4 + stop - 16`.
pub(crate) const CODA_START_STOP: [&str; 16] = [
    "AA", "AB", "AC", "AD", "BA", "BB", "BC", "BD", "CA", "CB", "CC", "CD", "DA", "DB", "DC", "DD",
];
const C93_ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";

/// Whether the last two Code 93 values are the C and K check characters of the
/// values before them (start excluded).
pub(crate) fn code93_checks(values: &[usize]) -> bool {
    let mut values = values.to_vec();
    for cap in [15, 20] {
        let Some(check) = values.pop() else {
            return false;
        };
        let sum = values
            .iter()
            .rev()
            .enumerate()
            .map(|(i, &v)| v * (i % cap + 1))
            .sum::<usize>();
        if sum % 47 != check {
            return false;
        }
    }
    true
}

/// Text of Code 93 data values, the full ASCII shifts resolved.
pub(crate) fn code93_text(values: &[usize]) -> Option<String> {
    let mut out = String::new();
    let mut i = 0;
    while i < values.len() {
        let v = values[i];
        if v < 43 {
            out.push(C93_ALPHABET[v] as char);
        } else {
            let n: usize = *values.get(i + 1)?;
            if !(10..36).contains(&n) {
                return None;
            }
            let letter = b'A' + (n - 10).to_le_bytes()[0];
            let decoded = match v {
                43 => letter - 64,
                44 => match letter {
                    b'A'..=b'E' => letter - 38,
                    b'F'..=b'J' => letter - 11,
                    b'K'..=b'O' => letter + 16,
                    b'P'..=b'T' => letter + 43,
                    b'U' => 0,
                    b'V' => b'@',
                    b'W' => b'`',
                    _ => 127,
                },
                45 => {
                    if letter <= b'O' {
                        letter - 32
                    } else if letter == b'Z' {
                        b':'
                    } else {
                        return None;
                    }
                }
                46 => letter + 32,
                _ => return None,
            };
            out.push(decoded as char);
            i += 1;
        }
        i += 1;
    }
    Some(out)
}

pub(crate) fn c93_pattern(bits: u16) -> [u8; 6] {
    let mut out = [0; 6];
    let mut at = 0;
    let mut old = 1;
    for i in (0..9).rev() {
        let b = (bits >> i) & 1;
        if b != old {
            at += 1;
            old = b;
        }
        out[at] += 1;
    }
    out
}
/// Per-character error accepted without further evidence; the shared bound of the
/// run-length matchers.
const C93_CHARACTER_ERROR: f32 = 0.23;
/// Larger per-character error accepted only inside a symbol that passes both
/// mod-47 checks (C and K): blur, ink spread and perspective accumulate over long
/// symbols, and one marginal character otherwise discards the whole symbol.
const C93_WEAK_CHARACTER_ERROR: f32 = 0.3;
/// Match one Code 93 character. Returns its value, error and whether the match is
/// weak (accepted only inside a symbol that passes both checks). Weak matches are
/// tried only for a character as wide as the previous one (`previous`, pixels).
fn c93_match(r: &[f32], previous: f32) -> Option<(usize, f32, bool)> {
    let mut best = (0, 10.);
    let mut second = 10.;
    for (i, &bits) in C93.iter().enumerate() {
        let e = error(r, &c93_pattern(bits));
        if e < best.1 {
            second = best.1;
            best = (i, e);
        } else {
            second = second.min(e);
        }
    }
    if best.1 < C93_CHARACTER_ERROR && second - best.1 > 0.012 {
        return Some((best.0, best.1, false));
    }
    if !similar_width(r, previous) {
        return None;
    }
    if best.1 < C93_WEAK_CHARACTER_ERROR && second - best.1 > 0.012 {
        return Some((best.0, best.1, true));
    }
    c93_edge_match(r).map(|(v, e)| (v, e, true))
}
/// Whether the six elements at `r` span within a quarter of `previous` pixels: the
/// edge matchers run only where the character pitch continues, not on merged or
/// split runs.
fn similar_width(r: &[f32], previous: f32) -> bool {
    r.len() >= 6 && (r[..6].iter().sum::<f32>() - previous).abs() <= previous * 0.25
}
/// Match by the four sums of adjacent element pairs (edge-to-similar-edge
/// distances). Uniform ink spread widens every bar by as much as it narrows every
/// space, so these sums keep their nominal module counts; the 48 characters have
/// distinct sums.
fn c93_edge_match(r: &[f32]) -> Option<(usize, f32)> {
    let (best, second) = edge_ranked(r, 9, C93.iter().map(|&bits| c93_pattern(bits)))?;
    (best.1 < C93_EDGE_ERROR && second - best.1 > C93_EDGE_MARGIN).then_some(best)
}
/// The best match of the six elements at `r` among six-element `patterns` of
/// `modules` modules each, by the four sums of adjacent elements, with the
/// second-best error. A sum more than three quarters of a module off rules a
/// pattern out.
fn edge_ranked(
    r: &[f32],
    modules: u8,
    patterns: impl Iterator<Item = [u8; 6]>,
) -> Option<((usize, f32), f32)> {
    if r.len() < 6 {
        return None;
    }
    let total: f32 = r[..6].iter().sum();
    let module = total / f32::from(modules);
    if module < MIN_MODULE {
        return None;
    }
    let pairs: [f32; 4] = std::array::from_fn(|i| r[i] + r[i + 1]);
    let mut best = (0, 10f32);
    let mut second = 10f32;
    for (i, p) in patterns.enumerate() {
        let mut e = 0.;
        for (j, &pair) in pairs.iter().enumerate() {
            let d = (pair - f32::from(p[j] + p[j + 1]) * module).abs();
            if d > module * 0.75 {
                e = 10.;
                break;
            }
            e += d;
        }
        let e = e / total;
        if e < best.1 {
            second = best.1;
            best = (i, e);
        } else {
            second = second.min(e);
        }
    }
    Some((best, second))
}
const C93_EDGE_ERROR: f32 = 0.15;
const C93_EDGE_MARGIN: f32 = 0.02;
/// Quiet zone required on both sides of a Code 93 symbol, in modules: less than the
/// specified ten, which the two check characters make safe.
const C93_QUIET_MODULES: f32 = 3.;
fn code93(
    runs: &[f32],
    start_index: usize,
    retain_failed: bool,
    limited: &mut bool,
) -> Option<Read> {
    let module = runs[start_index..start_index + 6].iter().sum::<f32>() / 9.;
    // The fifth element of the start pattern is four modules wide.
    if start_index == 0
        || runs[start_index + 4] < module * 3.
        || (start_index != 1 && !side_quiet(before(runs, start_index), module, C93_QUIET_MODULES))
    {
        return None;
    }
    // Ink spread shifts every edge of the start pattern alike: a near miss is
    // accepted when its spread-corrected fit is close.
    let start = c93_pattern(C93[47]);
    let plain = error(&runs[start_index..], &start);
    if plain > 0.2 && (plain > 0.45 || error_adjusted(&runs[start_index..], &start) > 0.2) {
        return None;
    }
    let mut at = start_index + 6;
    let mut values = Vec::new();
    let mut err = 0.;
    // Characters accepted only by the relaxed or edge matchers rely on both checks
    // and never produce a retained failed-checksum candidate.
    let mut weak = 0usize;
    while at + 7 <= runs.len() && values.len() < 256 {
        // Weak matches only after a spread start or two characters read, and at an
        // unchanged pitch.
        let previous = if values.len() >= 2 || plain > 0.2 {
            runs[at - 6..at].iter().sum::<f32>()
        } else {
            0.
        };
        let (v, e, marginal) = c93_match(&runs[at..], previous)?;
        err += e;
        weak += usize::from(marginal);
        if v == 47 {
            // Perspective changes the module along the symbol: judge the
            // termination bar and trailing quiet zone at the stop character's scale.
            let stop_module = runs[at..at + 6].iter().sum::<f32>() / 9.;
            if values.len() < 3
                || !quiet(
                    runs,
                    start_index,
                    at + 7,
                    module.min(stop_module),
                    C93_QUIET_MODULES,
                )
                || (runs[at + 6] - stop_module).abs() > stop_module * 0.8
            {
                return None;
            }
            let valid = code93_checks(&values);
            values.truncate(values.len().saturating_sub(2));
            if !valid {
                return (retain_failed && weak == 0).then_some(Read {
                    decoded: false,
                    addon: None,
                    codabar_start_stop: None,
                    format: "Code93",
                    text: String::new(),
                    start: start_index,
                    end: at + 7,
                    error: err / crate::numeric::usize_f32(values.len() + 3),
                    gs1: false,
                    reader_initialization: false,
                    linked: false,
                });
            }
            let out = code93_text(&values)?;
            return Some(Read {
                decoded: true,
                addon: None,
                codabar_start_stop: None,
                format: "Code93",
                text: out,
                start: start_index,
                end: at + 7,
                error: err / crate::numeric::usize_f32(values.len() + 3),
                gs1: false,
                reader_initialization: false,
                linked: false,
            });
        }
        values.push(v);
        at += 6;
    }
    *limited |= at + 7 <= runs.len() && values.len() >= 256;
    None
}

#[derive(Debug, Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Decode, GS1, reader-initialization and linkage flags are independent read properties."
)]
pub struct Read {
    pub decoded: bool,
    pub addon: Option<String>,
    /// Codabar start and stop characters (A to D), which `text` omits.
    pub codabar_start_stop: Option<&'static str>,
    pub format: &'static str,
    pub text: String,
    pub start: usize,
    pub end: usize,
    pub error: f32,
    pub gs1: bool,
    /// Code 128 FNC3: the symbol programs the reader instead of carrying data.
    pub reader_initialization: bool,
    /// The GS1 linkage flag of a `DataBar` or GS1-128 symbol: a 2D component belongs to it.
    pub linked: bool,
}

fn error_adjusted(r: &[f32], p: &[u8]) -> f32 {
    if r.len() < p.len() {
        return 10.;
    }
    let sum: f32 = r[..p.len()].iter().sum();
    let units: f32 = p.iter().map(|&x| f32::from(x)).sum();
    let mut module = sum / units;
    if module < MIN_MODULE {
        return 10.;
    }
    // Printing and thresholding can widen every bar while narrowing every
    // space. Even-length patterns preserve their total width under this bias.
    let bias = if p.len().is_multiple_of(2) {
        (r.iter()
            .zip(p)
            .enumerate()
            .map(|(i, (&v, &n))| (v - f32::from(n) * module) * if i % 2 == 0 { 1. } else { -1. })
            .sum::<f32>()
            / crate::numeric::usize_f32(p.len()))
        .clamp(-module * 0.5, module * 0.5)
    } else if p.len() > 1 && p.iter().all(|&x| x == 1) {
        let even = r.iter().take(p.len()).step_by(2).sum::<f32>()
            / crate::numeric::usize_f32(p.len().div_ceil(2));
        let odd = r.iter().skip(1).take(p.len() - 1).step_by(2).sum::<f32>()
            / crate::numeric::usize_f32(p.len() / 2);
        module = f32::midpoint(even, odd);
        ((even - odd) * 0.5).clamp(-module * 0.5, module * 0.5)
    } else {
        0.
    };
    let mut e = bias.abs() * 0.1;
    for (i, (&v, &n)) in r.iter().zip(p).enumerate() {
        let d = (v - f32::from(n) * module - bias * if i % 2 == 0 { 1. } else { -1. }).abs();
        if d > module * 1.0 {
            return 10.;
        }
        e += d;
    }
    e / sum
}
fn error(r: &[f32], p: &[u8]) -> f32 {
    if r.len() < p.len() {
        return 10.;
    }
    let sum: f32 = r[..p.len()].iter().sum();
    let module = sum / p.iter().map(|&x| f32::from(x)).sum::<f32>();
    if module < MIN_MODULE {
        return 10.;
    }
    let mut e = 0.;
    for (&v, &n) in r.iter().zip(p) {
        let d = (v - f32::from(n) * module).abs();
        if d > module {
            return 10.;
        }
        e += d;
    }
    e / sum
}
pub(crate) fn pattern_error(r: &[f32], p: &[u8]) -> f32 {
    error(r, p)
}
/// The digit in four runs, of which the first and third are `wider[0]` modules wider than
/// they should be and the others `wider[1]`.
fn digit(r: &[f32], even: bool, wider: [f32; 2]) -> Option<(u8, f32)> {
    let module = r[..4].iter().sum::<f32>() / 7.;
    let adjusted: [f32; 4] = std::array::from_fn(|i| r[i] - wider[i % 2] * module);
    let sum: f32 = adjusted.iter().sum();
    let adjusted_module = sum / 7.;
    if adjusted_module < MIN_MODULE {
        return None;
    }
    let mut best = (0, 10.);
    let mut second = 10.;
    for (i, p) in DIGITS.iter().enumerate() {
        let mut e = 0.;
        for (j, &value) in adjusted.iter().enumerate() {
            let pattern = p[if even { 3 - j } else { j }];
            let delta = (value - f32::from(pattern) * adjusted_module).abs();
            if delta > adjusted_module {
                e = 10. * sum;
                break;
            }
            e += delta;
        }
        let e = e / sum;
        if e < best.1 {
            second = best.1;
            best = ((i).to_le_bytes()[0], e);
        } else {
            second = second.min(e);
        }
    }
    (best.1 < 0.23 && second - best.1 > 0.012).then_some(best)
}
/// The better reading of the digit in four runs, and whether it is the even one.
fn either_digit(r: &[f32], wider: [f32; 2]) -> Option<((u8, f32), bool)> {
    let [odd, even] = [false, true].map(|even| digit(r, even, wider).map(|digit| (digit, even)));
    match (odd, even) {
        (Some(odd), Some(even)) => Some(if odd.0.1 <= even.0.1 { odd } else { even }),
        (odd, even) => odd.or(even),
    }
}
#[must_use]
pub fn checksum(d: &[u8]) -> bool {
    !d.is_empty()
        && d.iter()
            .rev()
            .enumerate()
            .map(|(i, &v)| v as usize * if i % 2 == 0 { 1 } else { 3 })
            .sum::<usize>()
            % 10
            == 0
}
/// Whether the symbol in runs `start..end` has `min` light modules on both sides, or half a
/// one where the runs end, or is an [`enclosed_symbol`].
fn quiet(r: &[f32], start: usize, end: usize, module: f32, min: f32) -> bool {
    quiet_sides(r, start, end, [module; 2], min) || enclosed_symbol(r, start, end, [module; 2], 0.)
}
/// The same without a trimmed label or a frame. The quiet zones are measured in their own
/// module widths.
fn quiet_sides(r: &[f32], start: usize, end: usize, module: [f32; 2], min: f32) -> bool {
    let least = |at_edge: bool| if at_edge { min.min(0.5) } else { min };
    start > 0
        && r[start - 1] >= module[0] * least(start == 1)
        && r.get(end)
            .is_none_or(|&x| x >= module[1] * least(end + 1 == r.len()))
}
/// Light modules that a label trimmed or framed close to a symbol keeps beside it.
const ENCLOSED_QUIET: f32 = 0.7;
/// Modules, more than any element has, of the dark ground right beyond those, or of the
/// clear paper beyond a line around the symbol.
const ENCLOSING: f32 = 7.;
/// Largest ratio between the margins inside a frame, and between its lines.
const FRAME_RATIO: f32 = 1.6;
/// Runs outwards from a symbol: its quiet zone and the two beyond.
type Outwards = [f32; 3];
pub(crate) fn before(r: &[f32], start: usize) -> Outwards {
    [1, 2, 3].map(|i| start.checked_sub(i).map_or(0., |at| r[at]))
}
pub(crate) fn after(r: &[f32], end: usize) -> Outwards {
    [0, 1, 2].map(|i| r.get(end + i).copied().unwrap_or(0.))
}
/// Whether dark ground follows an [`ENCLOSED_QUIET`] zone.
fn trimmed([quiet, dark, _]: Outwards, module: f32) -> bool {
    quiet >= module * ENCLOSED_QUIET && dark >= module * ENCLOSING
}
/// Whether a line with clear paper beyond follows an [`ENCLOSED_QUIET`] zone.
fn framed([quiet, _, light]: Outwards, module: f32) -> bool {
    quiet >= module * ENCLOSED_QUIET && light >= module * ENCLOSING
}
/// Whether the quiet zone of one side is `min` modules wide, or ends at dark ground or a line.
pub(crate) fn side_quiet(side: Outwards, module: f32, min: f32) -> bool {
    side[0] >= module * min || trimmed(side, module) || framed(side, module)
}
/// Whether the symbol in runs `start..end` is enclosed alike on both sides, with margins of
/// at least `least`. The edge of a shadow over part of a symbol looks so on one side; the
/// outer bars of a symbol cut short look like the lines of an uneven frame.
fn enclosed_symbol(r: &[f32], start: usize, end: usize, module: [f32; 2], least: f32) -> bool {
    let (left, right) = (before(r, start), after(r, end));
    let alike = |i: usize| left[i].max(right[i]) <= left[i].min(right[i]) * FRAME_RATIO;
    left[0].min(right[0]) >= least
        && (trimmed(left, module[0]) && trimmed(right, module[1])
            || framed(left, module[0]) && framed(right, module[1]) && alike(0) && alike(1))
}
/// Light modules, about as many as the widest spaces of two-width symbols, that before dark
/// ground are a margin in any case.
const TRIMMED_QUIET: f32 = 2.5;
/// The least margin of an enclosed symbol whose start and stop patterns occur inside other
/// symbols: wider than its spaces, up to [`TRIMMED_QUIET`]. A symbol covered at both ends by
/// something dark also ends at a light run before dark ground, but at one of its spaces.
fn beyond_spaces(r: &[f32], start: usize, end: usize, module: f32) -> f32 {
    let spaces = r[start + 1..end].iter().step_by(2).copied();
    (spaces.fold(0., f32::max) * 1.15).min(module * TRIMMED_QUIET)
}
/// Whether both quiet zones of the symbol in runs `start..end` lie inside the runs,
/// not cut by the image or crop edge, and are at least `modules` modules wide.
pub(crate) fn full_quiet_zones(
    r: &[f32],
    start: usize,
    end: usize,
    module: f32,
    modules: f32,
) -> bool {
    start > 0
        && r[start - 1] >= module * modules
        && r.get(end).is_some_and(|&q| q >= module * modules)
}
/// Whether a 2 of 5 symbol in runs `start..end` has on each side `modules` light modules or
/// [`TRIMMED_QUIET`] before dark ground, or is enclosed with margins [`beyond_spaces`].
pub(crate) fn clear_margins(
    r: &[f32],
    start: usize,
    end: usize,
    module: f32,
    modules: f32,
) -> bool {
    let clear = |side: Outwards| {
        side[0] >= module * modules || side[0] >= module * TRIMMED_QUIET && trimmed(side, module)
    };
    let least = beyond_spaces(r, start, end, module);
    clear(before(r, start)) && clear(after(r, end))
        || enclosed_symbol(r, start, end, [module; 2], least)
}
fn ean_guards(r: &[f32], s: usize, end: usize, count: usize) -> bool {
    let center_ok = count == 6
        || error_adjusted(&r[s + 3 + (count / 2) * 4..], &[1, 1, 1, 1, 1]).partial_cmp(&0.25)
            != Some(std::cmp::Ordering::Greater);
    let end_start = end - if count == 6 { 6 } else { 3 };
    center_ok
        && error_adjusted(
            &r[end_start..],
            if count == 6 {
                &[1, 1, 1, 1, 1, 1]
            } else {
                &[1, 1, 1]
            },
        )
        .partial_cmp(&0.25)
            != Some(std::cmp::Ordering::Greater)
}
/// The digits before the middle guard bars of an EAN or UPC symbol of `count` digits. They
/// begin with a space, the others with a bar.
const fn left_digits(count: usize) -> usize {
    if count == 8 { 4 } else { 6 }
}
/// The `count` digits of the EAN or UPC symbol from run `s` on, four runs each.
fn ean_digits(r: &[f32], s: usize, count: usize) -> impl Iterator<Item = &[f32]> {
    let left = left_digits(count);
    (0..count).map(move |i| &r[s + 3 + 4 * i + if i < left { 0 } else { 5 }..][..4])
}
/// Blurs tried for a symbol, as the modules by which they widen each run.
const BLURS: [f32; 5] = [0., 0.1, 0.2, 0.3, 0.4];
/// Largest mean misfit of the digits of a blurred symbol.
const BLURRED_MISFIT: f32 = 0.13;
/// How many modules wider than they should be the bars and the spaces of an EAN symbol of
/// `count` digits are, so that all of its digits fit best. Blur squeezes the widths of the
/// runs together, as if all were wider. Spreading ink widens the bars alone, but keeps the
/// distances between edges of one kind: they show each digit, except that 1 and 7, and 2
/// and 8, have the same ones.
fn ean_widening(r: &[f32], s: usize, count: usize) -> [f32; 2] {
    let left = left_digits(count);
    let patterns = |i: usize| {
        let even = count == 12 && i < left;
        let odd = DIGITS.iter().map(|p| p.map(f32::from)).enumerate();
        odd.flat_map(move |(digit, [a, b, c, d])| {
            let even = even.then_some((digit, [d, c, b, a]));
            std::iter::once((digit, [a, b, c, d])).chain(even)
        })
    };
    let side = |i: usize| if i < left { -1. } else { 1. };
    let fit = |blur: f32| {
        let scale = 1. - blur * 4. / 7.;
        let sharp = || {
            ean_digits(r, s, count).enumerate().map(|(i, r)| {
                let module = r.iter().sum::<f32>() / 7.;
                let runs: [f32; 4] = std::array::from_fn(|k| (r[k] / module - blur) / scale);
                (i, runs)
            })
        };
        let (mut spreads, mut known) = ([0.; 12], 0);
        for (i, r) in sharp() {
            let misfit = |p: &[f32; 4]| {
                (r[0] + r[1] - p[0] - p[1]).abs() + (r[1] + r[2] - p[1] - p[2]).abs()
            };
            let telling = patterns(i).filter(|(digit, _)| ![1, 2, 7, 8].contains(digit));
            let best = telling
                .map(|(_, p)| p)
                .min_by(|a, b| misfit(a).total_cmp(&misfit(b)));
            if let Some(p) = best.filter(|p| misfit(p) < 0.5) {
                spreads[known] = side(i) * (r[0] + r[2] - p[0] - p[2]) / 2.;
                known += 1;
            }
        }
        spreads[..known].sort_unstable_by(f32::total_cmp);
        let spread = if known > count / 4 {
            spreads[known / 2]
        } else {
            0.
        };
        let misfits = sharp().map(|(i, r)| {
            let wider = [side(i) * spread, -side(i) * spread];
            let misfit = |p: [f32; 4]| (0..4).map(|k| (r[k] - p[k] - wider[k % 2]).abs()).sum();
            patterns(i).map(|(_, p)| misfit(p)).fold(f32::MAX, f32::min)
        });
        (
            misfits.sum::<f32>(),
            [blur + spread * scale, blur - spread * scale],
        )
    };
    let fits = BLURS.iter().map(|&blur| fit(blur));
    let best = fits.min_by(|a, b| a.0.total_cmp(&b.0));
    best.map_or([0.; 2], |(_, wider)| wider)
}
/// The format and all digits of the symbol from run `s` on, whose bars and spaces are
/// `wider` than they should be, whether its check digit is right, and its mean misfit.
fn ean_text(
    r: &[f32],
    s: usize,
    count: usize,
    mask: u64,
    [bars, spaces]: [f32; 2],
) -> Option<(&'static str, Vec<u8>, bool, f32)> {
    let (mut digits, mut parity, mut error) = (Vec::new(), 0u8, 0.);
    for (i, r) in ean_digits(r, s, count).enumerate() {
        let (value, misfit) = if count != 8 && i < 6 {
            let (digit, even) = either_digit(r, [spaces, bars])?;
            parity = (parity << 1) | u8::from(even);
            digit
        } else {
            let left = i < left_digits(count);
            digit(r, false, if left { [spaces, bars] } else { [bars, spaces] })?
        };
        digits.push(value);
        error += misfit;
    }
    let place = |parities: &[u8], parity: u8| {
        let place = parities.iter().position(|&p| p == parity)?;
        Some(place.to_le_bytes()[0])
    };
    let (format, valid) = match count {
        12 => {
            let first = place(&PARITY, parity)?;
            digits.insert(0, first);
            let valid = checksum(&digits);
            if first == 0 && mask & UPCA != 0 {
                digits.remove(0);
                ("UPCA", valid)
            } else if mask & EAN13 != 0 {
                ("EAN13", valid)
            } else {
                return None;
            }
        }
        8 => ("EAN8", checksum(&digits)),
        _ => {
            let zero = place(&UPC_PARITY, parity).map(|check| (0, check));
            let (system, check) =
                zero.or_else(|| place(&UPC_PARITY, parity ^ 63).map(|check| (1, check)))?;
            digits.insert(0, system);
            digits.push(check);
            ("UPCE", checksum(&expand_upce(&digits)))
        }
    };
    Some((
        format,
        digits,
        valid,
        error / crate::numeric::usize_f32(count),
    ))
}
/// The modules of light that EAN and UPC symbols need on both sides.
const EAN_QUIET: f32 = 4.;
/// The modules of light on the narrower and on the wider side that are enough for EAN-13
/// and UPC-A: their many digits tell them from other codes.
const UNEVEN_QUIET: [f32; 2] = [2.4, 6.];
/// Largest mean misfit of the digits of such a symbol. Parts of ITF and Code 128 symbols
/// that begin or end at a wide space fit worse.
const NARROW_MISFIT: f32 = 0.1;
/// Whether an EAN-13 or UPC-A symbol in runs `s..end` has one narrow and one wide margin.
fn uneven_quiet(r: &[f32], s: usize, end: usize, module: f32) -> bool {
    r.get(end).is_some_and(|after| {
        let stop = r[end - 3..end].iter().sum::<f32>() / 3.;
        let zones = [r[s - 1] / module, after / stop];
        zones[0].min(zones[1]) >= UNEVEN_QUIET[0] && zones[0].max(zones[1]) >= UNEVEN_QUIET[1]
    })
}
fn ean(r: &[f32], s: usize, mask: u64, policy: AddOn, retain_failed: bool) -> Option<Read> {
    let module = r.get(s..s + 3)?.iter().sum::<f32>() / 3.;
    let long = mask & (EAN13 | UPCA) != 0;
    let least = if long { UNEVEN_QUIET[0] } else { EAN_QUIET };
    if s == 0
        || r[s - 1] < module * if s == 1 { 0.5 } else { least }
        || error_adjusted(&r[s..], &[1, 1, 1]) > 0.25
    {
        return None;
    }
    let mut failed = None;
    for (count, formats) in [(12, EAN13 | UPCA), (8, EAN8), (6, UPCE)] {
        let end = s + if count == 6 { 33 } else { count * 4 + 11 };
        if mask & formats == 0 || end > r.len() {
            continue;
        }
        let narrow = !quiet_sides(r, s, end, [module; 2], EAN_QUIET);
        if narrow && !(count == 12 && uneven_quiet(r, s, end, module))
            || !ean_guards(r, s, end, count)
        {
            continue;
        }
        let read = |format, text, addon, error| Read {
            decoded: false,
            addon,
            codabar_start_stop: None,
            format,
            text,
            start: s,
            end,
            error,
            gs1: false,
            reader_initialization: false,
            linked: false,
        };
        let black = f32::midpoint(r[s], r[s + 2]);
        let ink = ((black - r[s + 1]) / (black + r[s + 1])).clamp(-0.45, 0.45);
        // The guard bars show how far the ink spread, unless the symbol is blurred or bent.
        for again in [false, true] {
            let wider = match (again, count) {
                (false, _) => [ink, -ink],
                (true, 6) => [0.; 2],
                (true, _) => ean_widening(r, s, count),
            };
            let Some((format, digits, valid, error)) = ean_text(r, s, count, mask, wider) else {
                continue;
            };
            if narrow && error > NARROW_MISFIT || again && count != 6 && error > BLURRED_MISFIT {
                continue;
            }
            let addon = if valid && policy != AddOn::Ignore {
                ean_addon(r, end, module, wider)
            } else {
                None
            };
            if valid && (policy != AddOn::Require || addon.is_some()) {
                let text = digits.iter().map(|d| char::from(b'0' + d)).collect();
                return Some(Read {
                    decoded: true,
                    ..read(format, text, addon, error)
                });
            }
            // The left half of EAN13 can mimic UPC-E without checksum
            // validation. A genuine trailing quiet zone disambiguates an
            // unread UPC-E candidate from the continuing EAN13 data bars.
            let unambiguous = valid || count != 6 || r.get(end).is_some_and(|&v| v >= module * 7.);
            if retain_failed && failed.is_none() && unambiguous {
                failed = Some(read(format, String::new(), None, error));
            }
        }
    }
    failed
}
fn ean_addon(r: &[f32], base_end: usize, module: f32, [bars, spaces]: [f32; 2]) -> Option<String> {
    let gap = *r.get(base_end)?;
    if !(module * UNEVEN_QUIET[0]..=module * 30.).contains(&gap) {
        return None;
    }
    let s = base_end + 1;
    if s + 13 > r.len() || error(&r[s..], &[1, 1, 2]) > 0.23 {
        return None;
    }
    for count in [5, 2] {
        let end = s + 3 + count * 4 + (count - 1) * 2;
        if end > r.len()
            || (end < r.len() && r[end] < module * if end + 1 == r.len() { 0.5 } else { 4. })
        {
            continue;
        }
        let mut digits = Vec::new();
        let mut parity = 0u8;
        let mut at = s + 3;
        for i in 0..count {
            let Some(((value, _), even)) = either_digit(&r[at..], [spaces, bars]) else {
                break;
            };
            digits.push(value);
            parity = parity * 2 + u8::from(even);
            at += 4;
            if i + 1 < count {
                if error(&r[at..], &[1, 1]) > 0.23 {
                    break;
                }
                at += 2;
            }
        }
        if digits.len() != count {
            continue;
        }
        if supplement_parity(&digits) == Some(parity) {
            return Some(digits.iter().map(|&d| char::from(b'0' + d)).collect());
        }
    }
    None
}
#[must_use]
pub fn expand_upce(d: &[u8]) -> Vec<u8> {
    if d.len() != 8 {
        return vec![];
    }
    let mut out = vec![d[0], d[1], d[2]];
    match d[6] {
        0..=2 => out.extend([d[6], 0, 0, 0, 0, d[3], d[4], d[5]]),
        3 => out.extend([d[3], 0, 0, 0, 0, 0, d[4], d[5]]),
        4 => out.extend([d[3], d[4], 0, 0, 0, 0, 0, d[5]]),
        _ => out.extend([d[3], d[4], d[5], 0, 0, 0, 0, d[6]]),
    }
    out.push(d[7]);
    out
}
fn c128_match(r: &[f32], lo: usize, hi: usize) -> Option<(usize, f32)> {
    c128_ranked(r, lo, hi)
        .and_then(|(best, second)| (best.1 < 0.23 && second - best.1 > 0.012).then_some(best))
}
/// The best width match among patterns `lo..hi` and the second-best error.
fn c128_ranked(r: &[f32], lo: usize, hi: usize) -> Option<((usize, f32), f32)> {
    if r.len() < 6 {
        return None;
    }
    let sum = r[..6].iter().sum::<f32>();
    let module = sum / 11.;
    if module < MIN_MODULE {
        return None;
    }
    // Every six-element Code128 character spans eleven modules. Reuse its
    // scale and four possible element errors instead of recomputing them
    // independently for all 107 patterns.
    let distances: [[f32; 4]; 6] = if lo >= 103 {
        [[0.; 4]; 6]
    } else {
        std::array::from_fn(|j| {
            std::array::from_fn(|n| (r[j] - crate::numeric::usize_f32(n + 1) * module).abs())
        })
    };
    let mut best = (0, 10.);
    let mut second = 10.;
    for (i, p) in C128.iter().enumerate().take(hi).skip(lo) {
        let mut total = 0.;
        let mut valid = true;
        for j in 0..6 {
            let d = if lo >= 103 {
                (r[j] - f32::from(p[j] - b'0') * module).abs()
            } else {
                distances[j][(p[j] - b'1') as usize]
            };
            if d > module {
                valid = false;
                break;
            }
            total += d;
        }
        let e = if valid { total / sum } else { 10. };
        if e < best.1 {
            second = best.1;
            best = (i, e);
        } else {
            second = second.min(e);
        }
    }
    Some((best, second))
}
/// Match by the four sums of adjacent element pairs (edge-to-similar-edge
/// distances, the reference decode of Code 128). Uniform ink spread widens every
/// bar by as much as it narrows every space, so these sums keep their nominal
/// module counts; the 107 patterns have distinct sums.
fn c128_edge_match(r: &[f32], lo: usize, hi: usize) -> Option<(usize, f32)> {
    let ((index, e), second) =
        edge_ranked(r, 11, C128[lo..hi].iter().map(|p| p.map(|b| b - b'0')))?;
    let best = (lo + index, e);
    (best.1 < C128_EDGE_ERROR && second - best.1 > C128_EDGE_MARGIN).then_some(best)
}
const C128_EDGE_ERROR: f32 = 0.12;
const C128_EDGE_MARGIN: f32 = 0.03;
/// The stop pattern `2331112`. With edge-matched characters (`spread`), the bars
/// may be uniformly wider or narrower than the spaces: fit that bias on the first
/// six elements and require the final bar to agree with it.
fn c128_stop(r: &[f32], spread: bool) -> bool {
    const STOP: [u8; 7] = [2, 3, 3, 1, 1, 1, 2];
    if error(r, &STOP) <= 0.23 {
        return true;
    }
    if !spread || r.len() < 7 || error_adjusted(r, &STOP[..6]) > 0.23 {
        return false;
    }
    let module = r[..6].iter().sum::<f32>() / 11.;
    // Bars 2+3+1 and spaces 3+1+1 modules: their difference is one module.
    let bias = (r[0] + r[2] + r[4] - r[1] - r[3] - r[5] - module) / 6.;
    (r[6] - bias - 2. * module).abs() <= module * 0.8
}
fn code128(r: &[f32], s: usize, retain_failed: bool, limited: &mut bool) -> Option<Read> {
    let module = r[s..s + 6].iter().sum::<f32>() / 11.;
    // All start patterns begin with two modules, one and one.
    if s == 0
        || r[s] < module
        || r[s + 1].max(r[s + 2]) > module * 2.
        || (s != 1 && !side_quiet(before(r, s), module, 2.5))
    {
        return None;
    }
    let (best, second) = c128_ranked(&r[s..], 103, 106)?;
    let plain_start = (best.1 < 0.23 && second - best.1 > 0.012).then_some(best);
    let edge_start = plain_start.is_none();
    // Edge-match a start character only for a near miss behind a five-module quiet
    // zone: the fallback would otherwise run at almost every position.
    let (start, mut err) = plain_start.or_else(|| {
        (best.1 < 0.45 && (s == 1 || r[s - 1] >= module * 5.))
            .then(|| c128_edge_match(&r[s..], 103, 106))
            .flatten()
    })?;
    // A start character found only by its edges measures the ink spread: correct
    // every following character by it before the ordinary width match, so only
    // characters that still fail fall back to edge matching.
    let bias = if edge_start {
        let p = C128[start];
        let signed = |i: usize| if i.is_multiple_of(2) { 1. } else { -1. };
        (0..6)
            .map(|i| signed(i) * (r[s + i] - f32::from(p[i] - b'0') * module))
            .sum::<f32>()
            / 6.
    } else {
        0.
    };
    let corrected = |at: usize| -> [f32; 6] {
        std::array::from_fn(|i| r[at + i] - if i.is_multiple_of(2) { bias } else { -bias })
    };
    let mut weak = 0usize;
    let mut at = s + 6;
    let mut values = vec![start];
    while at + 7 <= r.len() && values.len() < 256 {
        let plain = if edge_start {
            c128_match(&corrected(at), 0, 107)
        } else {
            c128_match(&r[at..], 0, 107)
        };
        let (v, e) = plain.or_else(|| {
            weak += 1;
            // Edge-match only inside a symbol with two characters read after the
            // start and an unchanged pitch.
            (values.len() >= 3 && similar_width(&r[at..], r[at - 6..at].iter().sum()))
                .then(|| c128_edge_match(&r[at..], 0, 107))
                .flatten()
        })?;
        err += e;
        if v == 106 {
            if !c128_stop(&r[at..], edge_start || weak > 0)
                || !quiet(r, s, at + 7, module, 2.5)
                || values.len() < 3
                // Edge-matched characters rely on the check; keep them a minority.
                || weak * 4 > values.len()
            {
                return None;
            }
            let check = values.pop()?;
            let valid = (values[0]
                + values
                    .iter()
                    .enumerate()
                    .skip(1)
                    .map(|(i, &n)| i * n)
                    .sum::<usize>())
                % 103
                == check;
            if !valid && (!retain_failed || edge_start || weak > 0) {
                return None;
            }
            let C128Text {
                text,
                gs1,
                reader_initialization,
                linked,
            } = if valid {
                c128_text(&values)?
            } else {
                C128Text::default()
            };
            return Some(Read {
                decoded: valid,
                addon: None,
                codabar_start_stop: None,
                format: "Code128",
                text,
                start: s,
                end: at + 7,
                error: err / crate::numeric::usize_f32(values.len()),
                gs1,
                reader_initialization,
                linked,
            });
        }
        if v >= 103 {
            return None;
        }
        values.push(v);
        at += 6;
    }
    *limited |= at + 7 <= r.len() && values.len() >= 256;
    None
}
/// A read of Code 128 values from the start character up to the check character,
/// which the caller has verified.
pub(crate) fn code128_read(values: &[usize], error: f32) -> Option<Read> {
    let C128Text {
        text,
        gs1,
        reader_initialization,
        linked,
    } = c128_text(values)?;
    Some(Read {
        decoded: true,
        addon: None,
        codabar_start_stop: None,
        format: "Code128",
        text,
        start: 0,
        end: 0,
        error,
        gs1,
        reader_initialization,
        linked,
    })
}
/// What the values of a Code 128 symbol say.
#[derive(Debug, Default, PartialEq)]
struct C128Text {
    text: String,
    /// A leading FNC1.
    gs1: bool,
    /// An FNC3.
    reader_initialization: bool,
    /// GS1 Composite linkage: a code set character before the check character,
    /// which changes nothing in the text (ISO/IEC 24723).
    linked: bool,
}
/// The content of the values up to the check character. FNC2 (message append)
/// is dropped, as by zxing-cpp.
fn c128_text(v: &[usize]) -> Option<C128Text> {
    let mut set = v[0] - 103;
    let mut reader_initialization = false;
    let mut shift = false;
    let mut upper = false;
    let mut upper_once = false;
    let mut out = Vec::new();
    let mut gs1 = false;
    let mut linked = false;
    for (i, &c) in v.iter().enumerate().skip(1) {
        linked = false;
        if set == 2 {
            match c {
                0..=99 => {
                    out.extend([
                        b'0' + (c / 10).to_le_bytes()[0],
                        b'0' + (c % 10).to_le_bytes()[0],
                    ]);
                }
                100 | 101 => {
                    set = usize::from(c == 100);
                    linked = true;
                }
                102 => {
                    if i == 1 {
                        gs1 = true;
                    } else {
                        out.push(29);
                    }
                }
                _ => return None,
            }
            continue;
        }
        let effective = if shift { 1 - set } else { set };
        if c < 96 {
            let x = if effective == 0 && c >= 64 {
                c - 64
            } else {
                c + 32
            };
            out.push((x).to_le_bytes()[0] + if upper ^ upper_once { 128 } else { 0 });
            shift = false;
            upper_once = false;
            continue;
        }
        match c {
            96 => reader_initialization = true,
            97 => {}
            98 => shift = true,
            99 => {
                set = 2;
                linked = true;
            }
            102 => {
                if i == 1 {
                    gs1 = true;
                } else {
                    out.push(29);
                }
            }
            100 | 101 => {
                if (set == 1 && c == 100) || (set == 0 && c == 101) {
                    if upper_once {
                        upper = !upper;
                        upper_once = false;
                    } else {
                        upper_once = true;
                    }
                } else {
                    set = usize::from(c != 101);
                    linked = true;
                }
            }
            _ => return None,
        }
    }
    if shift || upper_once || out.is_empty() {
        return None;
    }
    Some(C128Text {
        text: out.iter().map(|&b| b as char).collect(),
        gs1,
        reader_initialization,
        linked,
    })
}
pub(crate) fn wide_bits(r: &[f32], n: usize, wides: usize) -> Option<(u16, f32)> {
    if r.len() < n {
        return None;
    }
    let mut storage = [0f32; 9];
    let sorted = &mut storage[..n];
    sorted.copy_from_slice(&r[..n]);
    sorted.sort_by(f32::total_cmp);
    wide_bits_sorted(&r[..n], sorted, n, wides)
}
fn wide_bits_sorted(r: &[f32], sorted: &[f32], n: usize, wides: usize) -> Option<(u16, f32)> {
    wide_bits_sorted_ratio(r, sorted, n, wides, 1.45)
}
fn wide_bits_sorted_ratio(
    r: &[f32],
    sorted: &[f32],
    n: usize,
    wides: usize,
    min_ratio: f32,
) -> Option<(u16, f32)> {
    let narrow = sorted[..n - wides].iter().sum::<f32>() / crate::numeric::usize_f32(n - wides);
    let wide = sorted[n - wides..].iter().sum::<f32>() / crate::numeric::usize_f32(wides);
    if narrow < MIN_MODULE || wide / narrow < min_ratio || wide / narrow > 3.8 {
        return None;
    }
    let cut = f32::midpoint(sorted[n - wides - 1], sorted[n - wides]);
    let mut bits = 0;
    let mut e = 0.;
    for &x in &r[..n] {
        let w = x > cut;
        bits = (bits << 1) | u16::from(w);
        let expected = if w { wide } else { narrow };
        if (x - expected).abs() > narrow * 0.9 {
            return None;
        }
        e += (x - expected).abs();
    }
    Some((bits, e / r[..n].iter().sum::<f32>()))
}
/// Smallest measured wide/narrow ratio of a Code 39 character at about one pixel per
/// narrow module: blur and thresholding shrink wide elements towards narrow ones
/// (printed ratio 2 to 3). Tried only when the ordinary 1.45 bound fails; a symbol
/// with such a character must then fit [`code39_dense_model`].
const C39_DENSE_RATIO: f32 = 1.25;
/// A Code 39 character's pattern and error, and whether it needed the dense ratio.
fn code39_bits(r: &[f32; 9]) -> Option<(u16, f32, bool)> {
    if let Some((bits, e)) = wide_bits(r, 9, 3) {
        return Some((bits, e, false));
    }
    let mut sorted = *r;
    sorted.sort_by(f32::total_cmp);
    // Code 39 has no check character: with compressed widths, accept only a
    // clear split between the three wide and six narrow elements.
    let narrow = sorted[..6].iter().sum::<f32>() / 6.;
    let wide = sorted[6..].iter().sum::<f32>() / 3.;
    (sorted[6] - sorted[5] >= (wide - narrow) * C39_DENSE_SPLIT)
        .then(|| wide_bits_sorted_ratio(r, &sorted, 9, 3, C39_DENSE_RATIO))
        .flatten()
        .map(|(bits, e)| (bits, e, true))
}
/// Whether the characters of a Code 39 symbol (`patterns`, from the start character
/// at `start`, with the gain-corrected widths of `adjusted`) fit one narrow/wide
/// model, as a symbol read with the dense ratio must. Widths are taken relative to
/// their character's width, which perspective changes along the symbol. Per color,
/// the wide and narrow means must lie at least [`C39_DENSE_RATIO`] apart, and the
/// midpoint between them must classify every element as its character does, except
/// for at most one element per two characters (noise at about a pixel per module).
/// Each character fit alone could otherwise take its own split, and a blurred
/// character read as another one.
fn code39_dense_model(
    adjusted: impl Fn(usize) -> [f32; 9],
    start: usize,
    patterns: &[u16],
) -> bool {
    let elements = || {
        patterns.iter().enumerate().flat_map(|(k, &bits)| {
            let widths = adjusted(start + 10 * k);
            let total: f32 = widths.iter().sum();
            (0..9).map(move |i| {
                (
                    widths[i] / total,
                    (i % 2) * 2 + usize::from(bits & (256 >> i) != 0),
                )
            })
        })
    };
    let mut sums = [0f32; 4];
    let mut counts = [0f32; 4];
    for (width, class) in elements() {
        sums[class] += width;
        counts[class] += 1.;
    }
    let means: [f32; 4] = std::array::from_fn(|i| sums[i] / counts[i].max(1.));
    let cuts = [
        f32::midpoint(means[0], means[1]),
        f32::midpoint(means[2], means[3]),
    ];
    counts.iter().all(|&c| c > 0.)
        && [0, 2]
            .iter()
            .all(|&i| means[i + 1] >= means[i] * C39_DENSE_RATIO)
        && elements()
            .filter(|&(width, class)| (width > cuts[class / 2]) != (class % 2 == 1))
            .count()
            * 2
            <= patterns.len()
}
/// Required gap between the narrowest wide and the widest narrow element, as a
/// fraction of the wide-narrow difference, for the dense-ratio fallback.
const C39_DENSE_SPLIT: f32 = 0.2;
/// Unchecked Code 39 and Codabar symbols with at most this many data characters
/// need [`SHORT_QUIET_MODULES`] of quiet zone on both sides.
const SHORT_UNCHECKED_CHARACTERS: usize = 2;
/// The quiet zone both specifications require (ten narrow modules).
const SHORT_QUIET_MODULES: f32 = 10.;
/// Quiet zone on both sides of a one-pair ITF and a two- or three-digit MSI Plessey
/// symbol. Labels often print less than ten modules, and these symbols have their
/// own checks of the element widths besides: on synthetic frames fragments of other
/// symbols read as such short symbols only with less than seven modules.
const FEW_DIGITS_QUIET_MODULES: f32 = 7.;
fn code39(r: &[f32], s: usize, limited: &mut bool) -> Option<Read> {
    if r.len() < s + 9 {
        return None;
    }
    // Ink spread widens bars and narrows spaces. Screen the start pattern
    // within each color before estimating that shared additive displacement.
    let start = &r[s..s + 9];
    let black_max = start[0].max(start[2]).max(start[8]);
    let white_max = start[3].max(start[5]).max(start[7]);
    let black_min = start[4].min(start[6]);
    let white_min = start[1];
    if black_max >= black_min || white_max >= white_min {
        return None;
    }
    if black_max.max(white_max) < black_min.min(white_min)
        && let Some(read) = code39_with_gain(r, s, 0., limited)
    {
        return Some(read);
    }
    let black = (start[0] + start[2] + start[8]) / 3.;
    let white = (start[3] + start[5] + start[7]) / 3.;
    let gain = (black - white) * 0.5;
    let narrow = f32::midpoint(black, white);
    if gain.abs() < narrow * 0.1 || gain.abs() > narrow * 0.75 {
        return None;
    }
    code39_with_gain(r, s, gain, limited)
}
/// Quiet zone required on both sides of a Code 39 symbol, in narrow modules (from the
/// narrowest element of its start character). Labels often print less than the
/// specified 10; wide elements inside a symbol are at most 3.
const C39_QUIET_MODULES: f32 = 3.5;
fn code39_with_gain(
    runs: &[f32],
    start_index: usize,
    gain: f32,
    limited: &mut bool,
) -> Option<Read> {
    let adjusted = |at: usize| -> [f32; 9] {
        std::array::from_fn(|i| runs[at + i] - if i % 2 == 0 { gain } else { -gain })
    };
    let start = adjusted(start_index);
    let module = start.iter().copied().fold(f32::INFINITY, f32::min);
    if start_index > 1 && !side_quiet(before(runs, start_index), module, C39_QUIET_MODULES) {
        return None;
    }
    let (p, mut err, mut dense) = code39_bits(&start)?;
    if p != C39[43] {
        return None;
    }
    let mut patterns = vec![p];
    let mut at = start_index + 10;
    let mut out = Vec::new();
    while at + 9 <= runs.len() && out.len() < 128 {
        let (p, e, compressed) = code39_bits(&adjusted(at))?;
        let d = C39.iter().position(|&x| x == p)?;
        err += e;
        dense |= compressed;
        patterns.push(p);
        if d == 43 {
            // An image boundary can crop a quiet zone, but never a guard bar.
            // Interior symbols still require quiet space on both sides.
            let end = at + 9;
            let quiet = |run: f32, at_edge: bool| {
                run >= module * if at_edge { 0.5 } else { C39_QUIET_MODULES }
            };
            let left = start_index == 0 || quiet(runs[start_index - 1], start_index == 1);
            let right = end == runs.len()
                || runs
                    .get(end)
                    .is_some_and(|&v| quiet(v, end + 1 == runs.len()));
            if out.is_empty()
                || !(left && right || enclosed_symbol(runs, start_index, end, [module; 2], 0.))
            {
                return None;
            }
            // One or two characters between guards is also what a misread inside a
            // longer symbol or a crop edge produces: require the full ten-module
            // quiet zones of the specification on both sides, measured in the image.
            if out.len() <= SHORT_UNCHECKED_CHARACTERS
                && !full_quiet_zones(runs, start_index, end, module, SHORT_QUIET_MODULES)
            {
                return None;
            }
            if dense && !code39_dense_model(adjusted, start_index, &patterns) {
                return None;
            }
            return Some(Read {
                decoded: true,
                addon: None,
                codabar_start_stop: None,
                format: "Code39",
                text: String::from_utf8(out).ok()?,
                start: start_index,
                end: at + 9,
                error: err / (1. + crate::numeric::usize_f32((at - start_index) / 10)),
                gs1: false,
                reader_initialization: false,
                linked: false,
            });
        }
        out.push(C39_ALPHABET[d]);
        if at + 9 >= runs.len() || runs[at + 9] > module * 3. {
            return None;
        }
        at += 10;
    }
    *limited |= at + 9 <= runs.len() && out.len() >= 128;
    None
}
/// Quiet zone required on both sides of an ITF symbol, in narrow modules. Labels
/// often print less than the specified 10; wide elements inside a symbol are at most 3.
const ITF_QUIET_MODULES: f32 = 4.;
fn itf(r: &[f32], s: usize, limited: &mut bool) -> Option<Read> {
    let module = r[s..s + 4].iter().sum::<f32>() / 4.;
    if s == 0 || (s != 1 && !side_quiet(before(r, s), module, 2.5)) {
        return None;
    }
    // Ink spread widens every bar and narrows every space (or the reverse). Digits are
    // unaffected (each holds only bars or only spaces), so only the guards need the
    // bias, measured on the start pattern when it fails the plain check.
    let corrected = if error(&r[s..], &[1, 1, 1, 1]) <= 0.18 {
        false
    } else if error_adjusted(&r[s..], &[1, 1, 1, 1]) <= 0.18 {
        true
    } else {
        return None;
    };
    let bias = if corrected {
        (r[s] + r[s + 2] - r[s + 1] - r[s + 3]) / 4.
    } else {
        0.
    };
    let stop = |at: usize| {
        let guard = [r[at] - bias, r[at + 1] + bias, r[at + 2] - bias];
        error(&guard, &[3, 1, 1]) < 0.18 || error(&guard, &[2, 1, 1]) < 0.18
    };
    let mut at = s + 4;
    let mut out = Vec::new();
    let mut err = 0.;
    while at + 3 <= r.len() && out.len() < 80 {
        // A bias-corrected start is weaker evidence: require ITF-6 or longer. A single
        // digit pair needs wider quiet zones.
        let long_enough = if corrected {
            out.len() >= 6
        } else {
            out.len() >= 4
                || (out.len() == 2
                    && full_quiet_zones(r, s, at + 3, module, FEW_DIGITS_QUIET_MODULES))
        };
        // A curved or tilted label foreshortens one end more than the other: measure
        // the trailing quiet zone in the stop pattern's narrow width.
        let end_module = f32::midpoint(r[at + 1], r[at + 2]);
        if long_enough
            && stop(at)
            && (quiet_sides(r, s, at + 3, [module, end_module], ITF_QUIET_MODULES)
                || enclosed_symbol(
                    r,
                    s,
                    at + 3,
                    [module, end_module],
                    beyond_spaces(r, s, at + 3, module),
                ))
        {
            let error = err / crate::numeric::usize_f32(out.len());
            // A quiet zone cut by the edge of the runs is weaker evidence: then no
            // element may leave the model.
            let cut =
                !(r[s - 1] >= module * 7. && r.get(at + 3).is_some_and(|&q| q >= end_module * 7.));
            if !itf_consistent(r, s, &out, cut) || code39_fits_better(r, s, at + 3, error) {
                return None;
            }
            return Some(Read {
                decoded: true,
                addon: None,
                codabar_start_stop: None,
                format: "ITF",
                text: out.iter().map(|d| (b'0' + d) as char).collect(),
                start: s,
                end: at + 3,
                error,
                gs1: false,
                reader_initialization: false,
                linked: false,
            });
        }
        if at + 10 > r.len() {
            return None;
        }
        for parity in 0..2 {
            let seq: [f32; 5] = std::array::from_fn(|i| r[at + 2 * i + parity]);
            let (p, e) = wide_bits(&seq, 5, 2)?;
            out.push((ITF_DIGITS.iter().position(|&x| u16::from(x) == p)?).to_le_bytes()[0]);
            err += e;
        }
        at += 10;
    }
    *limited |= at + 3 <= r.len() && out.len() >= 80;
    None
}
/// Largest ratio of the bars' to the spaces' wide-narrow difference, or the inverse, in
/// a one-pair ITF symbol; real symbols stay within 1.2.
const ITF_PAIR_DIFFERENCE_RATIO: f32 = 1.5;
/// Largest ratio between the narrow widths of the start, the digit pairs and the stop of an
/// ITF symbol of one pair, of up to three, up to five and more. On curved labels or ones seen
/// at an angle, the scale of two pairs stays unknown, and that of a few less certain.
const ITF_SCALE_RATIOS: [f32; 4] = [1.4, 2.2, 1.8, 1.55];
/// ITF has no per-character structure: any ten runs with two wide bars and two wide
/// spaces form a digit pair, so fragments of other symbols can parse as ITF. A real
/// symbol prints every element from one narrow/wide model: fit narrow and wide bar and
/// space widths to the data characters, on one scale ([`level`]). A local print defect (a
/// stain, a stamp over the bars) may move a few elements, at most one per three digit
/// pairs, by more than a narrow module from their class; the others must lie on average
/// within a quarter module. A misparsed Code 39 symbol puts narrow elements into wide
/// classes across the whole symbol, which moves the class means and most of their members.
fn itf_consistent(r: &[f32], s: usize, digits: &[u8], cut: bool) -> bool {
    // Per class: bar narrow, bar wide, space narrow, space wide.
    let mut sums = [0f32; 4];
    let mut counts = [0u8; 4];
    let pairs = digits.len() / 2;
    let r = &level_cells(r, s + 4, 10, pairs);
    let classify = |pair: usize, i: usize| -> [(f32, usize); 2] {
        let at = s + 4 + pair * 10 + 2 * i;
        let bars = ITF_DIGITS[usize::from(digits[2 * pair])];
        let spaces = ITF_DIGITS[usize::from(digits[2 * pair + 1])];
        [
            (r[at], usize::from(bars & (16 >> i) != 0)),
            (r[at + 1], 2 + usize::from(spaces & (16 >> i) != 0)),
        ]
    };
    for pair in 0..pairs {
        for i in 0..5 {
            for (width, class) in classify(pair, i) {
                sums[class] += width;
                counts[class] = counts[class].saturating_add(1);
            }
        }
    }
    let mean: [f32; 4] = std::array::from_fn(|k| sums[k] / f32::from(counts[k].max(1)));
    let narrow = f32::midpoint(mean[0], mean[2]);
    if narrow <= 0. {
        return false;
    }
    // The start and the stop print the same narrow elements.
    let start = r[s..s + 4].iter().sum::<f32>() / 4.;
    let stop = f32::midpoint(r[s + 5 + pairs * 10], r[s + 6 + pairs * 10]);
    let ratio = ITF_SCALE_RATIOS[(pairs / 2).min(3)];
    if start.max(narrow).max(stop) > ratio * start.min(narrow).min(stop) {
        return false;
    }
    // A single pair has few elements per class. Print gain and blur shift bars and
    // spaces by the same amount, so both colors keep one wide-narrow difference.
    let (bars, spaces) = (mean[1] - mean[0], mean[3] - mean[2]);
    if pairs == 1 && bars.max(spaces) > ITF_PAIR_DIFFERENCE_RATIO * bars.min(spaces) {
        return false;
    }
    let mut total = 0f32;
    let mut outliers = 0;
    for pair in 0..pairs {
        for i in 0..5 {
            for (width, class) in classify(pair, i) {
                let deviation = (width - mean[class]).abs();
                if deviation > narrow {
                    outliers += 1;
                } else {
                    total += deviation;
                }
            }
        }
    }
    outliers <= if cut { 0 } else { 1.max(pairs / 3) }
        && total <= narrow * 0.25 * crate::numeric::usize_f32(pairs * 10 - outliers)
}
/// The runs with one scale along a symbol: on a curved label, or one seen at an angle, it
/// changes from end to end. `widths` are those of its characters, relative to what they
/// should be; the first one begins at run `first`, the next `runs` later.
pub(crate) fn level(r: &[f32], first: usize, runs: usize, widths: &[f32]) -> Vec<f32> {
    let scale = smooth_scale(widths);
    let cell = |i: usize| (i.saturating_sub(first) / runs).min(scale.len() - 1);
    r.iter()
        .enumerate()
        .map(|(i, w)| w * scale[cell(i)])
        .collect()
}
/// The same for a symbol of `count` characters that are all equally wide.
pub(crate) fn level_cells(r: &[f32], first: usize, runs: usize, count: usize) -> Vec<f32> {
    let widths = r[first..]
        .chunks(runs)
        .take(count)
        .map(|cell| cell.iter().sum());
    level(r, first, runs, &widths.collect::<Vec<f32>>())
}
/// Factors that bring each character to the mean width along a smooth curve through the
/// characters' widths, which leaves the width errors from one to the next in place: a
/// parabola, a straight line for fewer than five characters, nothing for fewer than three.
fn smooth_scale(widths: &[f32]) -> Vec<f32> {
    let count = crate::numeric::usize_f32(widths.len());
    let mean = widths.iter().sum::<f32>() / count;
    // Orthogonal terms over the characters: 1, x and x² less its mean.
    let line = |i: usize| crate::numeric::usize_f32(i) - (count - 1.) / 2.;
    let bend = |i: usize| line(i) * line(i) - (count * count - 1.) / 12.;
    let share = |term: &dyn Fn(usize) -> f32, least: usize| {
        if widths.len() < least {
            return 0.;
        }
        let terms = || (0..widths.len()).map(term);
        let along: f32 = terms().zip(widths).map(|(t, w)| t * w).sum();
        along / terms().map(|t| t * t).sum::<f32>()
    };
    let (slope, curve) = (share(&line, 3), share(&bend, 5));
    let fit = |i: usize| mean + slope * line(i) + curve * bend(i);
    if (0..widths.len()).any(|i| fit(i) <= 0.) {
        return vec![1.; widths.len()];
    }
    (0..widths.len()).map(|i| mean / fit(i)).collect()
}
/// On overlap prefer the format with more structure. Code 39 characters are nine
/// elements, three of them wide, from a fixed table, separated by a narrow gap; they
/// occupy ten runs, the length of an ITF digit pair. Runs of a Code 39 symbol whose
/// quiet zone was cut off (by a crop or the image edge) can therefore parse as ITF
/// pairs. Reject the ITF read when consecutive Code 39 characters span all but at
/// most one of its pairs and fit their widths better than the ITF pairs do.
fn code39_fits_better(r: &[f32], s: usize, end: usize, itf_error: f32) -> bool {
    let pairs = (end - s - 7) / 10;
    let character = |p: usize| -> Option<f32> {
        let (bits, e) = wide_bits(r.get(p..p + 10)?, 9, 3)?;
        if !C39.contains(&bits) {
            return None;
        }
        let wide = (0..9)
            .filter(|i| bits & (256 >> i) != 0)
            .map(|i| r[p + i])
            .fold(f32::INFINITY, f32::min);
        (r[p + 9] < wide * 0.75).then_some(e)
    };
    (0..5).any(|phase| {
        let (mut run, mut sum) = (0usize, 0f32);
        let mut p = s + 2 * phase;
        while p + 9 <= end {
            if let Some(e) = character(p) {
                run += 1;
                sum += e;
                if run >= 3.max(pairs.saturating_sub(1))
                    && sum / crate::numeric::usize_f32(run) < itf_error
                {
                    return true;
                }
            } else {
                (run, sum) = (0, 0.);
            }
            p += 10;
        }
        false
    })
}
fn codabar_one(r: &[f32]) -> Option<(usize, f32)> {
    if r.len() < 7 {
        return None;
    }
    let mut sorted = [0f32; 7];
    sorted.copy_from_slice(&r[..7]);
    sorted.sort_by(f32::total_cmp);
    let mut best = None;
    for wides in [2, 3] {
        if let Some((bits, e)) = wide_bits_sorted(r, &sorted, 7, wides)
            && let Some(i) = CODA.iter().position(|&p| u16::from(p) == bits)
            && best.is_none_or(|(_, old)| e < old)
        {
            best = Some((i, e));
        }
    }
    best
}
/// Quiet zone required on both sides of a Codabar symbol, in narrow modules (from the
/// narrowest element of its start character). Labels often print less than the
/// specified 10; wide elements inside a symbol are at most 3.
const CODABAR_QUIET_MODULES: f32 = 3.5;
/// The [`level`] runs of the Codabar symbol of `characters` from bar `s` on. Characters have
/// two or three wide elements.
fn codabar_level(r: &[f32], s: usize, characters: &[usize]) -> Vec<f32> {
    let cells = || {
        characters
            .iter()
            .zip(r[s..].chunks(8).map(|cell| &cell[..7]))
    };
    let mut sums = [0f32; 2];
    let mut counts = [0f32; 2];
    for (&character, cell) in cells() {
        for (i, width) in cell.iter().enumerate() {
            let wide = usize::from(CODA[character] & (64 >> i) != 0);
            sums[wide] += width;
            counts[wide] += 1.;
        }
    }
    let ratio = sums[1] * counts[0] / (counts[1] * sums[0]);
    let widths = cells().map(|(&character, cell)| {
        let wide = |i: usize| CODA[character] & (64 >> i) != 0;
        let nominal = (0..7).map(|i| if wide(i) { ratio } else { 1. });
        cell.iter().sum::<f32>() / nominal.sum::<f32>()
    });
    level(r, s, 8, &widths.collect::<Vec<f32>>())
}
fn codabar(r: &[f32], s: usize, limited: &mut bool) -> Option<Read> {
    let one = codabar_one;
    let module = r[s..s + 7].iter().copied().fold(f32::INFINITY, f32::min);
    // The start patterns have a narrow first and a wide fourth element.
    if s == 0
        || r[s] >= r[s + 3]
        || (s != 1 && !side_quiet(before(r, s), module, CODABAR_QUIET_MODULES))
    {
        return None;
    }
    let (first, mut err) = one(&r[s..])?;
    if first < 16 {
        return None;
    }
    let mut at = s + 8;
    let mut out = Vec::new();
    let mut characters = vec![first];
    while at + 7 <= r.len() && out.len() < 128 {
        let (c, e) = one(&r[at..])?;
        err += e;
        characters.push(c);
        if c >= 16 {
            if out.is_empty() {
                return None;
            }
            // A checkless reader must fit one physical narrow/wide model
            // across the complete symbol. Independent per-character fits can
            // otherwise reinterpret a short fragment of another symbology.
            let r = &codabar_level(r, s, &characters);
            let elements = || {
                characters
                    .iter()
                    .enumerate()
                    .flat_map(move |(index, &character)| {
                        (0..7).map(move |element| {
                            let wide = usize::from(CODA[character] & (1 << (6 - element)) != 0);
                            (r[s + index * 8 + element], (element % 2) * 2 + wide)
                        })
                    })
            };
            let (sums, means, deviation) = two_width_model(elements, &(1.4..=4.1), 0.75)?;
            let global_error = deviation / sums.iter().sum::<f32>();
            let module = f32::midpoint(means[0], means[2]);
            if global_error > 0.19 || !quiet(r, s, at + 7, module, CODABAR_QUIET_MODULES) {
                return None;
            }
            // As for Code 39: a one- or two-character symbol needs full quiet zones.
            if out.len() <= SHORT_UNCHECKED_CHARACTERS
                && !full_quiet_zones(r, s, at + 7, module, SHORT_QUIET_MODULES)
            {
                return None;
            }
            return Some(Read {
                decoded: true,
                addon: None,
                codabar_start_stop: Some(CODA_START_STOP[(first - 16) * 4 + c - 16]),
                format: "Codabar",
                text: String::from_utf8(out).ok()?,
                start: s,
                end: at + 7,
                error: err / (1. + crate::numeric::usize_f32((at - s) / 8)),
                gs1: false,
                reader_initialization: false,
                linked: false,
            });
        }
        out.push(CODA_ALPHABET[c]);
        at += 8;
    }
    *limited |= at + 7 <= r.len() && out.len() >= 128;
    None
}

/// One narrow/wide model for a whole symbol of `elements` (width and class: narrow
/// bar 0, wide bar 1, narrow space 2, wide space 3), in symbol order. Returns the
/// class sums, the class means and the total distance of the elements from their
/// class means; `None` when a class is empty, a wide/narrow mean ratio lies outside
/// `ratio`, or an element lies further than `deviation` times its color's narrow
/// mean (at least [`MIN_MODULE`]) from its class mean.
fn two_width_model<I: Iterator<Item = (f32, usize)>>(
    elements: impl Fn() -> I,
    ratio: &std::ops::RangeInclusive<f32>,
    deviation: f32,
) -> Option<([f32; 4], [f32; 4], f32)> {
    let mut sums = [0f32; 4];
    let mut counts = [0usize; 4];
    for (width, class) in elements() {
        sums[class] += width;
        counts[class] += 1;
    }
    if counts.contains(&0) {
        return None;
    }
    let means: [f32; 4] = std::array::from_fn(|i| sums[i] / crate::numeric::usize_f32(counts[i]));
    if [0, 2]
        .iter()
        .any(|&i| !ratio.contains(&(means[i + 1] / means[i])))
    {
        return None;
    }
    let mut total = 0.;
    for (width, class) in elements() {
        let distance = (width - means[class]).abs();
        if distance > (means[class & !1] * deviation).max(MIN_MODULE) {
            return None;
        }
        total += distance;
    }
    Some((sums, means, total))
}

/// Quiet zone required on both sides of an MSI Plessey symbol, in modules. Labels
/// often print less than the specified 12; the widest element inside a symbol is 2.
const MSI_QUIET_MODULES: f32 = 3.;
/// Accepted wide/narrow ratio of the bar and space class means: nominally 2, with
/// allowance for print gain and blur.
const MSI_WIDE_NARROW_RATIO: std::ops::RangeInclusive<f32> = 1.4..=3.5;
/// Largest distance of one element from its class mean, in narrow widths.
const MSI_ELEMENT_DEVIATION: f32 = 0.7;
/// Largest mean deviation per unit of symbol width: Codabar allows 0.19, a code
/// without per-character redundancy less.
const MSI_MEAN_DEVIATION: f32 = 0.17;
/// MSI Plessey symbols with fewer digits need [`FEW_DIGITS_QUIET_MODULES`] of quiet
/// zone on both sides, and of [`SHORT_QUIET_MODULES`] with one digit: a few pairs
/// between two wide spaces of another symbol also parse.
const MSI_SHORT_DIGITS: usize = 4;
/// MSI Plessey: each bit is one bar/space pair of three modules, a wide bar
/// (2:1) for 1 and a narrow bar (1:2) for 0. A 1 starts the symbol; four bits
/// per digit follow, most significant first; a 0 pair and a narrow bar stop it.
/// The symbology has no per-character redundancy, and many labels print no check
/// digit, so the reader requires quiet zones on both sides and one narrow/wide model
/// for all pairs instead; a check digit, if any, is returned with the data.
fn msi(r: &[f32], s: usize, limited: &mut bool) -> Option<Read> {
    let pair = |at: usize| -> Option<bool> {
        let (bar, space) = (*r.get(at)?, *r.get(at + 1)?);
        // Nominally 1/3 or 2/3; at three pixels per module one pixel of print
        // gain moves a pair close to 1/2. The two-width model below checks
        // that the classified elements cluster.
        let fraction = bar / (bar + space);
        if (0.15..=0.47).contains(&fraction) {
            Some(false)
        } else if (0.53..=0.85).contains(&fraction) {
            Some(true)
        } else {
            None
        }
    };
    if pair(s) != Some(true) {
        return None;
    }
    let module = (r[s] + r[s + 1]) / 3.;
    // Unlike checked symbologies, a symbol cut by the image or crop edge is not
    // accepted: any '1' pair inside a symbol looks like a start.
    // The caller only tries starts after a quiet-zone run (`s > 0`).
    if s == 0 || !side_quiet(before(r, s), module, MSI_QUIET_MODULES) {
        return None;
    }
    let mut digits = Vec::new();
    let mut at = s + 2;
    let mut width = r[s] + r[s + 1];
    while at + 3 <= r.len() && digits.len() < 64 {
        // On a curved label the scale changes along the symbol: at the scale of a narrow
        // start, a wide space further on looks like a quiet zone.
        let modules = [module, width / 3.];
        let after = after(r, at + 3);
        let stop_quiet = r[s - 1] >= module * MSI_QUIET_MODULES
            && after[0] >= modules[1] * MSI_QUIET_MODULES
            || side_quiet(after, modules[1], MSI_QUIET_MODULES)
                && enclosed_symbol(r, s, at + 3, modules, beyond_spaces(r, s, at + 3, module));
        let quiet_enough = || match digits.len() {
            0 => false,
            1 => full_quiet_zones(r, s, at + 3, module, SHORT_QUIET_MODULES),
            n if n < MSI_SHORT_DIGITS => {
                full_quiet_zones(r, s, at + 3, module, FEW_DIGITS_QUIET_MODULES)
            }
            _ => true,
        };
        if stop_quiet && pair(at) == Some(false) && quiet_enough() {
            let bar = r[at + 2];
            let narrow = r[at];
            if (bar - narrow).abs() > narrow.max(module) * 0.6 {
                return None;
            }
            return msi_finish(r, s, at + 3, &digits);
        }
        let mut value = 0u8;
        for bit in 0..4 {
            let i = at + bit * 2;
            let one = pair(i)?;
            let w = r[i] + *r.get(i + 1)?;
            // Adjacent pairs share a printing scale; a jump marks another symbol.
            if (w - width).abs() > width * 0.35 {
                return None;
            }
            width = w;
            value = value * 2 + u8::from(one);
        }
        if value > 9 {
            return None;
        }
        digits.push(value);
        at += 8;
    }
    *limited |= at + 3 <= r.len() && digits.len() >= 64;
    None
}
fn msi_finish(r: &[f32], s: usize, end: usize, digits: &[u8]) -> Option<Read> {
    // One physical model: narrow and wide bars and spaces each cluster, as in
    // Codabar, so pairs from unrelated bars cannot combine into a symbol.
    let mut bits = vec![true];
    for &d in digits {
        bits.extend((0..4).rev().map(|b| d & (1 << b) != 0));
    }
    bits.push(false);
    let r = &level_cells(r, s, 2, bits.len());
    let elements = || {
        bits.iter().enumerate().flat_map(|(i, &one)| {
            [
                (r[s + 2 * i], usize::from(one)),
                (r[s + 2 * i + 1], 2 + usize::from(!one)),
            ]
        })
    };
    let (_, _, deviation) =
        two_width_model(elements, &MSI_WIDE_NARROW_RATIO, MSI_ELEMENT_DEVIATION)?;
    let total: f32 = r[s..end - 1].iter().sum();
    if deviation / total > MSI_MEAN_DEVIATION {
        return None;
    }
    Some(Read {
        decoded: true,
        addon: None,
        codabar_start_stop: None,
        format: "MSIPlessey",
        text: digits.iter().map(|&d| char::from(b'0' + d)).collect(),
        start: s,
        end,
        error: deviation / total,
        gs1: false,
        reader_initialization: false,
        linked: false,
    })
}

/// The first read at `s` of the selected opt-in bar codes with no check or only a weak one.
fn unchecked_opt_in(r: &[f32], s: usize, mask: u64, limited: &mut bool) -> Option<Read> {
    type Reader = fn(&[f32], usize, &mut bool) -> Option<Read>;
    const READERS: [(u64, Reader); 8] = [
        (MSI_PLESSEY, msi),
        (INDUSTRIAL25, crate::industrial25::decode),
        (IATA25, crate::two_of_five::iata),
        (MATRIX25, crate::two_of_five::matrix),
        (DATALOGIC25, crate::two_of_five::datalogic),
        (CODE11, crate::code11::decode),
        (KOREA_POST, |r, s, _| crate::korea_post::decode(r, s)),
        (PHARMACODE, |r, s, _| crate::pharmacode::decode(r, s)),
    ];
    READERS
        .iter()
        .filter(|(bit, _)| mask & bit != 0)
        .find_map(|(_, read)| read(r, s, limited))
}

#[must_use]
pub fn decode(r: &[f32], first_black: bool, mask: u64) -> Vec<Read> {
    decode_impl(r, first_black, mask, AddOn::Ignore, false, &mut false)
}
/// `decoded: false` denotes a structurally parsed symbol with a failed checksum.
/// The image scanner requires repeated spatial evidence before retaining it.
#[must_use]
pub(crate) fn decode_candidates(
    r: &[f32],
    first_black: bool,
    mask: u64,
    add_on: AddOn,
    limited: &mut bool,
) -> Vec<Read> {
    decode_impl(r, first_black, mask, add_on, true, limited)
}
fn decode_impl(
    r: &[f32],
    first_black: bool,
    mask: u64,
    add_on: AddOn,
    retain_failed: bool,
    limited: &mut bool,
) -> Vec<Read> {
    let mut out = Vec::new();
    let mut s = usize::from(!first_black);
    let minimum_runs = if mask & !15 == 0 {
        if mask & UPCE != 0 {
            33
        } else if mask & EAN8 != 0 {
            43
        } else {
            59
        }
    } else if mask & PHARMACODE != 0 {
        // The shortest Pharmacode: its bars and the spaces between them.
        crate::pharmacode::MIN_BARS * 2 - 1
    } else if mask & MSI_PLESSEY != 0 {
        // A one-digit MSI Plessey symbol: start, four bits, stop and the quiet zone.
        14
    } else {
        16
    };
    while s + minimum_runs <= r.len() {
        // GS1 DataBar has no required quiet zone; its finder and checksum
        // validate starts even when the first white guard touches the image edge.
        // The first bar is a module wide, or two.
        let plain = s > 0 && (s == 1 || r[s - 1] >= r[s] * 2.);
        let quiet = plain || s > 0 && side_quiet(before(r, s), r[s], 2.);
        let mut found = None;
        let mut failed = None;
        let mut accepted = |read: Option<Read>| {
            if read.as_ref().is_some_and(|r| !r.decoded) {
                if failed.is_none() {
                    failed = read;
                }
                None
            } else {
                read
            }
        };
        if plain && mask & crate::formats::RETAIL_MASK != 0 {
            found = accepted(ean(r, s, mask, add_on, retain_failed));
        }
        if found.is_none() && mask & CODE128 != 0 {
            found = accepted(code128(r, s, retain_failed, limited));
        }
        if (quiet || s == 0) && found.is_none() && mask & CODE39 != 0 {
            found = code39(r, s, limited);
        }
        if quiet && found.is_none() && mask & CODE93 != 0 {
            found = accepted(code93(r, s, retain_failed, limited));
        }
        if found.is_none() && mask & DATABAR_EXPANDED != 0 {
            found = crate::expanded::decode(r, s);
        }
        if found.is_none() && mask & DATABAR != 0 {
            found = crate::databar::decode(r, s);
        }
        if found.is_none() && mask & DATABAR_LIMITED != 0 {
            found = crate::databar_limited::decode(r, s);
        }
        if quiet && found.is_none() && mask & ITF != 0 {
            found = itf(r, s, limited);
        }
        if quiet && found.is_none() && mask & CODABAR != 0 {
            found = codabar(r, s, limited);
        }
        if quiet && found.is_none() && mask & (TELEPEN | TELEPEN_NUMERIC) != 0 {
            found = crate::telepen::decode(r, s, mask & TELEPEN_NUMERIC != 0, limited);
        }
        if s > 0 && found.is_none() {
            // These start with a wide bar and check their own quiet zone.
            let wide_start = MSI_PLESSEY | INDUSTRIAL25 | MATRIX25;
            let mask = if quiet { mask } else { mask & wide_start };
            found = unchecked_opt_in(r, s, mask, limited);
        }
        if let Some(read) = found {
            s = read.end;
            if (s % 2 == 0) != first_black {
                s += 1;
            }
            out.push(read);
        } else {
            if let Some(read) = failed {
                out.push(read);
            }
            s += 2;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide_bits_reference(r: &[f32], n: usize, wides: usize) -> Option<(u16, f32)> {
        if r.len() < n {
            return None;
        }
        let mut storage = [0f32; 9];
        let sorted = &mut storage[..n];
        sorted.copy_from_slice(&r[..n]);
        sorted.sort_by(f32::total_cmp);
        let narrow = sorted[..n - wides].iter().sum::<f32>() / crate::numeric::usize_f32(n - wides);
        let wide = sorted[n - wides..].iter().sum::<f32>() / crate::numeric::usize_f32(wides);
        if narrow < 0.65 || wide / narrow < 1.45 || wide / narrow > 3.8 {
            return None;
        }
        let cut = f32::midpoint(sorted[n - wides - 1], sorted[n - wides]);
        let mut bits = 0;
        let mut e = 0.;
        for &x in &r[..n] {
            let w = x > cut;
            bits = (bits << 1) | u16::from(w);
            let expected = if w { wide } else { narrow };
            if (x - expected).abs() > narrow * 0.9 {
                return None;
            }
            e += (x - expected).abs();
        }
        Some((bits, e / r[..n].iter().sum::<f32>()))
    }

    fn codabar_one_reference(r: &[f32]) -> Option<(usize, f32)> {
        let mut best = None;
        for wides in [2, 3] {
            if let Some((bits, e)) = wide_bits_reference(r, 7, wides)
                && let Some(i) = CODA.iter().position(|&p| u16::from(p) == bits)
                && best.is_none_or(|(_, old)| e < old)
            {
                best = Some((i, e));
            }
        }
        best
    }

    #[test]
    fn shared_wide_sort_matches_original_at_boundaries_and_random_inputs() {
        let boundary_inputs = [
            [0.65, 0.65, 0.65, 0.65, 0.95, 0.95, 0.95, 0.95, 0.95],
            [0.64, 0.65, 0.66, 0.94, 0.95, 0.96, 1.45, 1.46, 1.47],
            [1., 1., 1., 1., 1., 1., 1., 3.8, 3.8],
        ];
        for input in boundary_inputs {
            for &(n, wides) in &[(5, 2), (7, 2), (7, 3), (9, 3)] {
                let actual = wide_bits(&input, n, wides).map(|(b, e)| (b, e.to_bits()));
                let expected = wide_bits_reference(&input, n, wides).map(|(b, e)| (b, e.to_bits()));
                assert_eq!(actual, expected);
            }
            assert_eq!(
                codabar_one(&input[..7]).map(|(i, e)| (i, e.to_bits())),
                codabar_one_reference(&input[..7]).map(|(i, e)| (i, e.to_bits()))
            );
        }
        let mut seed = 1u32;
        for _ in 0..2000 {
            let mut input = [0f32; 9];
            for x in &mut input {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *x = f32::from(u16::try_from(seed % 1000).unwrap()) / 100.;
            }
            for &(n, wides) in &[(5, 2), (7, 2), (7, 3), (9, 3)] {
                let actual = wide_bits(&input, n, wides).map(|(b, e)| (b, e.to_bits()));
                let expected = wide_bits_reference(&input, n, wides).map(|(b, e)| (b, e.to_bits()));
                assert_eq!(actual, expected);
            }
            assert_eq!(
                codabar_one(&input[..7]).map(|(i, e)| (i, e.to_bits())),
                codabar_one_reference(&input[..7]).map(|(i, e)| (i, e.to_bits()))
            );
        }
    }

    #[test]
    fn code39_cropped_quiet_zones_keep_guards_and_interior_checks() {
        let mut runs = Vec::new();
        for &c in b"*TEST-SHEET*" {
            if !runs.is_empty() {
                runs.push(2.);
            }
            let pattern = C39[C39_ALPHABET.iter().position(|&v| v == c).unwrap()];
            runs.extend(
                (0..9)
                    .rev()
                    .map(|bit| if pattern & (1 << bit) == 0 { 2. } else { 5. }),
            );
        }
        let reads = decode(&runs, true, CODE39);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "TEST-SHEET");
        assert!(decode(&runs[2..], true, CODE39).is_empty());
        assert!(decode(&runs[..runs.len() - 2], true, CODE39).is_empty());
        let mut clutter = vec![4., 1.];
        clutter.extend_from_slice(&runs);
        assert!(decode(&clutter, true, CODE39).is_empty());
        runs.extend([1., 4.]);
        assert!(decode(&runs, true, CODE39).is_empty());
    }
    #[test]
    fn long_code128_reports_cap_without_losing_short_reads() {
        for count in [20, 252, 256] {
            let mut values = vec![104];
            values.extend(std::iter::repeat_n(33, count));
            let check = (104 + (1..=count).map(|i| i * 33).sum::<usize>()) % 103;
            values.push(check);
            let mut runs = vec![10];
            for value in values {
                runs.extend(C128[value].map(|v| usize::from(v - b'0')));
            }
            runs.extend([2, 3, 3, 1, 1, 1, 2, 10]);
            let (image, w, h) = checksum_scene(&runs);
            let result = crate::scan(&image, w, h, CODE128, 0);
            assert_eq!(result.unfinished, count == 256);
            if count < 256 {
                assert_eq!(result.barcodes.len(), 2);
                assert!(result.barcodes.iter().all(|b| b.text == "A".repeat(count)));
            } else {
                assert!(result.barcodes.is_empty());
            }
        }
    }
    fn checksum_scene(runs: &[usize]) -> (Vec<u8>, usize, usize) {
        let width = runs.iter().sum::<usize>() * 3;
        let height = 180;
        let mut image = vec![255; width * height];
        let mut x = 0;
        for (index, &length) in runs.iter().enumerate() {
            let end = x + length * 3;
            if index % 2 == 1 {
                for y in (20..65).chain(110..155) {
                    image[y * width + x..y * width + end].fill(0);
                }
            }
            x = end;
        }
        (image, width, height)
    }
    #[test]
    fn unread_linear_regions_keep_distinct_instances() {
        let mut ean = vec![10, 1, 1, 1];
        for digit in [1, 2, 3, 4] {
            ean.extend(DIGITS[digit].map(usize::from));
        }
        ean.extend([1, 1, 1, 1, 1]);
        for digit in [5, 6, 7, 1] {
            ean.extend(DIGITS[digit].map(usize::from));
        }
        ean.extend([1, 1, 1, 10]);
        let mut ean_required = ean.clone();
        ean_required[37..41].copy_from_slice(&DIGITS[0].map(usize::from));
        let mut code128 = vec![10];
        let mut upce = vec![10, 1, 1, 1];
        for (i, digit) in [4, 2, 1, 0, 0, 0].into_iter().enumerate() {
            let mut pattern = DIGITS[digit];
            if UPC_PARITY[6] & (1 << (5 - i)) != 0 {
                pattern.reverse();
            }
            upce.extend(pattern.map(usize::from));
        }
        upce.extend([1, 1, 1, 1, 1, 1, 10]);
        for value in [104, 33, 34, 35, 0] {
            code128.extend(C128[value].map(|v| (v - b'0') as usize));
        }
        code128.extend([2, 3, 3, 1, 1, 1, 2, 10]);
        let mut code93 = vec![10];
        for value in [47, 10, 11, 12, 17, 21, 47] {
            code93.extend(c93_pattern(C93[value]).map(usize::from));
        }
        code93.extend([1, 10]);
        for (runs, mask, add_on, format) in [
            (ean, EAN8, AddOn::Ignore, "EAN8"),
            (ean_required, EAN8, AddOn::Require, "EAN8"),
            (upce, UPCE, AddOn::Ignore, "UPCE"),
            (code128, CODE128, AddOn::Ignore, "Code128"),
            (code93, CODE93, AddOn::Ignore, "Code93"),
        ] {
            assert!(
                decode_impl(
                    &runs
                        .iter()
                        .map(|&r| crate::numeric::usize_f32(r))
                        .collect::<Vec<_>>(),
                    false,
                    mask,
                    add_on,
                    false,
                    &mut false
                )
                .is_empty()
            );
            let (image, w, h) = checksum_scene(&runs);
            let mut images = crate::binarization::Images::new(&image, w, h);
            let result = crate::scan_with_images(
                &image,
                w,
                h,
                crate::Request {
                    mask,
                    add_on,
                    effort: 1,
                    mode: crate::DetectorMode::Scanner(1),
                },
                &mut images,
            );
            assert!(result.barcodes.is_empty(), "{format}");
            assert_eq!(result.regions.len(), 2, "{format}");
            assert!(
                result
                    .regions
                    .iter()
                    .all(|r| r.format == format && r.text.is_empty())
            );
        }
    }
    #[test]
    fn upce_expansion() {
        assert_eq!(
            expand_upce(&[0, 4, 2, 1, 0, 0, 0, 7]),
            vec![0, 4, 2, 0, 0, 0, 0, 0, 1, 0, 0, 7]
        );
        assert!(checksum(&expand_upce(&[0, 4, 2, 1, 0, 0, 0, 7])));
    }
    #[test]
    fn code128_switches() {
        let read = |text: &str, gs1, reader_initialization| C128Text {
            text: text.into(),
            gs1,
            reader_initialization,
            linked: false,
        };
        assert_eq!(
            c128_text(&[105, 12, 34, 100, 33, 34]).unwrap().text,
            "1234AB"
        );
        assert_eq!(
            c128_text(&[104, 102, 33, 102, 34]).unwrap(),
            read("A\u{1d}B", true, false)
        );
        // FNC3 marks reader initialization anywhere in sets A and B; FNC2 is dropped.
        assert_eq!(
            c128_text(&[104, 96, 33, 34]).unwrap(),
            read("AB", false, true)
        );
        assert_eq!(
            c128_text(&[103, 33, 96, 34]).unwrap(),
            read("AB", false, true)
        );
        assert_eq!(
            c128_text(&[104, 97, 33, 34]).unwrap(),
            read("AB", false, false)
        );
        // A code set character before the check character links a GS1
        // Composite component: from set B to C, and from set C to A or B.
        assert!(c128_text(&[104, 102, 33, 99]).unwrap().linked);
        assert!(c128_text(&[105, 102, 12, 101]).unwrap().linked);
        assert!(c128_text(&[105, 102, 12, 100]).unwrap().linked);
        assert!(!c128_text(&[105, 102, 12, 100, 33]).unwrap().linked);
        // In set C, 96 and 97 are digit pairs.
        assert_eq!(c128_text(&[105, 96, 97]).unwrap().text, "9697");
        // A symbol of only function characters carries no data.
        assert!(c128_text(&[104, 96, 97]).is_none());
    }
    #[test]
    fn rejects_short_noise() {
        assert!(decode(&[1.; 100], false, 511).is_empty());
    }
    fn msi_runs(text: &str, module: f32, bleed: f32) -> Vec<f32> {
        let pair = |one: bool| {
            if one {
                [2. * module + bleed, module - bleed]
            } else {
                [module + bleed, 2. * module - bleed]
            }
        };
        let mut runs = vec![20. * module];
        runs.extend(pair(true));
        for digit in text.bytes().map(|b| b - b'0') {
            for bit in (0..4).rev() {
                runs.extend(pair(digit & (1 << bit) != 0));
            }
        }
        runs.extend(pair(false));
        runs.extend([module + bleed, 20. * module]);
        runs
    }
    #[test]
    fn msi_plessey_reads_symbols_with_and_without_a_check_digit() {
        for (text, module, bleed) in [
            ("1234566", 2., 0.),
            ("1234567", 2., 0.),
            ("2837", 3., 0.3),
            ("12345674", 3., 0.6),
            ("00000", 1.5, -0.3),
            ("9876543210987658", 2.5, 0.4),
        ] {
            let reads = decode(&msi_runs(text, module, bleed), false, MSI_PLESSEY);
            assert_eq!(reads.len(), 1, "{text}");
            assert_eq!(
                (reads[0].format, reads[0].text.as_str()),
                ("MSIPlessey", text)
            );
        }
        // Belgian CNK (BinaryEye #493): one pixel of gain at three pixels per module.
        let cnk = [
            82., 6., 4., 3., 7., 3., 8., 2., 8., 3., 7., 3., 8., 2., 8., 3., 6., 7., 4., 2., 8.,
            2., 8., 3., 8., 2., 8., 2., 8., 6., 4., 3., 8., 2., 8., 3., 7., 6., 5., 5., 4., 6., 4.,
            3., 7., 6., 4., 3., 8., 2., 8., 2., 8., 7., 3., 3., 8., 6., 4., 3., 7., 6., 4., 3., 7.,
            6., 4., 3., 8., 2., 49.,
        ];
        let reads = decode(&cnk, false, MSI_PLESSEY);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "01047455");
        // A symbol of two or three digits needs seven modules of quiet zone on both
        // sides, of one digit ten; an unselected format reads nothing.
        for (text, quiet, reads) in [
            ("7", 20., true),
            ("7", 16., false),
            ("125", 16., true),
            ("125", 12., false),
        ] {
            let mut runs = msi_runs(text, 2., 0.);
            let last = runs.len() - 1;
            (runs[0], runs[last]) = (quiet, quiet);
            let read = decode(&runs, false, MSI_PLESSEY);
            assert_eq!(read.first().map(|r| r.text.as_str()), reads.then_some(text));
        }
        assert!(decode(&msi_runs("1234566", 2., 0.), false, 511).is_empty());
        // Without three light modules before it the start pair is not a symbol
        // boundary; with them it is, though its wide bar is two modules.
        let mut crowded = vec![20., 2.];
        crowded.extend(msi_runs("1234566", 2., 0.));
        crowded[2] = 5.;
        assert!(decode(&crowded, false, MSI_PLESSEY).is_empty());
        crowded[2] = 6.;
        assert_eq!(decode(&crowded, false, MSI_PLESSEY)[0].text, "1234566");
    }
    /// The runs with a scale that goes from 1 to `end` along them.
    fn stretched(runs: &[f32], end: f32) -> Vec<f32> {
        let total: f32 = runs.iter().sum();
        let mut at = 0.;
        runs.iter()
            .map(|&run| {
                let scale = 1. + (end - 1.) * (at + run / 2.) / total;
                at += run;
                run * scale
            })
            .collect()
    }
    #[test]
    fn a_label_seen_at_an_angle_is_read_to_its_end() {
        use crate::formats::{DATALOGIC25, IATA25, INDUSTRIAL25, MATRIX25};
        use crate::{industrial25, pharmacode, two_of_five};
        // At an end scale of 2 the last wide spaces are as wide as a quiet zone at the
        // scale of the start, and at one of 0.4 the last wide elements as wide as its
        // narrow ones.
        for text in [
            "12345674",
            "80008000",
            "10203040",
            "90000009",
            "12345678901231",
        ] {
            for end in [2., 0.4] {
                for (format, name, runs) in [
                    (MSI_PLESSEY, "MSIPlessey", msi_runs(text, 3., 0.)),
                    (ITF, "ITF", itf_tests::itf_runs(text, 3., 2.5, 0.)),
                    (
                        CODABAR,
                        "Codabar",
                        symbol_tests::codabar_runs(format!("A{text}B").as_bytes(), 36.),
                    ),
                    (
                        INDUSTRIAL25,
                        "Industrial25",
                        industrial25::tests::runs(text, 3., 3., 0.),
                    ),
                    (
                        IATA25,
                        "IATA25",
                        two_of_five::tests::runs(text, IATA25, 3., 0.),
                    ),
                    (
                        MATRIX25,
                        "Matrix25",
                        two_of_five::tests::runs(text, MATRIX25, 3., 0.),
                    ),
                    (
                        DATALOGIC25,
                        "Datalogic25",
                        two_of_five::tests::runs(text, DATALOGIC25, 3., 0.),
                    ),
                ] {
                    let reads = decode(&stretched(&runs, end), false, format);
                    assert_eq!(reads.len(), 1, "{name} {text} {end}");
                    assert_eq!((reads[0].format, reads[0].text.as_str()), (name, text));
                }
            }
        }
        // The scale along two digit pairs is unknown.
        for end in [2., 0.5] {
            let runs = stretched(&itf_tests::itf_runs("9294", 3., 2.5, 0.), end);
            let reads = decode(&runs, false, ITF);
            assert_eq!(reads.len(), 1, "{end}");
            assert_eq!(reads[0].text, "9294");
        }
        // The bars of short IATA symbols are no Pharmacode.
        for text in ["8", "38"] {
            for end in [2., 1.5, 1., 0.6] {
                let runs = stretched(&two_of_five::tests::runs(text, IATA25, 3., 0.), end);
                let reads = decode(&runs, false, crate::formats::PHARMACODE);
                assert!(reads.is_empty(), "{text} {end}");
            }
        }
        for value in [1234, 12345, 131_069] {
            for end in [1.5, 0.6] {
                let runs = stretched(&pharmacode::tests::runs(value, 3., 0.), end);
                let reads = decode(&runs, false, crate::formats::PHARMACODE);
                assert_eq!(reads.len(), 1, "{value} {end}");
                assert_eq!(reads[0].text, value.to_string());
            }
        }
    }
    #[test]
    fn a_symbol_covered_at_both_ends_is_not_read() {
        use crate::formats::{DATALOGIC25, IATA25, INDUSTRIAL25, MATRIX25};
        // The wide spaces of the ITF symbols are narrower than `TRIMMED_QUIET`.
        let formats = ITF | MSI_PLESSEY | INDUSTRIAL25 | IATA25 | MATRIX25 | DATALOGIC25;
        for text in ["9713651715908264", "7664116420315532"] {
            for runs in [
                msi_runs(text, 3., 0.),
                itf_tests::itf_runs(text, 3., 2.2, 0.),
                crate::industrial25::tests::runs(text, 3., 2.5, 0.),
                crate::two_of_five::tests::runs(text, IATA25, 3., 0.),
            ] {
                // Something dark ends at a space on either side.
                for start in (2..runs.len() / 2).step_by(2) {
                    for end in (runs.len() / 2 + 1..runs.len() - 2).filter(|end| end % 2 == 0) {
                        let covered = [&[90., 60.], &runs[start..=end], &[60., 90.]].concat();
                        let reads = decode(&covered, false, formats);
                        assert!(reads.is_empty(), "{start}..{end}: {reads:?}");
                    }
                }
            }
        }
    }
    #[test]
    fn msi_plessey_rejects_other_symbologies_and_noise() {
        let mut state = 0x5eed_u32;
        for _ in 0..20_000 {
            let mut runs = vec![40.];
            runs.extend((0..60).map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                1. + f32::from(state.to_be_bytes()[0] % 4)
            }));
            runs.push(40.);
            assert!(decode(&runs, false, MSI_PLESSEY).is_empty());
        }
        let mut code39 = vec![20.];
        for &c in b"*CODE39*" {
            let bits = C39[C39_ALPHABET.iter().position(|&x| x == c).unwrap()];
            code39.extend(
                (0..9)
                    .rev()
                    .map(|i| if bits & (1 << i) != 0 { 6. } else { 2. }),
            );
            code39.push(2.);
        }
        code39.push(20.);
        assert!(decode(&code39, false, MSI_PLESSEY).is_empty());
    }
    #[test]
    fn ean_guards_are_checked_before_digit_work() {
        let mut runs = vec![1.; 70];
        assert!(ean_guards(&runs, 0, 59, 12));
        runs[27] = 10.;
        assert!(!ean_guards(&runs, 0, 59, 12));

        let mut upce = vec![1.; 40];
        assert!(ean_guards(&upce, 0, 33, 6));
        upce[27] = 10.;
        assert!(!ean_guards(&upce, 0, 33, 6));
    }

    /// The runs of an EAN or UPC symbol: its left digits with whether each is even, and
    /// its right digits, between quiet zones of ten modules.
    fn ean_runs(left: &[(usize, bool)], right: &[usize]) -> Vec<f32> {
        let mut runs = vec![10., 1., 1., 1.];
        for &(digit, even) in left {
            let mut pattern = DIGITS[digit];
            if even {
                pattern.reverse();
            }
            runs.extend(pattern.map(f32::from));
        }
        runs.extend([1.; 5]);
        for &digit in right {
            runs.extend(DIGITS[digit].map(f32::from));
        }
        // UPC-E ends right after its left digits, with three bars.
        runs.extend(if right.is_empty() {
            &[1.][..]
        } else {
            &[1.; 3]
        });
        runs.push(10.);
        runs
    }
    fn ean13_runs(text: &str) -> Vec<f32> {
        let digits: Vec<usize> = text.bytes().map(|b| usize::from(b - b'0')).collect();
        let parity = PARITY[digits[0]];
        let left: Vec<_> = (0..6)
            .map(|i| (digits[i + 1], parity & (1 << (5 - i)) != 0))
            .collect();
        ean_runs(&left, &digits[7..])
    }
    fn ean8_runs(left: [usize; 4], right: [usize; 4]) -> Vec<f32> {
        ean_runs(&left.map(|digit| (digit, false)), &right)
    }
    /// Runs as blur of `blur` modules and ink spreading by `ink` modules leave them.
    fn printed(runs: &[f32], blur: f32, ink: f32) -> Vec<f32> {
        let run = |(i, &r): (usize, &f32)| {
            r * (1. - blur * 4. / 7.) + blur + if i % 2 == 1 { ink } else { -ink }
        };
        runs.iter().enumerate().map(run).collect()
    }
    fn ean_reads(runs: &[f32], mask: u64) -> Option<(&'static str, String, bool)> {
        ean(runs, 1, mask, AddOn::Ignore, true).map(|r| (r.format, r.text, r.decoded))
    }

    #[test]
    fn ean_symbols_of_all_lengths_are_read() {
        let upce: Vec<_> = [4, 2, 1, 0, 0, 0]
            .into_iter()
            .enumerate()
            .map(|(i, digit)| (digit, UPC_PARITY[7] & (1 << (5 - i)) != 0))
            .collect();
        for (runs, mask, format, text) in [
            (ean13_runs("4006381333931"), EAN13, "EAN13", "4006381333931"),
            (ean13_runs("0036000291452"), EAN13, "EAN13", "0036000291452"),
            (ean13_runs("0036000291452"), UPCA, "UPCA", "036000291452"),
            (
                ean13_runs("0036000291452"),
                EAN13 | UPCA,
                "UPCA",
                "036000291452",
            ),
            (
                ean8_runs([5, 5, 1, 2], [3, 4, 5, 7]),
                EAN8,
                "EAN8",
                "55123457",
            ),
            (ean_runs(&upce, &[]), UPCE, "UPCE", "04210007"),
        ] {
            for ink in [-0.3, 0., 0.3] {
                assert_eq!(
                    ean_reads(&printed(&runs, 0., ink), mask),
                    Some((format, text.to_owned(), true)),
                    "ink {ink}"
                );
            }
        }
        assert_eq!(
            ean_reads(&ean13_runs("4006381333931"), UPCA | EAN8 | UPCE),
            None
        );
        // A wrong check digit is reported without a text, and only when asked for.
        let invalid = ean8_runs([5, 5, 1, 2], [3, 4, 5, 0]);
        assert_eq!(
            ean_reads(&invalid, EAN8),
            Some(("EAN8", String::new(), false))
        );
        assert!(ean(&invalid, 1, EAN8, AddOn::Ignore, false).is_none());
    }
    #[test]
    fn blurred_ean13_symbols_are_read_whatever_their_guard_bars_show() {
        // Enough of their digits are not 1, 2, 7 or 8, which do not show the ink.
        for text in ["4006381333931", "9780306406157", "5901234123457"] {
            let runs = ean13_runs(text);
            for blur in [0., 0.1, 0.2, 0.3] {
                for ink in [-0.3, -0.15, 0., 0.15, 0.3] {
                    let mut runs = printed(&runs, blur, ink);
                    // Bars that say nothing about the spread of the ink.
                    runs[1..4].fill(1.);
                    assert_eq!(
                        ean_reads(&runs, EAN13),
                        Some(("EAN13", text.to_owned(), true)),
                        "blur {blur}, ink {ink}"
                    );
                }
            }
        }
    }
    #[test]
    fn blurred_ean8_symbols_are_read() {
        for (left, right, text) in [
            ([5, 5, 1, 2], [3, 4, 5, 7], "55123457"),
            ([9, 6, 3, 8], [5, 0, 7, 4], "96385074"),
        ] {
            for blur in [0., 0.15, 0.3] {
                for ink in [-0.2, 0., 0.2] {
                    let mut runs = printed(&ean8_runs(left, right), blur, ink);
                    runs[1..4].fill(1.);
                    assert_eq!(
                        ean_reads(&runs, EAN8),
                        Some(("EAN8", text.to_owned(), true)),
                        "blur {blur}, ink {ink}"
                    );
                }
            }
        }
    }
    #[test]
    fn upce_symbols_of_both_number_systems_are_read() {
        let symbol = |digits: [usize; 6], parity: u8| {
            let digits = digits.into_iter().enumerate();
            let left: Vec<_> = digits
                .map(|(i, digit)| (digit, parity & (1 << (5 - i)) != 0))
                .collect();
            ean_runs(&left, &[])
        };
        for (parity, text) in [
            (UPC_PARITY[7], "04210007"),
            (UPC_PARITY[4] ^ 63, "14210004"),
        ] {
            let runs = symbol([4, 2, 1, 0, 0, 0], parity);
            assert_eq!(
                ean_reads(&runs, UPCE),
                Some(("UPCE", text.to_owned(), true))
            );
        }
        // With a wrong check digit, six digits may be the first half of an EAN-13 unless
        // a wide margin follows them.
        let mut wrong = symbol([4, 2, 1, 0, 0, 1], UPC_PARITY[7]);
        let unread = Some(("UPCE", String::new(), false));
        assert_eq!(ean_reads(&wrong, UPCE), unread);
        *wrong.last_mut().unwrap() = 6.;
        assert_eq!(ean_reads(&wrong, UPCE), None);
    }
    #[test]
    fn add_ons_are_read_behind_a_narrow_gap_and_after_blur() {
        let symbol = ean13_runs("4006381333931");
        // The add-on 12: guard, even or odd digits by its value modulo four, separator.
        let mut addon = vec![1., 1., 2.];
        addon.extend(DIGITS[1].map(f32::from));
        addon.extend([1., 1.]);
        addon.extend(DIGITS[2].map(f32::from));
        for (gap, blur) in [(9., 0.), (3., 0.), (9., 0.25)] {
            let mut runs = symbol.clone();
            *runs.last_mut().unwrap() = gap;
            runs.extend(&addon);
            runs.push(10.);
            let mut runs = printed(&runs, blur, 0.);
            if blur > 0. {
                runs[1..4].fill(1.);
            }
            let read = ean(&runs, 1, EAN13, AddOn::Require, false).expect("a read");
            assert_eq!(read.addon.as_deref(), Some("12"), "gap {gap}, blur {blur}");
        }
        assert!(ean(&symbol, 1, EAN13, AddOn::Require, false).is_none());
    }
    #[test]
    fn a_margin_cut_by_the_edge_of_the_image_is_enough_beside_a_full_one() {
        for (before, after, read) in [(0.6, 10., true), (10., 0.6, true), (0.4, 10., false)] {
            let mut runs = ean13_runs("4006381333931");
            runs[0] = before;
            *runs.last_mut().unwrap() = after;
            assert_eq!(ean_reads(&runs, EAN13).is_some(), read, "{before}, {after}");
        }
    }
    #[test]
    fn only_long_ean_symbols_may_have_one_narrow_quiet_zone() {
        let long = ean13_runs("4006381333931");
        let short = ean8_runs([5, 5, 1, 2], [3, 4, 5, 7]);
        for (before, after, read_long, read_short) in [
            (4., 4., true, true),
            (2.5, 6., true, false),
            (6., 2.5, true, false),
            (2.3, 10., false, false),
            (10., 2.3, false, false),
            (3.5, 5.5, false, false),
            (3.5, 3.5, false, false),
        ] {
            for (runs, mask, read) in [(&long, EAN13, read_long), (&short, EAN8, read_short)] {
                let mut runs = runs.clone();
                runs[0] = before;
                *runs.last_mut().unwrap() = after;
                // Neither zone may be cut off by the end of the runs.
                runs.splice(0..0, [5., 5.]);
                runs.push(5.);
                let found = ean(&runs, 3, mask, AddOn::Ignore, false).is_some();
                assert_eq!(found, read, "{before} and {after} modules");
            }
        }
    }
}

#[cfg(test)]
mod itf_tests {
    use super::*;

    pub(super) fn itf_runs(text: &str, module: f32, ratio: f32, spread: f32) -> Vec<f32> {
        let element = |wide: bool, bar: bool| {
            (if wide { ratio } else { 1. }) * module + if bar { spread } else { -spread }
        };
        let mut runs = vec![12. * module];
        for i in 0..4 {
            runs.push(element(false, i % 2 == 0));
        }
        for pair in text.as_bytes().chunks(2) {
            let bars = ITF_DIGITS[usize::from(pair[0] - b'0')];
            let spaces = ITF_DIGITS[usize::from(pair[1] - b'0')];
            for i in 0..5 {
                runs.push(element(bars & (16 >> i) != 0, true));
                runs.push(element(spaces & (16 >> i) != 0, false));
            }
        }
        runs.extend([
            element(true, true),
            element(false, false),
            element(false, true),
        ]);
        runs.push(12. * module);
        runs
    }

    #[test]
    fn clean_itf_is_not_read_as_an_ean13_from_one_of_its_wide_spaces() {
        for (text, module, ratio) in [
            ("99651152967570", 4., 2.5),
            ("84685162268592", 4., 2.5),
            ("23786164658523", 4., 2.5),
            ("29376134698549", 2., 2.5),
            ("12582159558533", 4., 3.),
        ] {
            let runs = itf_runs(text, module, ratio, 0.);
            let reads = decode(&runs, false, EAN13 | UPCA | ITF);
            let found: Vec<_> = reads.iter().map(|r| (r.format, r.text.as_str())).collect();
            assert_eq!(found, [("ITF", text)]);
        }
    }

    #[test]
    fn reads_itf_with_ink_spread_and_a_local_defect() {
        for (text, module, ratio, spread) in [
            ("123456", 2., 2.5, 0.),
            ("00123456789012", 2.5, 3., 0.5),
            ("98765432", 1.5, 2.2, -0.3),
        ] {
            let runs = itf_runs(text, module, ratio, spread);
            let reads = decode(&runs, false, ITF);
            assert_eq!(reads.len(), 1, "{text}");
            assert_eq!(reads[0].text, text);
            // A stain widening one narrow bar halfway to a wide bar is still read.
            let mut stained = runs;
            let narrow_bar = (5..stained.len() - 4)
                .step_by(2)
                .find(|&i| stained[i] < module * 1.5)
                .unwrap();
            stained[narrow_bar] += (ratio - 1.) * module * 0.5;
            assert_eq!(decode(&stained, false, ITF).len(), 1, "{text}");
        }
    }

    #[test]
    fn reads_one_pair_itf_with_wide_quiet_zones_only() {
        let mut runs = itf_runs("47", 2., 2.5, 0.3);
        let last = runs.len() - 1;
        (runs[0], runs[last]) = (14., 14.);
        assert_eq!(decode(&runs, false, ITF)[0].text, "47");
        (runs[0], runs[last]) = (12., 12.);
        assert!(decode(&runs, false, ITF).is_empty());
        // Wide spaces barely wider than narrow ones while the bars keep a wide-narrow
        // ratio of 2.5: two colors of different models, as in a blurred Pharmacode.
        let mut runs = itf_runs("47", 2., 2.5, 0.3);
        let spaces = ITF_DIGITS[7];
        for i in 0..5 {
            if spaces & (16 >> i) != 0 {
                runs[6 + 2 * i] = 3.;
            }
        }
        assert!(decode(&runs, false, ITF).is_empty());
        // Elements twice as wide at the stop as at the start: runs of a symbol
        // foreshortened along a curved label, not a pair of their own.
        let runs = itf_runs("47", 2., 2.5, 0.);
        let total: f32 = runs[1..runs.len() - 1].iter().sum();
        let mut at = 0.;
        let stretched: Vec<f32> = runs
            .iter()
            .enumerate()
            .map(|(i, &run)| {
                if i == 0 || i == runs.len() - 1 {
                    return run * 2.;
                }
                let scale = 1. + (at + run / 2.) / total;
                at += run;
                run * scale
            })
            .collect();
        assert!(decode(&stretched, false, ITF).is_empty());
    }

    #[test]
    fn reads_itf_labels_trimmed_or_framed_close() {
        let symbol = itf_runs("12345678", 2., 2.5, 0.);
        let inner = &symbol[1..symbol.len() - 1];
        let label = |left: [f32; 3], right: [f32; 3]| {
            let runs: Vec<f32> = left
                .into_iter()
                .chain(inner.iter().copied())
                .chain(right)
                .collect();
            decode(&runs, false, ITF)
        };
        // Two and a half light modules on each side, then dark ground, or a line.
        for beyond in [40., 5.] {
            let reads = label([20., beyond, 5.], [5., beyond, 20.]);
            assert_eq!(reads.len(), 1);
            assert_eq!(reads[0].text, "12345678");
            // A symbol covered on both sides ends at one of its spaces.
            assert!(label([20., beyond, 2.], [2., beyond, 20.]).is_empty());
        }
        // A shadow over the start leaves a dark run on one side only, and a narrow bar
        // beyond a short gap may belong to the symbol.
        assert!(label([20., 40., 6.], [24., 2., 20.]).is_empty());
        assert!(label([20., 4., 6.], [6., 40., 20.]).is_empty());
    }

    /// Runs of a Code 39 symbol cut by a crop at random places, starting with the
    /// partial white run the crop leaves.
    fn cut_code39(rnd: &mut impl FnMut() -> f32) -> Vec<f32> {
        let ratio = 2. + rnd();
        let bias = (rnd() - 0.5) * 0.6;
        let noise = rnd() * 0.25;
        let mut text = vec![b'*'];
        let n = 6 + crate::numeric::f32_usize((rnd() * 4.).floor());
        text.extend(
            (0..n).map(|_| C39_ALPHABET[crate::numeric::f32_usize((rnd() * 43.).floor()) % 43]),
        );
        text.push(b'*');
        let mut runs = Vec::new();
        for (k, &c) in text.iter().enumerate() {
            let pattern = C39[C39_ALPHABET.iter().position(|&x| x == c).unwrap()];
            for i in (0..9).rev() {
                let wide = if pattern & (1 << i) != 0 { ratio } else { 1. };
                let ink = if i % 2 == 0 { bias } else { -bias };
                runs.push((wide + ink + (rnd() - 0.5) * noise) * 2.);
            }
            if k + 1 < text.len() {
                runs.push((1. - bias + (rnd() - 0.5) * noise) * 2.);
            }
        }
        let left = 2 * (1 + crate::numeric::f32_usize((rnd() * 11.).floor()));
        let mut out = vec![1. + 8. * rnd()];
        out.extend_from_slice(&runs[left..]);
        out.push(1. + 40. * rnd());
        out
    }

    /// Runs of a Code 39 symbol of 1 to 12 random characters at about a pixel per
    /// narrow module, with wide elements blurred to 1.3 to 1.7 narrow widths and
    /// element noise of up to `noise` / 2 narrow widths, and its value.
    fn dense_code39(rnd: &mut impl FnMut() -> f32, noise: f32) -> (Vec<f32>, String) {
        let n = 1 + crate::numeric::f32_usize(rnd() * 12.);
        let mut text = vec![b'*'];
        text.extend((0..n).map(|_| C39_ALPHABET[crate::numeric::f32_usize(rnd() * 43.) % 43]));
        text.push(b'*');
        let narrow = 1. + rnd() * 0.6;
        let ratio = 1.3 + rnd() * 0.4;
        let mut runs = vec![narrow * 14.];
        for (k, &c) in text.iter().enumerate() {
            let pattern = C39[C39_ALPHABET.iter().position(|&x| x == c).unwrap()];
            for i in (0..9).rev() {
                let width = if pattern & (1 << i) != 0 { ratio } else { 1. } * narrow;
                runs.push((width + (rnd() - 0.5) * noise * narrow).max(0.3));
            }
            if k + 1 < text.len() {
                runs.push((narrow + (rnd() - 0.5) * noise * narrow).max(0.3));
            }
        }
        runs.push(narrow * 14.);
        (
            runs,
            String::from_utf8(text[1..text.len() - 1].to_vec()).unwrap(),
        )
    }

    #[test]
    fn dense_code39_misreads_are_rare() {
        let mut state = 0x77_u32;
        let mut rnd = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f32::from(u16::try_from(state >> 16).unwrap()) / 65536.
        };
        let (mut right, mut wrong) = (0, 0);
        for _ in 0..20_000 {
            let (runs, text) = dense_code39(&mut rnd, 0.6);
            for read in decode(&runs, false, CODE39) {
                if read.text == text {
                    right += 1;
                } else {
                    wrong += 1;
                }
            }
        }
        // Blurred wide elements need the dense ratio; Code 39 has no check
        // character, so the whole-symbol model is what limits substitutions.
        assert!(
            right >= 6_000 && wrong <= 90,
            "{right} read, {wrong} misread"
        );
    }

    #[test]
    fn cut_code39_symbols_rarely_parse_as_itf() {
        let mut state = 0x1234_5678_u32;
        let mut rnd = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f32::from(u16::try_from(state >> 16).unwrap()) / 65535.
        };
        let mut itf = 0;
        for _ in 0..50_000 {
            let runs = cut_code39(&mut rnd);
            itf += decode(&runs, false, ITF | CODE39)
                .iter()
                .filter(|read| read.format == "ITF")
                .count();
        }
        // The narrow/wide model and the Code 39 structure check leave at most 1 in
        // 10,000 of these lines reading as ITF.
        assert!(itf <= 5, "{itf} ITF reads");
    }
}

#[cfg(test)]
mod symbol_tests;
