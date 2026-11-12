//! GS1 `DataBar` (ISO/IEC 24724): Omnidirectional, Stacked, Stacked
//! Omnidirectional, Limited, Expanded and Expanded Stacked.
//!
//! Element widths are generated combinatorially (the standard's `getRSSwidths`
//! enumeration) instead of from stored value tables.

use crate::symbol::{BitMatrix, Linear, SymbolKind};
use crate::{Encoded, Error, Format, Options, Result, Variant, digits, ean, gs1};

/// Omnidirectional and Limited linear height in modules.
const OMNI_HEIGHT: u16 = 33;
const LIMITED_HEIGHT: u16 = 10;
const EXPANDED_HEIGHT: u16 = 34;

pub(crate) fn encode(format: Format, data: &[u8], options: &Options) -> Result<Encoded> {
    match format {
        Format::DataBar => omni(data, options),
        Format::DataBarLimited => limited(data),
        _ => expanded(data, options),
    }
}

/// Binomial coefficient; zero outside `0 <= r <= n`.
fn combins(n: i64, r: i64) -> i64 {
    if r < 0 || r > n {
        return 0;
    }
    let r = r.min(n - r);
    (0..r).fold(1, |acc, i| acc * (n - i) / (i + 1))
}

/// Element widths of the `val`-th combination of `elements` widths summing to
/// `n`, none above `max_width`; `no_narrow` lifts the "contains a one-module
/// element" restriction (`getRSSwidths`).
fn rss_widths(mut val: i64, mut n: i64, elements: i64, max_width: i64, no_narrow: bool) -> Vec<u8> {
    let mut widths = Vec::with_capacity(usize::try_from(elements).unwrap_or(0));
    let mut narrow_mask = 0_u32;
    for bar in 0..elements - 1 {
        let mut width = 1;
        narrow_mask |= 1 << bar;
        let mut sub;
        loop {
            sub = combins(n - width - 1, elements - bar - 2);
            if !no_narrow
                && narrow_mask == 0
                && n - width - (elements - bar - 1) >= elements - bar - 1
            {
                sub -= combins(n - width - (elements - bar), elements - bar - 2);
            }
            if elements - bar - 1 > 1 {
                let mut less = 0;
                let mut largest = n - width - (elements - bar - 2);
                while largest > max_width {
                    less += combins(n - width - largest - 1, elements - bar - 3);
                    largest -= 1;
                }
                sub -= less * (elements - 1 - bar);
            } else if n - width > max_width {
                sub -= 1;
            }
            val -= sub;
            if val < 0 {
                break;
            }
            width += 1;
            narrow_mask &= !(1 << bar);
        }
        val += sub;
        n -= width;
        widths.push(u8::try_from(width).unwrap_or(1));
    }
    widths.push(u8::try_from(n).unwrap_or(1));
    widths
}

fn interleave(odd: &[u8], even: &[u8]) -> Vec<u8> {
    odd.iter().zip(even).flat_map(|(&o, &e)| [o, e]).collect()
}

fn reversed(w: &[u8]) -> impl Iterator<Item = u8> + '_ {
    w.iter().rev().copied()
}

/// 13 or 14 GTIN digits with an optional `(01)` prefix: the 13-digit body and
/// the check digit.
fn gtin(data: &[u8]) -> Result<(u64, u8)> {
    let mut s = data;
    for prefix in [&b"(01)"[..], b"[01]"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest;
        }
    }
    if s.len() == 16 {
        s = s.strip_prefix(b"01").unwrap_or(s);
    }
    let d = digits(s, "DataBar")?;
    if d.len() != 13 && d.len() != 14 {
        return Err(Error::InvalidData(
            "DataBar needs a 13 or 14 digit GTIN".into(),
        ));
    }
    let check = ean::check_digit(&d[..13]);
    if d.len() == 14 && d[13] != check {
        return Err(Error::InvalidData("GTIN check digit is wrong".into()));
    }
    Ok((d[..13].iter().fold(0, |v, &x| v * 10 + u64::from(x)), check))
}

fn gtin_text(value: u64, check: u8) -> String {
    format!("01{value:013}{check}")
}

fn linear(widths: Vec<u8>, height: u16) -> SymbolKind {
    SymbolKind::Linear(Linear::new(widths, height))
}

/// Alternating light/dark modules (starting light) for `widths` that start
/// with a space.
fn modules(widths: &[u8]) -> Vec<bool> {
    let mut out = Vec::new();
    for (i, &w) in widths.iter().enumerate() {
        out.extend(std::iter::repeat_n(i % 2 == 1, usize::from(w)));
    }
    out
}

/// Repeat `row` (as module flags) `times` times into `matrix` from row `y`.
fn put_row(matrix: &mut BitMatrix, y: usize, row: &[bool], times: usize) {
    for dy in 0..times {
        for (x, &dark) in row.iter().enumerate() {
            matrix.set(x, y + dy, dark);
        }
    }
}

// ---------------------------------------------------------------------------
// Omnidirectional, Stacked, Stacked Omnidirectional

const OMNI_FINDERS: [[u8; 5]; 9] = [
    [3, 8, 2, 1, 1],
    [3, 5, 5, 1, 1],
    [3, 3, 7, 1, 1],
    [3, 1, 9, 1, 1],
    [2, 7, 4, 1, 1],
    [2, 5, 6, 1, 1],
    [2, 3, 8, 1, 1],
    [1, 5, 7, 1, 1],
    [1, 3, 9, 1, 1],
];
const OMNI_WEIGHTS: [[u32; 8]; 4] = [
    [1, 3, 9, 27, 2, 6, 18, 54],
    [4, 12, 36, 29, 8, 24, 72, 58],
    [16, 48, 65, 37, 32, 17, 51, 74],
    [64, 34, 23, 69, 49, 68, 46, 59],
];
/// (value base, even-value count, odd modules, widest odd) of the outside
/// groups 0-4 and then the inside groups 5-8.
const OMNI_OUTSIDE: [(i64, i64, i64, i64); 5] = [
    (0, 1, 12, 8),
    (161, 10, 10, 6),
    (961, 34, 8, 4),
    (2015, 70, 6, 3),
    (2715, 126, 4, 1),
];
const OMNI_INSIDE: [(i64, i64, i64, i64); 4] = [
    (0, 4, 5, 2),
    (336, 20, 7, 4),
    (1036, 48, 9, 6),
    (1516, 81, 11, 8),
];

/// The eight element widths of a 16-module data character.
fn omni_character(value: i64, inside: bool) -> Vec<u8> {
    let groups: &[(i64, i64, i64, i64)] = if inside { &OMNI_INSIDE } else { &OMNI_OUTSIDE };
    let &(base, multiplier, odd_sum, odd_max) = groups
        .iter()
        .rev()
        .find(|g| value >= g.0)
        .unwrap_or(&groups[0]);
    let v = value - base;
    let (odd_index, even_index) = if inside {
        (v % multiplier, v / multiplier)
    } else {
        (v / multiplier, v % multiplier)
    };
    let odd = rss_widths(odd_index, odd_sum, 4, odd_max, !inside);
    let even = rss_widths(
        even_index,
        (if inside { 15 } else { 16 }) - odd_sum,
        4,
        9 - odd_max,
        inside,
    );
    interleave(&odd, &even)
}

/// Element widths (starting with the leading space) of one Omnidirectional symbol.
fn omni_elements(value: u64) -> Vec<u8> {
    let (left, right) = (value / 4_537_077, value % 4_537_077);
    let chars: Vec<Vec<u8>> = [left / 1597, left % 1597, right / 1597, right % 1597]
        .iter()
        .enumerate()
        .map(|(i, &v)| omni_character(i64::try_from(v).unwrap_or(0), i % 2 == 1))
        .collect();
    let mut sum: u32 = 0;
    for (c, weights) in chars.iter().zip(&OMNI_WEIGHTS) {
        sum += c
            .iter()
            .zip(weights)
            .map(|(&w, &k)| u32::from(w) * k)
            .sum::<u32>();
    }
    let mut check = sum % 79;
    if check >= 8 {
        check += 1;
    }
    if check >= 72 {
        check += 1;
    }
    let (lf, rf) = ((check / 9) as usize, (check % 9) as usize);
    let mut w = vec![1, 1];
    w.extend(&chars[0]);
    w.extend(OMNI_FINDERS[lf]);
    w.extend(reversed(&chars[1]));
    w.extend(&chars[3]);
    w.extend(reversed(&OMNI_FINDERS[rf]));
    w.extend(reversed(&chars[2]));
    w.extend([1, 1]);
    w
}

/// GTIN value and check digit of an Omnidirectional symbol, which holds 13 digits.
fn omni_value(data: &[u8]) -> Result<(u64, u8)> {
    let (value, check) = gtin(data)?;
    if value >= 10_u64.pow(13) {
        return Err(Error::InvalidData("GTIN out of range".into()));
    }
    Ok((value, check))
}

/// The linear part of a GS1 Composite symbol with an Omnidirectional
/// `DataBar`: the 96 modules (starting with the light leading module) and the
/// text. The linkage flag adds 10^13 to the value.
pub(crate) fn omni_linked(data: &[u8]) -> Result<(Vec<bool>, String)> {
    let (value, check) = omni_value(data)?;
    let elements = omni_elements(value + 10_u64.pow(13));
    Ok((modules(&elements), gtin_text(value, check)))
}

fn omni(data: &[u8], options: &Options) -> Result<Encoded> {
    let (value, check) = omni_value(data)?;
    let text = gtin_text(value, check);
    let elements = omni_elements(value);
    let kind = match options.variant {
        Some(v @ (Variant::Stacked | Variant::StackedOmni)) => {
            let (top, bottom) = stacked_rows(&modules(&elements));
            if v == Variant::Stacked {
                stacked(&top, &bottom)
            } else {
                stacked_omni(&top, &bottom)
            }
        }
        _ => linear(elements[1..].to_vec(), OMNI_HEIGHT),
    };
    Ok((kind, text))
}

/// The two 50-module rows of a Stacked symbol: the first 48 modules and the
/// rest, each with a guard bar and space added at the cut.
pub(crate) fn stacked_rows(modules: &[bool]) -> (Vec<bool>, Vec<bool>) {
    let mut top = modules[..48].to_vec();
    top.extend([true, false]);
    let mut bottom = vec![true, false];
    bottom.extend(&modules[48..]);
    (top, bottom)
}

/// Separator between the two rows of a Stacked symbol.
pub(crate) fn stacked_separator(top: &[bool], bottom: &[bool]) -> Vec<bool> {
    let mut sep = vec![false; 50];
    let mut prev = true;
    for i in 0..50 {
        sep[i] = if top[i] == bottom[i] { !top[i] } else { !prev };
        prev = sep[i];
    }
    for i in (0..4).chain(46..50) {
        sep[i] = false;
    }
    sep
}

/// Two-row Stacked symbol: rows 5 and 7 modules high around a 1-module separator.
fn stacked(top: &[bool], bottom: &[bool]) -> SymbolKind {
    let mut m = BitMatrix::new(50, 13);
    put_row(&mut m, 0, top, 5);
    put_row(&mut m, 5, &stacked_separator(top, bottom), 1);
    put_row(&mut m, 6, bottom, 7);
    SymbolKind::Matrix(m)
}

/// Light and dark modules alternating from the fifth module up to the guard
/// at each end: the checker row between the data rows of a stacked symbol.
pub(crate) fn checker_row(width: usize) -> Vec<bool> {
    (0..width)
        .map(|i| (5..width - 4).contains(&i) && i % 2 == 1)
        .collect()
}

/// Separator between a data row and the checker row: the inverse of the row,
/// with the finder zone (columns 18-32) alternating from the start of each run.
pub(crate) fn omni_separator(row: &[bool], bottom: bool) -> Vec<bool> {
    let inv: Vec<bool> = (0..50).map(|i| (4..46).contains(&i) && !row[i]).collect();
    let mut out = inv.clone();
    let mut i = 18;
    while i <= 32 {
        if inv[i] {
            let mut j = i;
            while j <= 32 && inv[j] {
                out[j] = (j - i) % 2 == 0;
                j += 1;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    if bottom && inv[28] && !inv[27] && !inv[29] {
        out[28] = false;
        out[29] = true;
    }
    out
}

fn stacked_omni(top: &[bool], bottom: &[bool]) -> SymbolKind {
    let mut m = BitMatrix::new(50, 69);
    put_row(&mut m, 0, top, OMNI_HEIGHT as usize);
    put_row(&mut m, 33, &omni_separator(top, false), 1);
    put_row(&mut m, 34, &checker_row(50), 1);
    put_row(&mut m, 35, &omni_separator(bottom, true), 1);
    put_row(&mut m, 36, bottom, OMNI_HEIGHT as usize);
    SymbolKind::Matrix(m)
}

// ---------------------------------------------------------------------------
// Limited

/// (value base, even-value count, odd modules, widest odd, widest even); the
/// even modules are `26 - odd`.
const LIMITED_GROUPS: [(i64, i64, i64, i64, i64); 7] = [
    (0, 28, 17, 6, 3),
    (183_064, 728, 13, 5, 4),
    (820_064, 6454, 9, 3, 6),
    (1_000_776, 203, 15, 5, 4),
    (1_491_021, 2408, 11, 4, 5),
    (1_979_845, 1, 19, 8, 1),
    (1_996_939, 16632, 7, 1, 8),
];
const LIMITED_CHARACTER_VALUES: i64 = 2_013_571;
const LIMITED_CHECKS: [u64; 89] = [
    0x11_1111_1111_3311,
    0x11_1111_1112_3211,
    0x11_1111_1113_3111,
    0x11_1111_1211_3211,
    0x11_1111_1212_3111,
    0x11_1111_1311_3111,
    0x11_1112_1111_3211,
    0x11_1112_1112_3111,
    0x11_1112_1211_3111,
    0x11_1113_1111_3111,
    0x11_1211_1111_3211,
    0x11_1211_1112_3111,
    0x11_1211_1211_3111,
    0x11_1212_1111_3111,
    0x11_1311_1111_3111,
    0x12_1111_1111_3211,
    0x12_1111_1112_3111,
    0x12_1111_1211_3111,
    0x12_1112_1111_3111,
    0x12_1211_1111_3111,
    0x13_1111_1111_3111,
    0x11_1111_1121_2311,
    0x11_1111_1122_2211,
    0x11_1111_1123_2111,
    0x11_1111_1221_2211,
    0x11_1111_1222_2111,
    0x11_1111_1321_2111,
    0x11_1112_1121_2211,
    0x11_1112_1122_2111,
    0x11_1112_1221_2111,
    0x11_1113_1121_2111,
    0x11_1211_1121_2211,
    0x11_1211_1122_2111,
    0x11_1211_1221_2111,
    0x11_1212_1121_2111,
    0x11_1311_1121_2111,
    0x12_1111_1121_2211,
    0x12_1111_1122_2111,
    0x12_1111_1221_2111,
    0x12_1112_1121_2111,
    0x12_1211_1121_2111,
    0x13_1111_1121_2111,
    0x11_1111_1131_1311,
    0x11_1111_1132_1211,
    0x11_1111_1231_1211,
    0x11_1211_1131_1211,
    0x12_1111_1131_1211,
    0x11_1111_2111_2311,
    0x11_1111_2112_2211,
    0x11_1111_2113_2111,
    0x11_1111_2211_2211,
    0x11_1211_2111_2211,
    0x11_1211_2112_2111,
    0x11_1211_2211_2111,
    0x11_1212_2111_2111,
    0x11_1311_2111_2111,
    0x12_1111_2111_2211,
    0x12_1111_2112_2111,
    0x12_1211_2111_2111,
    0x11_1121_1111_2311,
    0x11_1121_1112_2211,
    0x11_1121_1113_2111,
    0x11_1121_1211_2211,
    0x11_1121_1212_2111,
    0x11_1122_1111_2211,
    0x12_1121_1111_2211,
    0x12_1121_1112_2111,
    0x12_1121_1211_2111,
    0x12_1122_1111_2111,
    0x12_1221_1111_2111,
    0x13_1121_1111_2111,
    0x11_2111_1111_2311,
    0x11_2111_1112_2211,
    0x11_2111_1113_2111,
    0x11_2111_1211_2211,
    0x11_2111_1212_2111,
    0x11_2111_1311_2111,
    0x11_2112_1111_2211,
    0x11_2112_1112_2111,
    0x11_2211_1111_2211,
    0x21_1111_1112_2211,
    0x21_1111_1113_2111,
    0x21_1111_1211_2211,
    0x21_1111_1212_2111,
    0x21_1111_1311_2111,
    0x21_1112_1112_2111,
    0x21_1112_1211_2111,
    0x21_1211_1112_2111,
    0x21_1111_1122_1211,
];

fn limited_character(value: i64) -> Vec<u8> {
    let &(base, even_count, odd_sum, odd_max, even_max) = LIMITED_GROUPS
        .iter()
        .rev()
        .find(|g| value >= g.0)
        .unwrap_or(&LIMITED_GROUPS[0]);
    let v = value - base;
    let odd = rss_widths(v / even_count, odd_sum, 7, odd_max, true);
    let even = rss_widths(v % even_count, 26 - odd_sum, 7, even_max, false);
    interleave(&odd, &even)
}

/// GTIN value and check digit of a Limited symbol, whose leading digit is 0 or 1.
fn limited_value(data: &[u8]) -> Result<(i64, u8)> {
    let (value, check) = gtin(data)?;
    if value >= 2_000_000_000_000 {
        return Err(Error::InvalidData(
            "DataBar Limited needs a leading digit of 0 or 1".into(),
        ));
    }
    Ok((i64::try_from(value).unwrap_or(0), check))
}

fn limited(data: &[u8]) -> Result<Encoded> {
    let (value, check) = limited_value(data)?;
    Ok((
        linear(limited_widths(value), LIMITED_HEIGHT),
        gtin_text(u64::try_from(value).unwrap_or(0), check),
    ))
}

/// The linear part of a GS1 Composite symbol with `DataBar` Limited: the
/// element widths (starting with a bar) and the text. The linkage flag adds
/// 2 015 133 531 096 to the value.
pub(crate) fn limited_linked(data: &[u8]) -> Result<(Vec<u8>, String)> {
    let (value, check) = limited_value(data)?;
    Ok((
        limited_widths(value + 2_015_133_531_096),
        gtin_text(u64::try_from(value).unwrap_or(0), check),
    ))
}

fn limited_widths(v: i64) -> Vec<u8> {
    let left = limited_character(v / LIMITED_CHARACTER_VALUES);
    let right = limited_character(v % LIMITED_CHARACTER_VALUES);
    let mut weight = 1;
    let mut sum = 0;
    for &w in left.iter().chain(&right) {
        sum += weight * usize::from(w);
        weight = weight * 3 % 89;
    }
    let pattern = LIMITED_CHECKS[sum % 89];
    let mut widths = vec![1];
    widths.extend(&left);
    widths.extend((0..14).map(|i| u8::try_from((pattern >> (4 * (13 - i))) & 15).unwrap_or(1)));
    widths.extend(&right);
    widths.extend([1, 1]);
    widths
}

// ---------------------------------------------------------------------------
// Expanded and Expanded Stacked

const EXP_FINDERS: [[u8; 5]; 12] = [
    [1, 8, 4, 1, 1],
    [1, 1, 4, 8, 1],
    [3, 6, 4, 1, 1],
    [1, 1, 4, 6, 3],
    [3, 4, 6, 1, 1],
    [1, 1, 6, 4, 3],
    [3, 2, 8, 1, 1],
    [1, 1, 8, 2, 3],
    [2, 6, 5, 1, 1],
    [1, 1, 5, 6, 2],
    [2, 2, 9, 1, 1],
    [1, 1, 9, 2, 2],
];
/// Finder pattern numbers per block, indexed by `(symbols - 3) / 2`.
const EXP_SEQUENCES: [&[usize]; 10] = [
    &[1, 2],
    &[1, 4, 3],
    &[1, 6, 3, 8],
    &[1, 10, 3, 8, 5],
    &[1, 10, 3, 8, 7, 12],
    &[1, 10, 3, 8, 9, 12, 11],
    &[1, 2, 3, 4, 5, 6, 7, 8],
    &[1, 2, 3, 4, 5, 6, 7, 10, 9],
    &[1, 2, 3, 4, 5, 6, 7, 10, 11, 12],
    &[1, 2, 3, 4, 5, 8, 7, 10, 9, 12, 11],
];
/// (value base, value end, even-value count, odd modules, widest odd).
const EXP_GROUPS: [(i64, i64, i64, i64, i64); 5] = [
    (0, 348, 4, 12, 7),
    (348, 1388, 20, 10, 5),
    (1388, 2948, 52, 8, 4),
    (2948, 3988, 104, 6, 3),
    (3988, 4096, 204, 4, 1),
];

fn expanded_character(value: i64) -> Vec<u8> {
    let &(base, _, multiplier, odd_sum, odd_max) = EXP_GROUPS
        .iter()
        .rev()
        .find(|g| value >= g.0)
        .unwrap_or(&EXP_GROUPS[0]);
    let v = value - base;
    let odd = rss_widths(v / multiplier, odd_sum, 4, odd_max, false);
    let even = rss_widths(v % multiplier, 17 - odd_sum, 4, 9 - odd_max, true);
    interleave(&odd, &even)
}

/// Bit string builder for the Expanded data.
#[derive(Default)]
struct BitString(Vec<bool>);

impl BitString {
    fn push(&mut self, value: u64, bits: usize) {
        self.0
            .extend((0..bits).rev().map(|i| (value >> i) & 1 == 1));
    }
    fn len(&self) -> usize {
        self.0.len()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Numeric,
    Alpha,
    Iso,
}

const ISO_PUNCT: &[u8] = b"!\"%&'()*+,-./:;<=>?_ ";
const FNC1: u8 = gs1::FNC1;

fn alpha_ok(c: u8) -> bool {
    c.is_ascii_digit() || c == FNC1 || c.is_ascii_uppercase() || b"*,-./".contains(&c)
}

fn iso_ok(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == FNC1 || ISO_PUNCT.contains(&c)
}

/// Bits of `c` in alphanumeric or ISO/IEC 646 mode.
fn char_code(c: u8, mode: Mode) -> (u64, usize) {
    match c {
        FNC1 => (0b01111, 5),
        b'0'..=b'9' => (u64::from(c - b'0') + 5, 5),
        _ if mode == Mode::Alpha => match c {
            b'A'..=b'Z' => (u64::from(c) - 33, 6),
            _ => (
                58 + b"*,-./".iter().position(|&x| x == c).unwrap_or(0) as u64,
                6,
            ),
        },
        b'A'..=b'Z' => (u64::from(c) - 1, 7),
        b'a'..=b'z' => (u64::from(c) - 7, 7),
        _ => (
            232 + ISO_PUNCT.iter().position(|&x| x == c).unwrap_or(0) as u64,
            8,
        ),
    }
}

fn latch(from: Mode, to: Mode, out: &mut BitString) {
    match (from, to) {
        (Mode::Numeric, Mode::Alpha) => out.push(0, 4),
        (Mode::Numeric, Mode::Iso) => {
            out.push(0, 4);
            out.push(4, 5);
        }
        (Mode::Alpha, Mode::Iso) | (Mode::Iso, Mode::Alpha) => out.push(4, 5),
        (_, Mode::Numeric) => out.push(0, 3),
        _ => {}
    }
}

/// Encode the general-purpose data field and return the final mode; `base` is
/// the length of the header before it (needed for the final-digit rule).
///
/// Mode switching follows the usual ISO 24724 heuristic: from alphanumeric
/// mode latch to numeric for a digit run of six or more (four or more when it
/// ends the data); ISO 646 mode only returns to numeric for such a run at the
/// very end.
fn general_field(s: &[u8], base: usize, extra: usize, out: &mut BitString) -> Result<Mode> {
    if let Some(&bad) = s.iter().find(|&&c| !iso_ok(c)) {
        return Err(Error::InvalidData(format!(
            "DataBar Expanded cannot encode byte {bad:#04x}"
        )));
    }
    let n = s.len();
    let digit_like = |c: u8| c.is_ascii_digit() || c == FNC1;
    let mut mode = Mode::Numeric;
    let mut i = 0;
    while i < n {
        let c = s[i];
        match mode {
            Mode::Numeric => {
                if i + 1 < n
                    && digit_like(c)
                    && digit_like(s[i + 1])
                    && (c != FNC1 || s[i + 1] != FNC1)
                {
                    let v = |c: u8| if c == FNC1 { 10 } else { u64::from(c - b'0') };
                    out.push(v(c) * 11 + v(s[i + 1]) + 8, 7);
                    i += 2;
                } else if i + 1 == n && c.is_ascii_digit() {
                    // Final single digit: 4 bits when the symbol has room.
                    let l0 = base + out.len();
                    let capacity = ((l0 + 4).div_ceil(12) * 12).max(36) + extra;
                    let digit = u64::from(c - b'0');
                    if capacity - l0 <= 6 {
                        out.push(digit + 1, 4);
                    } else {
                        out.push(digit * 11 + 10 + 8, 7);
                    }
                    i += 1;
                } else {
                    let to = if alpha_ok(c) { Mode::Alpha } else { Mode::Iso };
                    latch(mode, to, out);
                    mode = to;
                }
            }
            Mode::Alpha | Mode::Iso => {
                let run = if c.is_ascii_digit() {
                    s[i..].iter().take_while(|&&d| digit_like(d)).count()
                } else {
                    0
                };
                let at_end = i + run == n;
                let to_numeric = run >= 4 && at_end || run >= 6 && mode == Mode::Alpha;
                if to_numeric {
                    latch(mode, Mode::Numeric, out);
                    mode = Mode::Numeric;
                } else if mode == Mode::Alpha && !alpha_ok(c) {
                    latch(mode, Mode::Iso, out);
                    mode = Mode::Iso;
                } else {
                    let (code, bits) = char_code(c, mode);
                    out.push(code, bits);
                    if c == FNC1 {
                        mode = Mode::Numeric;
                    }
                    i += 1;
                }
            }
        }
    }
    Ok(mode)
}

fn num(s: &[u8]) -> u64 {
    s.iter().fold(0, |v, &c| v * 10 + u64::from(c - b'0'))
}

fn all_digits(s: &[u8]) -> bool {
    s.iter().all(u8::is_ascii_digit)
}

/// GTIN part of method headers: the 13 digits after the first (leading) one,
/// in groups of three; for the fixed methods the leading 9 is implied.
fn push_gtin(out: &mut BitString, g: &[u8], leading: bool) {
    let digits = if leading {
        out.push(u64::from(g[0] - b'0'), 4);
        &g[1..13]
    } else {
        &g[1..13]
    };
    for chunk in digits.chunks(3) {
        out.push(num(chunk), 10);
    }
}

/// Method header and the data still to go into the general field. Returns
/// the bit string, the position of the 2 VLS bits (if any) and the rest.
fn expanded_header<'a>(
    d: &'a [u8],
    out: &mut BitString,
    linked: bool,
) -> Result<(Option<usize>, &'a [u8])> {
    out.push(u64::from(linked), 1); // linkage flag
    if d.len() >= 16 && d.starts_with(b"01") && all_digits(&d[2..16]) {
        let g = &d[2..16];
        if ean::check_digit(&g[..13].iter().map(|c| c - b'0').collect::<Vec<_>>()) != g[13] - b'0' {
            return Err(Error::InvalidData("GTIN check digit is wrong".into()));
        }
        let rest = &d[16..];
        if g[0] == b'9' {
            if let Some(fixed) = fixed_method(g, rest, out) {
                return Ok((None, fixed));
            }
            if let Some(rest) = price_method(g, rest, out) {
                return Ok((Some(6), rest));
            }
        }
        out.push(1, 1);
        let at = out.len();
        out.push(0, 2);
        push_gtin(out, g, true);
        return Ok((Some(at), rest));
    }
    out.push(0, 2);
    let at = out.len();
    out.push(0, 2);
    Ok((Some(at), d))
}

/// Methods 0100, 0101 and 0111xxx, which carry no general field.
fn fixed_method<'a>(g: &[u8], rest: &'a [u8], out: &mut BitString) -> Option<&'a [u8]> {
    if rest.len() < 10 || !all_digits(&rest[..10]) {
        return None;
    }
    let ai = &rest[..4];
    let w = num(&rest[4..10]);
    let tail = &rest[10..];
    if tail.is_empty() {
        let method = match (ai, w) {
            (b"3103", 0..=32767) => Some((0b0100, w)),
            (b"3202", 0..=9999) => Some((0b0101, w)),
            (b"3203", 0..=22767) => Some((0b0101, w + 10000)),
            _ => None,
        };
        if let Some((m, value)) = method {
            out.push(m, 4);
            push_gtin(out, g, false);
            out.push(value, 15);
            return Some(&[]);
        }
    }
    let unit = match &ai[..3] {
        b"310" => 0,
        b"320" => 1,
        _ => return None,
    };
    if w >= 100_000 {
        return None;
    }
    let (kind, date) = if tail.is_empty() {
        (0, 38400)
    } else if tail.len() == 8 && all_digits(tail) {
        let kind = match &tail[..2] {
            b"11" => 0,
            b"13" => 1,
            b"15" => 2,
            b"17" => 3,
            _ => return None,
        };
        let (yy, mm, dd) = (num(&tail[2..4]), num(&tail[4..6]), num(&tail[6..8]));
        if !(1..=12).contains(&mm) || dd > 31 {
            return None;
        }
        (kind, yy * 384 + (mm - 1) * 32 + dd)
    } else {
        return None;
    };
    out.push(56 + 2 * kind + unit, 7);
    push_gtin(out, g, false);
    out.push(u64::from(ai[3] - b'0') * 100_000 + w, 20);
    out.push(date, 16);
    Some(&[])
}

/// Methods 01100 (392x) and 01101 (393x with currency); the price goes on
/// into the general field. Returns the rest; the VLS bits sit at bit 6.
fn price_method<'a>(g: &[u8], rest: &'a [u8], out: &mut BitString) -> Option<&'a [u8]> {
    if rest.len() < 5 || !all_digits(&rest[..4]) {
        return None;
    }
    let with_currency = match &rest[..3] {
        b"392" => false,
        b"393" => true,
        _ => return None,
    };
    if with_currency && (rest.len() < 8 || !all_digits(&rest[4..7])) {
        return None;
    }
    out.push(if with_currency { 0b01101 } else { 0b01100 }, 5);
    out.push(0, 2);
    push_gtin(out, g, false);
    out.push(u64::from(rest[3] - b'0'), 2);
    if with_currency {
        out.push(num(&rest[4..7]), 10);
        Some(&rest[7..])
    } else {
        Some(&rest[4..])
    }
}

/// Zig-zag check weights: the weight of element 0 of data word `i`.
fn expanded_widths(words: &[u64], symbols: usize) -> Vec<Vec<u8>> {
    let sequence = EXP_SEQUENCES[(symbols - 3) / 2];
    let data: Vec<Vec<u8>> = words
        .iter()
        .map(|&w| expanded_character(i64::try_from(w).unwrap_or(0)))
        .collect();
    let mut sum = 0;
    for (i, widths) in data.iter().enumerate() {
        let finder = sequence[i.div_ceil(2)];
        let row = 2 * (finder - 1) - usize::from(i % 2 == 1);
        let mut weight = 1;
        for _ in 0..row * 8 {
            weight = weight * 3 % 211;
        }
        for &w in widths {
            sum += usize::from(w) * weight;
            weight = weight * 3 % 211;
        }
    }
    let check = 211 * (symbols - 4) + sum % 211;
    let mut all = vec![expanded_character(i64::try_from(check).unwrap_or(0))];
    all.extend(data);
    all
}

/// The block-level pattern of an Expanded symbol: for each block the left
/// character, finder and right character widths, ready for assembly.
struct Blocks {
    /// Per block: element widths in reading order.
    blocks: Vec<Vec<u8>>,
}

/// `per_row` is the number of blocks per stacked row, or 0 for a linear
/// symbol. When an odd symbol count would leave a lone half block on the
/// last stacked row, one more padding word is encoded as data to fill it.
fn expanded_blocks(d: &[u8], per_row: usize, linked: bool) -> Result<Blocks> {
    let mut bits = BitString::default();
    let (vls, rest) = expanded_header(d, &mut bits, linked)?;
    let base = bits.len();
    let mut tail = BitString::default();
    let mut mode = general_field(rest, base, 0, &mut tail)?;
    let mut all = bits.0.clone();
    all.extend(&tail.0);
    let mut capacity = (all.len().div_ceil(12) * 12).max(36);
    let blocks_total = usize::midpoint(capacity / 12, 2);
    if per_row > 0
        && (capacity / 12).is_multiple_of(2)
        && blocks_total > per_row
        && (blocks_total - 1).is_multiple_of(per_row)
    {
        // One more data word moves the last row's single block to two.
        tail = BitString::default();
        mode = general_field(rest, base, 12, &mut tail)?;
        all.clone_from(&bits.0);
        all.extend(&tail.0);
        capacity += 12;
        capacity = capacity.max(all.len().div_ceil(12) * 12);
    }
    bits.0 = all;
    // Padding: latch to alphanumeric from numeric mode, then 00100 repeats.
    let mut pad = BitString::default();
    if mode == Mode::Numeric {
        pad.push(0, 4);
    }
    while pad.len() < capacity - bits.len() {
        pad.push(4, 5);
    }
    pad.0.truncate(capacity - bits.len());
    bits.0.extend(pad.0);
    let chars = capacity / 12;
    let symbols = chars + 1;
    if symbols > 22 {
        return Err(Error::DataTooLong);
    }
    if let Some(at) = vls {
        let value = (symbols % 2) * 2 + usize::from(symbols > 14);
        bits.0[at] = value & 2 != 0;
        bits.0[at + 1] = value & 1 != 0;
    }
    let words: Vec<u64> = bits
        .0
        .chunks(12)
        .map(|c| c.iter().fold(0, |v, &b| v * 2 + u64::from(b)))
        .collect();
    let chars_w = expanded_widths(&words, symbols);
    let sequence = EXP_SEQUENCES[(symbols - 3) / 2];
    let mut blocks = Vec::new();
    for (b, &finder) in sequence.iter().enumerate() {
        let mut w: Vec<u8> = chars_w[2 * b].clone();
        w.extend(EXP_FINDERS[finder - 1]);
        if let Some(right) = chars_w.get(2 * b + 1) {
            w.extend(reversed(right));
        }
        blocks.push(w);
    }
    Ok(Blocks { blocks })
}

/// The linear part of a GS1 Composite symbol with `DataBar` Expanded: every
/// element width of the data blocks in reading order (check character
/// first) and the number of blocks. `per_row` is the stacked blocks per row
/// (0 when linear); the linkage flag is set.
pub(crate) fn expanded_linked(d: &[u8], per_row: usize) -> Result<(Vec<u8>, usize)> {
    let blocks = expanded_blocks(d, per_row, true)?;
    let flat: Vec<u8> = blocks.blocks.iter().flatten().copied().collect();
    Ok((flat, blocks.blocks.len()))
}

/// The element string of an Expanded symbol, without trailing FNC1, and its text.
pub(crate) fn expanded_data(data: &[u8]) -> Result<(Vec<u8>, String)> {
    let mut d = if data.first().is_some_and(|&c| c == b'(' || c == b'[') {
        gs1::parse(data)?
    } else {
        data.to_vec()
    };
    while d.last() == Some(&FNC1) {
        d.pop();
    }
    if d.is_empty() {
        return Err(Error::InvalidData("DataBar Expanded needs data".into()));
    }
    let text = d.iter().map(|&c| char::from(c)).collect();
    Ok((d, text))
}

/// The number of columns of an Expanded Stacked symbol: even, 2-20.
pub(crate) fn stacked_columns(columns: u8) -> Result<usize> {
    let c = usize::from(columns);
    if !(2..=20).contains(&c) || c % 2 != 0 {
        return Err(Error::InvalidOption(
            "DataBar Expanded Stacked columns are even, 2-20".into(),
        ));
    }
    Ok(c)
}

fn expanded(data: &[u8], options: &Options) -> Result<Encoded> {
    let (d, text) = expanded_data(data)?;
    if let Some(columns) = options.columns {
        let c = stacked_columns(columns)?;
        let blocks = expanded_blocks(&d, c / 2, false)?;
        return Ok((expanded_stacked(&blocks, c / 2), text));
    }
    let blocks = expanded_blocks(&d, 0, false)?;
    let mut widths = vec![1];
    for b in &blocks.blocks {
        widths.extend(b);
    }
    widths.extend([1, 1]);
    Ok((linear(widths, EXPANDED_HEIGHT), text))
}

/// Separator for a data row: its inverse without the guard patterns, with
/// the runs inside each finder alternating from the start of the run.
fn expanded_separator(row: &[bool]) -> Vec<bool> {
    let w = row.len();
    let inv: Vec<bool> = row.iter().map(|&d| !d).collect();
    let mut out = inv.clone();
    for i in (0..4).chain(w - 4..w) {
        out[i] = false;
    }
    for block in 0..(w - 4).div_ceil(49) {
        let start = 2 + 49 * block + 17;
        let mut i = start;
        let end = (start + 15).min(w);
        while i < end {
            if inv[i] && out[i] {
                let from = i;
                while i < end && inv[i] {
                    out[i] = (i - from) % 2 == 0;
                    i += 1;
                }
            } else {
                i += 1;
            }
        }
    }
    out
}

/// Expanded Stacked: `per_row` blocks (two symbols each) per row.
fn expanded_stacked(blocks: &Blocks, per_row: usize) -> SymbolKind {
    let widths: Vec<u8> = blocks.blocks.iter().flatten().copied().collect();
    // Light first: the guard bar precedes the first character.
    let body = modules(&widths);
    let per_row = per_row.min(body.len().div_ceil(49));
    let rows: Vec<(Vec<bool>, usize)> = body
        .chunks(49 * per_row)
        .map(|c| {
            let mut row = vec![c[0], !c[0]];
            row.extend_from_slice(c);
            let last = c[c.len() - 1];
            row.extend([!last, last]);
            (row, c.len().div_ceil(49))
        })
        .collect();
    let width = rows[0].0.len();
    // Odd rows are rotated when rows hold an even number of blocks; a row
    // with an odd number of blocks is shifted instead.
    let place = |k: usize, mut row: Vec<bool>, blocks: usize| {
        if per_row.is_multiple_of(2) && k % 2 == 1 {
            if blocks.is_multiple_of(2) {
                row.reverse();
            } else {
                row.pop();
                row.insert(0, false);
            }
        }
        row.resize(width, false);
        row
    };
    let checker = checker_row(width);
    let height = rows.len() * usize::from(EXPANDED_HEIGHT) + (rows.len() - 1) * 3;
    let mut m = BitMatrix::new(width, height);
    let mut y = 0;
    for (k, (row, n)) in rows.iter().enumerate() {
        if k > 0 {
            let above = place(k - 1, expanded_separator(&rows[k - 1].0), rows[k - 1].1);
            put_row(&mut m, y, &above, 1);
            put_row(&mut m, y + 1, &checker, 1);
            let below = place(k, expanded_separator(row), *n);
            put_row(&mut m, y + 2, &below, 1);
            y += 3;
        }
        put_row(
            &mut m,
            y,
            &place(k, row.clone(), *n),
            usize::from(EXPANDED_HEIGHT),
        );
        y += usize::from(EXPANDED_HEIGHT);
    }
    SymbolKind::Matrix(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linear_modules(format: Format, data: &str, options: &Options) -> Vec<bool> {
        match encode(format, data.as_bytes(), options).unwrap().0 {
            SymbolKind::Linear(l) => l.modules(),
            SymbolKind::Matrix(_) => panic!("expected a linear symbol"),
            _ => unreachable!(),
        }
    }

    #[test]
    fn omni_is_96_modules_with_guards() {
        let m = linear_modules(Format::DataBar, "(01)20012345678909", &Options::default());
        assert_eq!(m.len(), 95);
        assert!(m[0] && !m[1], "starts with the 1-module bar of the guard");
        assert!(m[94]);
    }

    #[test]
    fn omni_accepts_check_digit_and_prefix() {
        let a = linear_modules(Format::DataBar, "2001234567890", &Options::default());
        let b = linear_modules(Format::DataBar, "(01)20012345678909", &Options::default());
        let c = linear_modules(Format::DataBar, "20012345678909", &Options::default());
        assert_eq!(a, b);
        assert_eq!(a, c);
    }

    #[test]
    fn limited_is_74_modules_and_checks_leading_digit() {
        let m = linear_modules(Format::DataBarLimited, "1001234567890", &Options::default());
        assert_eq!(m.len(), 73);
        assert!(
            encode(
                Format::DataBarLimited,
                b"2001234567890",
                &Options::default()
            )
            .is_err()
        );
    }

    #[test]
    fn bad_check_digit_is_rejected() {
        assert!(encode(Format::DataBar, b"20012345678900", &Options::default()).is_err());
    }

    #[test]
    fn expanded_numeric_method_starts_with_guard() {
        let m = linear_modules(
            Format::DataBarExpanded,
            "(01)90614141999999(3103)001234",
            &Options::default(),
        );
        assert_eq!(&m[..2], &[true, false]);
    }

    #[test]
    fn expanded_stacked_rows_and_options() {
        let o = Options {
            columns: Some(4),
            ..Options::default()
        };
        let SymbolKind::Matrix(m) =
            encode(Format::DataBarExpanded, b"(10)ABCDEFGHIJKLMNOPQRST", &o)
                .unwrap()
                .0
        else {
            panic!("expected a matrix");
        };
        assert_eq!(
            (m.height - 34) % 37,
            0,
            "34-module rows joined by 3 separator rows"
        );
        for columns in [0, 1, 3, 22] {
            let o = Options {
                columns: Some(columns),
                ..Options::default()
            };
            assert!(encode(Format::DataBarExpanded, b"(10)AB", &o).is_err());
        }
    }

    #[test]
    fn expanded_rejects_overlong_and_bad_bytes() {
        let long = format!("(10){}", "A".repeat(80));
        assert!(
            encode(
                Format::DataBarExpanded,
                long.as_bytes(),
                &Options::default()
            )
            .is_err()
        );
        assert!(
            encode(
                Format::DataBarExpanded,
                "(10)é".as_bytes(),
                &Options::default()
            )
            .is_err()
        );
    }
}
