//! Independent GS1 `DataBar Expanded` (single-row) decoder and GS1 bit parser.
use crate::{
    databar::{Pattern, compositions, key, lookup_character, match_finder},
    linear::{Read, pattern_error},
};
use std::fmt::Write as _;
use std::sync::OnceLock;
const FINDERS: [[u8; 5]; 12] = [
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
const SEQUENCES: [&[usize]; 10] = [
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
fn table() -> &'static Vec<Pattern> {
    static TABLE: OnceLock<Vec<Pattern>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let groups = [
            (0, 348, 4, 12, 7),
            (348, 1388, 20, 10, 5),
            (1388, 2948, 52, 8, 4),
            (2948, 3988, 104, 6, 3),
            (3988, 4096, 204, 4, 1),
        ];
        let mut out = Vec::new();
        for (base, end, multiplier, sum, max) in groups {
            let odd = compositions(sum, max, true);
            let even = compositions(17 - sum, 9 - max, false);
            for (i, o) in odd.iter().enumerate() {
                for (j, e) in even.iter().enumerate() {
                    let value = base + i * multiplier + j;
                    if j >= multiplier || value >= end {
                        continue;
                    }
                    let widths =
                        std::array::from_fn(|k| if k % 2 == 0 { o[k / 2] } else { e[k / 2] });
                    out.push(Pattern {
                        key: key(widths),
                        value,
                        widths,
                    });
                }
            }
        }
        out.sort_by_key(|p| p.key);
        out
    })
}
pub(crate) struct Bits {
    pub(crate) data: Vec<bool>,
    pub(crate) at: usize,
}
impl Bits {
    pub(crate) fn peek(&self, n: usize) -> Option<usize> {
        if self.at + n > self.data.len() {
            return None;
        }
        Some(
            self.data[self.at..self.at + n]
                .iter()
                .fold(0, |v, &b| (v << 1) | usize::from(b)),
        )
    }
    pub(crate) fn take(&mut self, n: usize) -> Option<usize> {
        let v = self.peek(n)?;
        self.at += n;
        Some(v)
    }
}
fn gtin(bits: &mut Bits, leading: usize) -> Option<String> {
    if leading > 9 {
        return None;
    }
    let mut digits = leading.to_string();
    for _ in 0..4 {
        let value = bits.take(10)?;
        if value >= 1000 {
            return None;
        }
        // Writing to a String is infallible; ignoring the formatting result avoids a temporary allocation.
        let _ = write!(digits, "{value:03}");
    }
    let check = (10
        - digits
            .bytes()
            .rev()
            .enumerate()
            .map(|(i, d)| (d - b'0') as usize * if i % 2 == 0 { 3 } else { 1 })
            .sum::<usize>()
            % 10)
        % 10;
    Some(format!("01{digits}{check}"))
}
/// The general-purpose field of `bits`. `filled` streams, those of composite
/// components, end at their pad pattern.
pub(crate) fn general(bits: &mut Bits, reset_separator: bool, filled: bool) -> Option<String> {
    general_from(bits, false, reset_separator, filled)
}

/// [`general`] for a field which starts in alphanumeric instead of numeric mode.
pub(crate) fn general_from(
    bits: &mut Bits,
    alphanumeric: bool,
    reset_separator: bool,
    filled: bool,
) -> Option<String> {
    let mut mode = u8::from(alphanumeric);
    let mut out = Vec::new();
    while bits.at < bits.data.len() {
        if mode == 0 {
            if bits.data.len() - bits.at < 7 {
                if let Some(v) = bits.take(4) {
                    if (1..=10).contains(&v) {
                        out.push(b'0' + (v - 1).to_le_bytes()[0]);
                    } else if v != 0 && v != 11 {
                        return None;
                    }
                }
                break;
            }
            if bits.peek(4) == Some(0) {
                bits.take(4)?;
                mode = 1;
                continue;
            }
            let value = bits.take(7)?.checked_sub(8)?;
            let a = value / 11;
            let b = value % 11;
            if a > 10 {
                return None;
            }
            for v in [a, b] {
                out.push(if v == 10 {
                    29
                } else {
                    b'0' + (v).to_le_bytes()[0]
                });
            }
        } else {
            if bits.peek(3) == Some(0) {
                bits.take(3)?;
                mode = 0;
                continue;
            }
            if bits.peek(5) == Some(4) {
                bits.take(5)?;
                // Two latches in a row cancel out: no encoder writes them, so
                // they are the pad pattern, and what follows is fill.
                if filled && bits.peek(5) == Some(4) {
                    break;
                }
                mode = if mode == 1 { 2 } else { 1 };
                continue;
            }
            let Some(v) = bits.peek(5) else {
                break;
            };
            if v == 15 {
                bits.take(5)?;
                out.push(29);
                if reset_separator {
                    mode = 0;
                }
                continue;
            }
            if (5..=14).contains(&v) {
                bits.take(5)?;
                out.push(b'0' + (v - 5).to_le_bytes()[0]);
                continue;
            }
            if mode == 1 {
                let v = bits.take(6)?;
                out.push(match v {
                    32..=57 => (v + 33).to_le_bytes()[0],
                    58..=62 => b"*,-./"[v - 58],
                    _ => return None,
                });
            } else {
                let v = bits.peek(7)?;
                if (64..=115).contains(&v) {
                    bits.take(7)?;
                    out.push((v + if v <= 89 { 1 } else { 7 }).to_le_bytes()[0]);
                } else {
                    let v = bits.take(8)?;
                    out.push(*b"!\"%&'()*+,-./:;<=>?_ ".get(v.checked_sub(232)?)?);
                }
            }
        }
    }
    while out.last() == Some(&29) {
        out.pop();
    }
    String::from_utf8(out).ok()
}
fn payload_mode(words: &[usize], reset_separator: bool) -> Option<String> {
    let mut bits = Bits {
        data: words
            .iter()
            .flat_map(|&v| (0..12).rev().map(move |i| (v >> i) & 1 != 0))
            .collect(),
        at: 1,
    };
    let symbols = words.len() + 1;
    let variable = (symbols % 2) * 2 + usize::from(symbols > 14);
    let mut out;
    if bits.peek(1) == Some(1) {
        if bits.take(3)? & 3 != variable {
            return None;
        }
        let leading = bits.take(4)?;
        out = gtin(&mut bits, leading)?;
        out.push_str(&general(&mut bits, reset_separator, false)?);
    } else if bits.peek(2) == Some(0) {
        if bits.take(4)? & 3 != variable {
            return None;
        }
        out = general(&mut bits, reset_separator, false)?;
    } else if matches!(bits.peek(4), Some(4 | 5)) {
        let method = bits.take(4)?;
        out = gtin(&mut bits, 9)?;
        let value = bits.take(15)?;
        if method == 4 {
            let _ = write!(out, "3103{value:06}");
        } else if value >= 10000 {
            let _ = write!(out, "3203{:06}", value - 10000);
        } else {
            let _ = write!(out, "3202{value:06}");
        }
    } else if matches!(bits.peek(5), Some(12 | 13)) {
        let header = bits.take(7)?;
        if header & 3 != variable {
            return None;
        }
        out = gtin(&mut bits, 9)?;
        let precision = bits.take(2)?;
        let _ = write!(
            out,
            "39{}{precision}",
            if header >> 2 == 12 { 2 } else { 3 }
        );
        if header >> 2 == 13 {
            let currency = bits.take(10)?;
            if currency >= 1000 {
                return None;
            }
            let _ = write!(out, "{currency:03}");
        }
        out.push_str(&general(&mut bits, reset_separator, false)?);
    } else {
        let method = bits.take(7)?;
        if !(56..=63).contains(&method) {
            return None;
        }
        out = gtin(&mut bits, 9)?;
        let weight = bits.take(20)?;
        if weight >= 1_000_000 {
            return None;
        }
        let unit = if method % 2 == 0 { 310 } else { 320 };
        let _ = write!(out, "{unit}{}{:06}", weight / 100_000, weight % 100_000);
        let date = bits.take(16)?;
        if date > 38400 {
            return None;
        }
        if date != 38400 {
            let ai = 11 + 2 * ((method - 56) / 2);
            out.push_str(
                &format!(
                    "{ai} {:02}{:02}{:02}",
                    date / 384,
                    (date / 32) % 12 + 1,
                    date % 32
                )
                .replace(' ', ""),
            );
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The identifier length, fixed data length (0 if variable), longest data and
/// whether the data is all digits of the GS1 element starting `rest`.
fn element(rest: &[u8]) -> Option<(usize, usize, usize, bool)> {
    let digit = |at: usize| rest.get(at)?.checked_sub(b'0').filter(|&d| d < 10);
    let two = u16::from(digit(0)?) * 10 + u16::from(digit(1)?);
    Some(match two {
        0 => (2, 18, 18, true),
        1..=3 => (2, 14, 14, true),
        10 | 21 => (2, 0, 20, false),
        11..=13 | 15..=17 => (2, 6, 6, true),
        20 => (2, 2, 2, true),
        22 => (2, 0, 29, false),
        30 | 37 => (2, 0, 8, true),
        90 => (2, 0, 30, false),
        91..=99 => (2, 0, 90, false),
        _ => match two * 10 + u16::from(digit(2)?) {
            235 => (3, 0, 28, false),
            240 | 241 | 250 | 251 | 253 | 400 | 401 | 403 => (3, 0, 30, false),
            242 => (3, 0, 6, true),
            243 | 254 | 420 | 710..=716 => (3, 0, 20, false),
            255 => (3, 0, 25, true),
            402 => (3, 17, 17, true),
            410..=417 => (3, 13, 13, true),
            421 => (3, 0, 12, false),
            422 | 424 | 426 => (3, 3, 3, true),
            423 | 425 => (3, 0, 15, true),
            427 => (3, 0, 3, false),
            // The rest have four digits.
            three => {
                digit(3)?;
                match three {
                    310..=369 | 395 => (4, 6, 6, true),
                    390 | 392 => (4, 0, 15, true),
                    391 | 393 => (4, 0, 18, true),
                    394 => (4, 4, 4, true),
                    430..=433 | 700..=704 | 723..=725 | 800..=803 | 810 | 811 | 820 => {
                        (4, 0, 70, false)
                    }
                    _ => return None,
                }
            }
        },
    })
}

// Some Expanded encoders keep the alphanumeric state across FNC1, others
// switch to numeric as GS1 specifies. Resolve differing parses only
// when exactly one has a valid known GS1 element-string structure. Never use
// a reference decoder or the fixture's expected value to choose the parse.
fn known_gs1(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == 29 {
            at += 1;
            continue;
        }
        let Some((ai, fixed, maximum, numeric)) = element(&bytes[at..]) else {
            return false;
        };
        at += ai;
        let length = if fixed > 0 {
            fixed
        } else {
            bytes[at..]
                .iter()
                .position(|&b| b == 29)
                .unwrap_or(bytes.len() - at)
        };
        if length == 0 || length > maximum || at + length > bytes.len() {
            return false;
        }
        if numeric && !bytes[at..at + length].iter().all(u8::is_ascii_digit) {
            return false;
        }
        at += length;
    }
    true
}
/// The linkage flag, the first data bit: a GS1 Composite 2D component belongs
/// to the symbol (ISO/IEC 24724).
fn linked(words: &[usize]) -> bool {
    words.first().is_some_and(|&w| w >> 11 & 1 == 1)
}
#[must_use]
pub fn payload(words: &[usize]) -> Option<String> {
    let current = payload_mode(words, true);
    let legacy = payload_mode(words, false);
    match (current, legacy) {
        (Some(a), Some(b)) if a == b => Some(a),
        (Some(a), Some(b)) => match (known_gs1(&a), known_gs1(&b)) {
            (true, false) => Some(a),
            (false, true) => Some(b),
            _ => None,
        },
        (Some(a), None) => Some(a),
        (None, Some(b)) if known_gs1(&b) => Some(b),
        _ => None,
    }
}
#[must_use]
pub fn decode(r: &[f32], s: usize) -> Option<Read> {
    if s + 14 >= r.len() || pattern_error(&r[s + 9..], &FINDERS[0]) > 0.15 {
        return None;
    }
    let check = lookup_character(&r[s + 1..], 17, table())?;
    let symbols = check.0 / 211 + 4;
    if !(4..=22).contains(&symbols) {
        return None;
    }
    let sequence = SEQUENCES[(symbols - 3) / 2];
    let blocks = symbols.div_ceil(2);
    let pattern_width = blocks * 5 + symbols * 8 + 4;
    let end = s + pattern_width - if pattern_width % 2 == 0 { 1 } else { 2 };
    if end > r.len() {
        return None;
    }
    let mut err = check.2;
    for (i, &finder) in sequence.iter().enumerate().take(blocks) {
        let at = s + i * 21 + 9;
        if at + 5 > r.len() {
            return None;
        }
        let e = pattern_error(&r[at..], &FINDERS[finder - 1]);
        if e > 0.18 {
            return None;
        }
        err += e;
    }
    let mut checksum = 0;
    let mut words = Vec::new();
    for i in 0..symbols - 1 {
        let (at, reverse) = if i % 2 == 0 {
            (s + i / 2 * 21 + 14, true)
        } else {
            (s + (i - 1) / 2 * 21 + 22, false)
        };
        if at + 8 > r.len() {
            return None;
        }
        let mut widths = r[at..at + 8].to_vec();
        if reverse {
            widths.reverse();
        }
        let (value, pattern, e) = lookup_character(&widths, 17, table())?;
        words.push(value);
        err += e;
        let block = i.div_ceil(2);
        let row = 2 * (sequence[block] - 1) - usize::from(i % 2 == 1);
        let mut weight = 1;
        for _ in 0..row * 8 {
            weight = weight * 3 % 211;
        }
        for width in pattern {
            checksum += width as usize * weight;
            weight = weight * 3 % 211;
        }
    }
    if check.0 % 211 != checksum % 211 {
        return None;
    }
    Some(Read {
        decoded: true,
        addon: None,
        codabar_start_stop: None,
        format: "DataBarExpanded",
        text: payload(&words)?,
        start: s,
        end,
        error: err / crate::numeric::usize_f32(symbols + blocks),
        gs1: true,
        reader_initialization: false,
        linked: linked(&words),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separator_state_legacy_fixture() {
        // Extracted codewords from upstream rssexpanded-3/108.png, with
        // expected GS1 text from its independent upstream annotation.
        assert_eq!(
            payload(&[19, 683, 1576, 1030, 929, 771, 3096, 3717, 1360]).as_deref(),
            Some("10123456A1234A\u{1d}15991231")
        );
    }
    #[test]
    fn identifiers_after_a_letter_field_resolve_the_separator_state() {
        // Zint codewords. After FNC1 in a letter field the legacy parse reads
        // other text, so the identifier which follows has to be recognised.
        for (words, text) in [
            (
                &[
                    147, 130, 394, 914, 1434, 1954, 2425, 3850, 2747, 731, 2812, 796, 2871, 3776,
                    3381, 3511, 3641, 85, 1733, 3002, 3080,
                ][..],
                "10ABCDEFGHIJ\u{1d}21KLMNOPQRST\u{1d}91UVWXYZ1234567890",
            ),
            (&[275, 130, 393, 4016, 894, 914], "10ABC\u{1d}91XYZ"),
            (&[31, 130, 393, 3720, 187, 3868, 2312], "21ABC\u{1d}240XYZ"),
            (
                &[19, 130, 393, 3968, 1685, 1457, 1032],
                "10ABC\u{1d}8005123456",
            ),
        ] {
            assert_eq!(payload(words).as_deref(), Some(text));
        }
    }
    #[test]
    fn element_identifiers_need_their_digits() {
        assert!(known_gs1("3922150\u{1d}3103000123\u{1d}99a"));
        assert!(!known_gs1("W1741927"));
        assert!(!known_gs1("2QKLMNOPQRST"));
        assert!(!known_gs1("31A3000123"));
        assert!(!known_gs1("800"));
        assert!(!known_gs1("041"));
    }
    #[test]
    fn next_row_lies_under_the_rows_above() {
        // The second row of a two-column symbol, also where it is one block short.
        assert!(lies_under((100., 300.), (100., 300.)));
        assert!(lies_under((100., 300.), (110., 210.)));
        // The next block of an upright row that lines at 22.5 degrees cut in pieces.
        assert!(!lies_under((100., 200.), (190., 290.)));
        assert!(!lies_under((100., 200.), (260., 360.)));
    }
    #[test]
    fn domain_covers_twelve_bits() {
        let mut values: Vec<_> = table().iter().map(|p| p.value).collect();
        values.sort_unstable();
        assert_eq!(values, (0..4096).collect::<Vec<_>>());
    }
}

/// Whether a block spanning `block` along the scan lines lies under the rows
/// spanning `above`, as the next row of a stacked symbol does. The blocks of
/// one row cut by slanted lines step along it instead.
fn lies_under(above: (f32, f32), block: (f32, f32)) -> bool {
    block.1.min(above.1) - block.0.max(above.0) >= (block.1 - block.0) * 0.75
}

/// Whether the block at position `index` of `blocks`, `width` of them in each
/// row, is printed mirrored in a stacked symbol: every second row of an even
/// number of blocks, except a short last row of an odd number.
fn mirrored(index: usize, width: usize, blocks: usize) -> bool {
    let first = index - index % width;
    width.is_multiple_of(2)
        && index / width % 2 == 1
        && (blocks - first).min(width).is_multiple_of(2)
}

/// Whether two blocks lie on the same scan lines, up to one line step.
fn same_row(a: &Block, b: &Block, step: f32) -> bool {
    a.top.max(b.top) <= a.bottom.min(b.bottom) + step
}

#[derive(Clone)]
struct Block {
    finder: usize,
    left: (usize, [u8; 8], f32),
    right: Option<(usize, [u8; 8], f32)>,
    module: f32,
    lo: f32,
    hi: f32,
    /// Its ends along the first and the last line that read it.
    first: [f32; 2],
    last: [f32; 2],
    top: f32,
    bottom: f32,
    angle: f32,
    reverse: bool,
    support: usize,
    line: usize,
}
impl Block {
    fn slant(&self) -> f32 {
        crate::databar::slant(self.first, self.last, self.top, self.bottom)
    }
}

/// The space along the lines between `previous` and the next block `b` of the
/// same row, where both cross one line: lines at a slant to a row see its
/// blocks at shifting places.
fn row_gap(previous: &Block, b: &Block) -> f32 {
    let slant = if previous.bottom - previous.top >= b.bottom - b.top {
        previous.slant()
    } else {
        b.slant()
    };
    let cross = f32::midpoint(previous.top.max(b.top), previous.bottom.min(b.bottom));
    let at = |block: &Block, end: usize| block.first[end] + (cross - block.top) * slant;
    if b.reverse {
        at(previous, 0) - at(b, 1)
    } else {
        at(b, 0) - at(previous, 1)
    }
}
/// Assembled symbols kept from one frame before [`Stacked::finish`] reports its
/// work limit: the support-ranked duplicate filter that follows compares every pair.
const MAX_ASSEMBLED: usize = 256;
#[derive(Default)]
pub struct Stacked {
    blocks: Vec<Block>,
}
impl Stacked {
    pub fn observe(&mut self, line: crate::databar::ScanLine<'_>) {
        let r = line.runs;
        for k in 0..r.len().saturating_sub(12) {
            let Some((finder, e)) = match_finder(&r[k + 8..], &FINDERS, false) else {
                continue;
            };
            let finder = finder + 1;
            if e > 0.15 {
                continue;
            }
            let Some(left) = lookup_character(&r[k..], 17, table()) else {
                continue;
            };
            let right = if k + 21 <= r.len() {
                lookup_character(
                    &r[k + 13..k + 21].iter().rev().copied().collect::<Vec<_>>(),
                    17,
                    table(),
                )
            } else {
                None
            };
            let end = k + if right.is_some() { 21 } else { 13 };
            let (lo, hi) = if line.reverse {
                (
                    line.length - line.offsets[end],
                    line.length - line.offsets[k],
                )
            } else {
                (line.offsets[k], line.offsets[end])
            };
            let (lo, hi) = (
                crate::numeric::usize_f32(lo) + line.start,
                crate::numeric::usize_f32(hi) + line.start,
            );
            if let Some(b) = self.blocks.iter_mut().find(|b| {
                b.finder == finder
                    && b.left.0 == left.0
                    && b.right.map(|p| p.0) == right.map(|p| p.0)
                    && b.reverse == line.reverse
                    && (b.angle - line.angle).abs() < 0.01
                    && (b.lo - lo).abs() < (hi - lo) * 0.2
                    && (b.hi - hi).abs() < (hi - lo) * 0.2
                    && line.cross - b.bottom <= line.step * 3.
            }) {
                if b.line != line.line {
                    b.support += 1;
                    b.line = line.line;
                    b.bottom = line.cross;
                    b.lo = b.lo.min(lo);
                    b.hi = b.hi.max(hi);
                    b.last = [lo, hi];
                }
            } else if self.blocks.len() < 2048 {
                self.blocks.push(Block {
                    finder,
                    left,
                    right,
                    module: r[k + 8..k + 13].iter().sum::<f32>() / 15.,
                    lo,
                    hi,
                    first: [lo, hi],
                    last: [lo, hi],
                    top: line.cross,
                    bottom: line.cross,
                    angle: line.angle,
                    reverse: line.reverse,
                    support: 1,
                    line: line.line,
                });
            }
        }
    }
    #[must_use]
    pub fn finish(self, step: f32) -> (Vec<crate::Detection>, bool) {
        let mut out = Vec::new();
        let mut attempts = 0;
        for (i, root) in self
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| b.finder == 1 && b.support >= 2 && b.right.is_some())
        {
            let symbols = root.left.0 / 211 + 4;
            if !(4..=22).contains(&symbols) {
                continue;
            }
            let sequence = SEQUENCES[(symbols - 3) / 2];
            let mut path = vec![i];
            self.search(sequence, symbols, &mut path, &mut attempts, &mut out, step);
            if attempts >= 10000 || out.len() >= MAX_ASSEMBLED {
                break;
            }
        }
        let limited = attempts >= 10000 || self.blocks.len() >= 2048 || out.len() >= MAX_ASSEMBLED;
        (out, limited)
    }
    #[expect(
        clippy::too_many_lines,
        reason = "The recursive DataBar assembly shares path, checksum and attempt budget; splitting the search would obscure backtracking invariants."
    )]
    fn search(
        &self,
        sequence: &[usize],
        symbols: usize,
        path: &mut Vec<usize>,
        attempts: &mut usize,
        out: &mut Vec<crate::Detection>,
        step: f32,
    ) {
        *attempts += 1;
        if *attempts >= 10000 || out.len() >= MAX_ASSEMBLED {
            return;
        }
        let root = &self.blocks[path[0]];
        if path.len() == symbols.div_ceil(2) {
            let mut words = Vec::new();
            let mut checksum = 0;
            for (i, &index) in path.iter().enumerate() {
                let b = &self.blocks[index];
                for (side, p) in [Some(b.left), b.right].into_iter().enumerate() {
                    if i == 0 && side == 0 || i * 2 + side >= symbols {
                        continue;
                    }
                    let Some(p) = p else {
                        return;
                    };
                    words.push(p.0);
                    let row = 2 * (b.finder - 1) - usize::from(side == 0);
                    let mut weight = 1;
                    for _ in 0..row * 8 {
                        weight = weight * 3 % 211;
                    }
                    for width in p.1 {
                        checksum += width as usize * weight;
                        weight = weight * 3 % 211;
                    }
                }
            }
            if checksum % 211 != root.left.0 % 211 {
                return;
            }
            let Some(text) = payload(&words) else {
                return;
            };
            let pieces: Vec<_> = path
                .iter()
                .map(|&i| {
                    let b = &self.blocks[i];
                    (b.first, b.last, b.top, b.bottom)
                })
                .collect();
            // Same-row symbols are handled by the direct reader. This assembly
            // is only for separated rows, avoiding a second geometry per read.
            // Lines at a slant see the blocks of one row at shifting places
            // across them, but at one place along the bars: the middles of
            // the first and the last block lie within a line of each other
            // along the bars, or the blocks themselves overlap there.
            let slant = crate::databar::pooled_slant(&pieces);
            let norm = slant.hypot(1.);
            let [first, last] = [pieces[0], pieces[pieces.len() - 1]];
            let middles = |(start, end, top, bottom): crate::databar::Piece| {
                let along =
                    |ends: [f32; 2], y: f32| (slant * f32::midpoint(ends[0], ends[1]) + y) / norm;
                let [from, to] = [along(start, top), along(end, bottom)];
                [from.min(to), from.max(to)]
            };
            let [first_middle, last_middle] = [middles(first), middles(last)];
            let [first_bounds, last_bounds] =
                [first, last].map(|piece| crate::databar::bar_bounds(&piece, slant));
            if first_middle[0].max(last_middle[0]) <= first_middle[1].min(last_middle[1]) + step
                || first_bounds[2].max(last_bounds[2]) < first_bounds[3].min(last_bounds[3])
            {
                return;
            }
            let c = root.angle.cos();
            let s = root.angle.sin();
            let polygon = crate::databar::slanted_outline(&pieces, step)
                .map(|[x, y]| [x * c - y * s, x * s + y * c]);
            out.push(crate::Detection {
                assembled_rows: true,
                bytes: None,
                structured_append: None,
                reader_initialization: false,
                linked: linked(&words),
                addon: None,
                codabar_start_stop: None,
                format: "DataBarExpanded".into(),
                text,
                polygon,
                support: path.iter().map(|&i| self.blocks[i].support).sum(),
                error: path.iter().map(|&i| self.blocks[i].left.2).sum::<f32>()
                    / crate::numeric::usize_f32(path.len()),
                gs1: true,
            });
            return;
        }
        let previous = &self.blocks[*path.last().unwrap()];
        // The extent of the rows so far along the first one.
        let above = path
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |e, &i| {
                (e.0.min(self.blocks[i].lo), e.1.max(self.blocks[i].hi))
            });
        // Blocks in the first row: all so far until one starts a second row.
        let width = path
            .windows(2)
            .position(|pair| !same_row(&self.blocks[pair[0]], &self.blocks[pair[1]], step))
            .map_or(path.len(), |i| i + 1);
        let mirror = mirrored(path.len(), width, symbols.div_ceil(2));
        for (i, b) in self.blocks.iter().enumerate() {
            if b.finder != sequence[path.len()]
                || b.support < 2
                || path.contains(&i)
                || (b.angle - root.angle).abs() > 0.01
                || !(0.65..=1.5).contains(&(b.module / root.module))
            {
                continue;
            }
            if same_row(previous, b, step) {
                if b.reverse != previous.reverse || row_gap(previous, b).abs() > b.module * 6. {
                    continue;
                }
            } else {
                // Measured from the block of the row above that it lies under:
                // along a row that the lines cross at a slant, the previous
                // block sits higher or lower.
                let overlap = |a: &Block| a.hi.min(b.hi) - a.lo.max(b.lo);
                let over = path
                    .iter()
                    .rev()
                    .map(|&i| &self.blocks[i])
                    .find(|&a| overlap(a) > 0.)
                    .map_or(previous, |row| {
                        path.iter()
                            .map(|&i| &self.blocks[i])
                            .filter(|&a| same_row(row, a, step))
                            .max_by(|p, q| overlap(p).total_cmp(&overlap(q)))
                            .unwrap_or(row)
                    });
                let progression = ((b.top + b.bottom) - (over.top + over.bottom)) / 2.
                    * if root.reverse { -1. } else { 1. };
                let height = (over.bottom - over.top).max(b.bottom - b.top);
                // A block of two finders also reads backwards, as the partner
                // finder with swapped characters, in a direction its row
                // cannot have; the weak checksum alone lets that through.
                if (b.reverse != root.reverse) != mirror
                    || progression <= 0.
                    || !lies_under(above, (b.lo, b.hi))
                    || progression > height + b.module * 25.
                    || ((b.lo + b.hi) - (root.lo + root.hi)).abs()
                        > root.module * crate::numeric::usize_f32(symbols) * 55.
                {
                    continue;
                }
            }
            path.push(i);
            self.search(sequence, symbols, path, attempts, out, step);
            path.pop();
            if *attempts >= 10000 || out.len() >= MAX_ASSEMBLED {
                return;
            }
        }
    }
}

#[cfg(test)]
mod stacked_instance_tests {
    use super::*;

    #[test]
    fn stacked_rows_are_read_in_their_printed_direction() {
        let character = |value| {
            let p = table().iter().find(|p| p.value == value).unwrap();
            (value, p.widths, 0.)
        };
        // Eight characters in two rows of two blocks: finders 1, 6 over 3, 8.
        let words = [512, 0, 0, 0, 0, 0, 0];
        let mut checksum = 0;
        for (word, row) in words.into_iter().zip([0, 9, 10, 3, 4, 13, 14]) {
            let mut weight = 1;
            for _ in 0..row * 8 {
                weight = weight * 3 % 211;
            }
            for width in character(word).1 {
                checksum += usize::from(width) * weight;
                weight = weight * 3 % 211;
            }
        }
        let check = character(4 * 211 + checksum % 211);
        let block = |finder, left, lo, top, reverse| Block {
            finder,
            left,
            right: Some(character(0)),
            module: 1.,
            lo,
            hi: lo + 49.,
            first: [lo, lo + 49.],
            last: [lo, lo + 49.],
            top,
            bottom: top + 34.,
            angle: 0.,
            reverse,
            support: 3,
            line: 0,
        };
        let reads = |second: [f32; 2], reverse| {
            let mut first = block(1, check, 0., 0., false);
            first.right = Some(character(512));
            let blocks = vec![
                first,
                block(6, character(0), 49., 0., false),
                block(3, character(0), second[0], 37., reverse),
                block(8, character(0), second[1], 37., reverse),
            ];
            Stacked { blocks }.finish(1.).0.len()
        };
        // The second row is printed mirrored, so it runs from right to left.
        assert_eq!(reads([49., 0.], true), 1);
        // The same characters read from left to right are no such row.
        assert_eq!(reads([0., 49.], false), 0);
    }

    #[test]
    fn stacked_rows_read_on_lines_at_a_slant() {
        let character = |value| {
            let p = table().iter().find(|p| p.value == value).unwrap();
            (value, p.widths, 0.)
        };
        let words = [512, 0, 0, 0, 0, 0, 0];
        let mut checksum = 0;
        for (word, row) in words.into_iter().zip([0, 9, 10, 3, 4, 13, 14]) {
            let mut weight = 1;
            for _ in 0..row * 8 {
                weight = weight * 3 % 211;
            }
            for width in character(word).1 {
                checksum += usize::from(width) * weight;
                weight = weight * 3 % 211;
            }
        }
        let check = character(4 * 211 + checksum % 211);
        let reads = |degrees: f32| {
            let (sin, cos) = degrees.to_radians().sin_cos();
            // A block printed at `lo` along its row and `top` across, seen on
            // lines turned by `degrees` against the rows: from the first to the
            // last line that crosses all of it.
            let block = |finder, left, lo: f32, top: f32, reverse| {
                let edges = [lo, lo + 49.];
                let range = |v: f32| edges.map(|u| v * cos - u * sin);
                let first_line = range(top)[0].max(range(top)[1]);
                let last_line = range(top + 34.)[0].min(range(top + 34.)[1]);
                let at = |y: f32| edges.map(|u| u / cos + y * sin / cos);
                let (first, last) = (at(first_line), at(last_line));
                Block {
                    finder,
                    left,
                    right: Some(character(0)),
                    module: 1.,
                    lo: first[0].min(last[0]),
                    hi: first[1].max(last[1]),
                    first,
                    last,
                    top: first_line,
                    bottom: last_line,
                    angle: 0.,
                    reverse,
                    support: 3,
                    line: 0,
                }
            };
            let mut first = block(1, check, 0., 0., false);
            first.right = Some(character(512));
            let blocks = vec![
                first,
                block(6, character(0), 49., 0., false),
                block(3, character(0), 49., 37., true),
                block(8, character(0), 0., 37., true),
            ];
            Stacked { blocks }.finish(1.).0
        };
        for degrees in [-12., -6., 0., 6., 12.] {
            let read = reads(degrees);
            assert_eq!(read.len(), 1, "{degrees}");
            // The outline follows the rows, not the lines, within the degree
            // that the slant of so small a symbol is shrunk toward upright.
            let [a, b] = [read[0].polygon[0], read[0].polygon[1]];
            let turn = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees();
            assert!((turn + degrees).abs() < 1., "{degrees} {turn}");
        }
    }

    #[test]
    fn every_second_row_of_an_even_number_of_blocks_is_mirrored() {
        let rows = |width, blocks| -> Vec<bool> {
            (0..blocks).map(|i| mirrored(i, width, blocks)).collect()
        };
        assert_eq!(rows(1, 3), [false; 3]);
        assert_eq!(rows(3, 5), [false; 5]);
        assert_eq!(rows(2, 4), [false, false, true, true]);
        // A short last row of an odd number of blocks stays upright.
        assert_eq!(rows(2, 3), [false; 3]);
        assert_eq!(rows(4, 7), [false; 7]);
        assert_eq!(rows(4, 6), [false, false, false, false, true, true]);
        assert_eq!(rows(2, 6), [false, false, true, true, false, false]);
    }

    #[test]
    fn ranked_distinct_preserves_identical_stacked_instances() {
        let character = |value| {
            let p = table().iter().find(|p| p.value == value).unwrap();
            (value, p.widths, 0.)
        };
        // Compressed GTIN and weight, encoded with actual character patterns.
        let words = [512, 0, 0, 0, 0];
        let mut checksum = 0;
        for (word, row) in words.into_iter().zip([0, 5, 6, 3, 4]) {
            let mut weight = 1;
            for _ in 0..row * 8 {
                weight = weight * 3 % 211;
            }
            for width in character(word).1 {
                checksum += usize::from(width) * weight;
                weight = weight * 3 % 211;
            }
        }
        let check = character(2 * 211 + checksum % 211);
        let block = |finder, left, right, lo, top| Block {
            finder,
            left,
            right: Some(right),
            module: 1.,
            lo,
            hi: lo + 49.,
            first: [lo, lo + 49.],
            last: [lo, lo + 49.],
            top,
            bottom: top + 34.,
            angle: 0.,
            reverse: false,
            support: 3,
            line: 0,
        };
        // Scan order sees both upper rows before either lower row. The broad
        // cross-row search admits mixed paths as well as the two real symbols.
        let stacked = Stacked {
            blocks: vec![
                block(1, check, character(512), 0., 0.),
                block(4, character(0), character(0), 49., 0.),
                block(1, check, character(512), 140., 0.),
                block(4, character(0), character(0), 189., 0.),
                block(3, character(0), character(0), 1., 37.),
                block(3, character(0), character(0), 141., 37.),
            ],
        };
        let (mut reads, limited) = Stacked {
            blocks: stacked.blocks.clone(),
        }
        .finish(1.);
        assert!(!limited);
        // Competing paths must reach the final support-ranked polygon filter.
        crate::linear_geometry::distinct(&mut reads);
        assert_eq!(reads.len(), 2);
        for (read, left) in reads.iter().zip([0., 140.]) {
            assert_eq!(read.text, "01900000000000033103000000");
            assert_eq!(read.support, 9);
            assert_eq!(
                read.polygon,
                [
                    [left, -0.5],
                    [left + 98., -0.5],
                    [left + 98., 71.5],
                    [left, 71.5]
                ]
            );
        }
        // Copies of a lower row multiply the paths: assembly stops at its cap.
        let mut blocks = stacked.blocks[..2].to_vec();
        blocks.extend((0..300).map(|_| block(3, character(0), character(0), 1., 37.)));
        let (reads, limited) = Stacked { blocks }.finish(1.);
        assert!(limited);
        assert_eq!(reads.len(), MAX_ASSEMBLED);
    }
}
