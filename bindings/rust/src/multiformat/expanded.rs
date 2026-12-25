//! Independent GS1 `DataBar Expanded` decoder, in one row or stacked, and GS1 bit parser.

use crate::Format;
use crate::multiformat::Detection;
use crate::multiformat::bit_reader::Bits;
use crate::multiformat::databar::{
    self, Characters, Place, ScanLine, check_sum, gtin, match_finder, weights,
};
use crate::multiformat::databar_tables::{
    EXPANDED_FINDERS as FINDERS, EXPANDED_SEQUENCES as SEQUENCES,
};
use crate::multiformat::gs1::element;
use crate::multiformat::linear::{Read, pattern_error};
use crate::multiformat::numeric::usize_f32;
use crate::multiformat::syntax::Syntax;
use std::sync::OnceLock;

type Character = databar::Character<8>;

pub(crate) fn characters() -> &'static Characters {
    static CHARACTERS: OnceLock<Characters> = OnceLock::new();
    CHARACTERS.get_or_init(|| {
        let groups = [
            (12, 7, [87, 4]),
            (10, 5, [52, 20]),
            (8, 4, [30, 52]),
            (6, 3, [10, 104]),
            (4, 1, [1, 108]),
        ];
        Characters::new([8, 17], &groups, 0, 1)
    })
}

/// The GTIN of a leading digit and the twelve digits in the next forty bits.
fn compressed_gtin(bits: &mut Bits<'_>, leading: usize) -> Option<String> {
    let mut value = leading as u64;
    for _ in 0..4 {
        let digits = bits.take(10).filter(|&digits| digits < 1000)?;
        value = value * 1000 + digits as u64;
    }
    Some(gtin(value))
}

/// The separator of fields of variable length.
const GS: char = '\u{1d}';

/// How the general-purpose field goes on.
#[derive(Clone, Copy, PartialEq)]
enum Encodation {
    Numeric,
    Alphanumeric,
    Iso646,
}

/// The general-purpose field of `bits`, which starts in alphanumeric instead of numeric
/// encodation if `alphanumeric`. A separator returns to numeric encodation if
/// `reset_separator`.
pub(crate) fn general(
    bits: &mut Bits<'_>,
    alphanumeric: bool,
    reset_separator: bool,
) -> Option<String> {
    use Encodation::{Alphanumeric, Iso646, Numeric};
    /// The digit `value`, or a separator for ten.
    fn numeric(value: usize) -> Option<char> {
        match value {
            10 => Some(GS),
            _ => char::from_digit(u32::try_from(value).ok()?, 10),
        }
    }
    let ascii = |value: usize| u8::try_from(value).ok().map(char::from);
    let mut encodation = if alphanumeric { Alphanumeric } else { Numeric };
    let mut out = String::new();
    while bits.remaining() > 0 {
        if encodation == Numeric {
            if bits.remaining() < 7 {
                // A last digit; zero is the start of a latch that fills the symbol.
                if let Some(value @ 1..) = bits.take(4) {
                    out.push(numeric(value - 1)?);
                }
                break;
            }
            if bits.peek(4) == Some(0) {
                bits.take(4)?;
                encodation = Alphanumeric;
                continue;
            }
            let value = bits.take(7)?.checked_sub(8)?;
            out.push(numeric(value / 11)?);
            out.push(numeric(value % 11)?);
            continue;
        }
        if bits.peek(3) == Some(0) {
            bits.take(3)?;
            encodation = Numeric;
            continue;
        }
        match (bits.peek(5), encodation) {
            (None, _) => break,
            (Some(4), _) => {
                bits.take(5)?;
                // Two latches in a row cancel out: no encoder writes them, so
                // they are the pad pattern, and what follows is fill.
                if bits.peek(5) == Some(4) {
                    break;
                }
                encodation = if encodation == Alphanumeric {
                    Iso646
                } else {
                    Alphanumeric
                };
            }
            (Some(value @ 5..=15), _) => {
                bits.take(5)?;
                out.push(numeric(value - 5)?);
                if value == 15 && reset_separator {
                    encodation = Numeric;
                }
            }
            (_, Alphanumeric) => out.push(match bits.take(6)? {
                value @ 32..=57 => ascii(value + 33)?,
                value => char::from(*b"*,-./".get(value.checked_sub(58)?)?),
            }),
            _ => {
                let letter = match bits.peek(7)? {
                    value @ 64..=89 => value + 1,
                    value @ 90..=115 => value + 7,
                    _ => {
                        let value = bits.take(8)?.checked_sub(232)?;
                        out.push(char::from(*b"!\"%&'()*+,-./:;<=>?_ ".get(value)?));
                        continue;
                    }
                };
                bits.take(7)?;
                out.push(ascii(letter)?);
            }
        }
    }
    out.truncate(out.trim_end_matches(GS).len());
    Some(out)
}

fn payload_mode(words: &[usize], reset_separator: bool) -> Option<String> {
    let stream: Vec<bool> = words
        .iter()
        .flat_map(|&v| (0..12).rev().map(move |i| (v >> i) & 1 != 0))
        .collect();
    // The first bit is the linkage flag.
    let mut bits = Bits::new(stream.get(1..)?);
    let symbols = words.len() + 1;
    let length = (symbols % 2) * 2 + usize::from(symbols > 14);
    let general = |bits: &mut Bits<'_>| general(bits, false, reset_separator);
    // The next bits give the method; some end with the length of the symbol in two bits.
    let header = bits.peek(7)?;
    let text = match header {
        // 1vv: a GTIN and more.
        64.. => {
            if bits.take(3)? & 3 != length {
                return None;
            }
            let leading = bits.take(4).filter(|&digit| digit < 10)?;
            compressed_gtin(&mut bits, leading)? + &general(&mut bits)?
        }
        // 00vv: no GTIN.
        ..32 => {
            if bits.take(4)? & 3 != length {
                return None;
            }
            general(&mut bits)?
        }
        // 0100 and 0101: a weight in kilograms and in pounds.
        32..48 => {
            bits.take(4)?;
            let gtin = compressed_gtin(&mut bits, 9)?;
            match (header < 40, bits.take(15)?) {
                (true, weight) => format!("{gtin}3103{weight:06}"),
                (false, weight @ ..10000) => format!("{gtin}3202{weight:06}"),
                (false, weight) => format!("{gtin}3203{:06}", weight - 10000),
            }
        }
        // 01100vv and 01101vv: a price, and one with its currency.
        48..56 => {
            if bits.take(7)? & 3 != length {
                return None;
            }
            let gtin = compressed_gtin(&mut bits, 9)?;
            let precision = bits.take(2)?;
            let price = if header < 52 {
                format!("392{precision}")
            } else {
                let currency = bits.take(10).filter(|&currency| currency < 1000)?;
                format!("393{precision}{currency:03}")
            };
            gtin + &price + &general(&mut bits)?
        }
        // 0111xxx: a weight in kilograms or pounds and one of four kinds of date.
        56.. => {
            bits.take(7)?;
            let gtin = compressed_gtin(&mut bits, 9)?;
            let weight = bits.take(20).filter(|&weight| weight < 1_000_000)?;
            let unit = 310 + header % 2 * 10;
            let weight = format!("{unit}{}{:06}", weight / 100_000, weight % 100_000);
            let date = match bits.take(16)? {
                38400 => String::new(),
                date @ ..38400 => {
                    let (year, month, day) = (date / 384, date / 32 % 12 + 1, date % 32);
                    format!("{}{year:02}{month:02}{day:02}", 11 + (header - 56) / 2 * 2)
                }
                _ => return None,
            };
            gtin + &weight + &date
        }
    };
    (!text.is_empty()).then_some(text)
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
        let Some(element) = element(&bytes[at..]) else {
            return false;
        };
        at += element.identifier;
        let length = element.fixed.unwrap_or_else(|| {
            bytes[at..]
                .iter()
                .position(|&b| b == 29)
                .unwrap_or(bytes.len() - at)
        });
        if length == 0 || length > element.maximum || at + length > bytes.len() {
            return false;
        }
        if element.numeric && !bytes[at..at + length].iter().all(u8::is_ascii_digit) {
            return false;
        }
        at += length;
    }
    true
}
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

/// A finder with the character before it and the one after it, which the last block of a
/// symbol may lack.
#[derive(Clone, Copy)]
struct Block {
    /// Counted from one.
    finder: usize,
    left: Character,
    right: Option<Character>,
}

impl Block {
    /// The number of characters of the symbol that starts with this block: its first character
    /// gives it along with the check sum.
    fn symbols(&self) -> Option<usize> {
        Some(self.left.value / 211 + 4).filter(|symbols| (4..=22).contains(symbols))
    }
}

/// The character that ends with the first of the runs `r`.
fn turned(r: &[f32]) -> Option<Character> {
    let runs: [f32; 8] = std::array::from_fn(|i| r[7 - i]);
    characters().read(&runs)
}

/// The text of a symbol, and whether it is linked to a component of a GS1 Composite, if its
/// check sum is right.
fn text(blocks: &[Block]) -> Option<(String, bool)> {
    const WEIGHTS: [usize; 8 * 23] = weights(211);
    let check = blocks[0].left.value;
    let symbols = blocks[0].symbols()?;
    let mut words = Vec::new();
    let mut sum = 0;
    let sides = blocks.iter().flat_map(|block| [(block, 1), (block, 2)]);
    for (block, side) in sides.take(symbols).skip(1) {
        let character = if side == 1 {
            Some(block.left)
        } else {
            block.right
        }?;
        let row = 2 * block.finder + side - 4;
        sum += check_sum(&character.widths, &WEIGHTS[8 * row..]);
        words.push(character.value);
    }
    // The first data bit is the linkage flag (ISO/IEC 24724).
    let linked = words[0] >> 11 == 1;
    (sum % 211 == check % 211).then(|| Some((payload(&words)?, linked)))?
}

/// The single-row symbol whose first guard is the run `s`.
#[inline]
pub fn decode(runs: &[f32], s: usize) -> Option<Read> {
    let r = runs.get(s + 1..).filter(|r| r.len() > 13)?;
    if pattern_error(&r[8..], &FINDERS[0]) > 0.15 {
        return None;
    }
    let first = Block {
        finder: 1,
        left: characters().read(r)?,
        right: None,
    };
    let symbols = first.symbols()?;
    let sequence = SEQUENCES[(symbols - 3) / 2];
    // The last guard ends with a bar.
    let end = 5 * sequence.len() + 8 * symbols + 2 - sequence.len() % 2;
    if end > r.len() {
        return None;
    }
    let mut blocks = Vec::new();
    let mut error = 0.;
    for (i, &finder) in sequence.iter().enumerate() {
        let r = &r[21 * i..];
        let finder_error = pattern_error(&r[8..], &FINDERS[finder - 1]);
        if finder_error > 0.18 {
            return None;
        }
        let left = if i == 0 {
            first.left
        } else {
            characters().read(r)?
        };
        let right = if 2 * i + 1 < symbols {
            Some(turned(&r[13..])?)
        } else {
            None
        };
        error += finder_error + left.error + right.map_or(0., |right| right.error);
        blocks.push(Block {
            finder,
            left,
            right,
        });
    }
    let (text, linked) = text(&blocks)?;
    let error = error / usize_f32(symbols + blocks.len());
    // In a shadow the margin joins the outer bar, which then says nothing about the place.
    let module = r[8..13].iter().sum::<f32>() / 15.;
    let joined = |run: f32| usize::from(run > 3. * module);
    let ends = [s + joined(runs[s]), s + 1 + end - joined(r[end - 1])];
    Some(Read {
        syntax: Syntax::Gs1,
        linked,
        ..Read::new(Format::DataBarExpanded, text, ends, error)
    })
}

/// A block seen on some lines.
#[derive(Clone, Copy)]
struct Seen {
    block: Block,
    module: f32,
    place: Place,
}

impl Seen {
    /// Whether two blocks lie on the same scan lines, up to one line `step`.
    fn same_row(&self, other: &Self, step: f32) -> bool {
        let (a, b) = (&self.place, &other.place);
        a.top.max(b.top) <= a.bottom.min(b.bottom) + step
    }

    /// The space along the lines between this block and the `next` one of the same row, where
    /// both cross one line: lines at a slant to a row see its blocks at shifting places.
    fn gap(&self, next: &Self) -> f32 {
        let (a, b) = (&self.place, &next.place);
        let slant = databar::taller_slant(a, b);
        let cross = f32::midpoint(a.top.max(b.top), a.bottom.min(b.bottom));
        let at = |place: &Place, end: usize| place.first[end] + (cross - place.top) * slant;
        if b.reverse {
            at(a, 0) - at(b, 1)
        } else {
            at(b, 0) - at(a, 1)
        }
    }
}

/// Whether a block spanning `block` along the scan lines lies under the rows
/// spanning `above`, as the next row of a stacked symbol does. The blocks of
/// one row cut by slanted lines step along it instead.
fn lies_under(above: [f32; 2], block: [f32; 2]) -> bool {
    block[1].min(above[1]) - block[0].max(above[0]) >= (block[1] - block[0]) * 0.75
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

/// Most symbols assembled from one patch: the support-ranked duplicate filter that follows
/// compares every pair.
const MAX_ASSEMBLED: usize = 256;
/// Most sequences of blocks tried on one patch.
const MAX_PATHS: usize = 10_000;

/// The blocks of stacked symbols.
#[derive(Default)]
pub struct Stacked {
    blocks: Vec<Seen>,
}

impl Stacked {
    pub fn observe(&mut self, line: ScanLine<'_>) {
        for (k, r) in line.runs.windows(13).enumerate() {
            let finder = match_finder(&r[8..], &FINDERS, false).filter(|(_, error)| *error <= 0.15);
            let Some((finder, _)) = finder else {
                continue;
            };
            let Some(left) = characters().read(r) else {
                continue;
            };
            let right = line.runs.get(k + 13..k + 21).and_then(turned);
            let block = Block {
                finder: finder + 1,
                left,
                right,
            };
            let place = Place::new(&line, k, k + if right.is_some() { 21 } else { 13 });
            let values = |block: &Block| {
                let right = block.right.map(|right| right.value);
                (block.finder, block.left.value, right)
            };
            let known = self.blocks.iter_mut().any(|known| {
                values(&known.block) == values(&block) && known.place.join(&place, line.step * 3.)
            });
            if !known && self.blocks.len() < 2048 {
                self.blocks.push(Seen {
                    block,
                    module: r[8..].iter().sum::<f32>() / 15.,
                    place,
                });
            }
        }
    }

    pub fn finish(&self, step: f32) -> Vec<Detection> {
        let blocks = self.blocks.iter().filter(|seen| seen.place.support >= 2);
        let blocks: Vec<Seen> = blocks.copied().collect();
        let mut search = Search {
            blocks: &blocks,
            step,
            paths: 0,
            found: Vec::new(),
        };
        for first in &blocks {
            if first.block.finder == 1
                && first.block.right.is_some()
                && let Some(symbols) = first.block.symbols()
            {
                search.extend(&mut vec![*first], SEQUENCES[(symbols - 3) / 2]);
            }
        }
        search.found
    }
}

/// The search for the blocks that make up symbols.
struct Search<'a> {
    blocks: &'a [Seen],
    step: f32,
    paths: usize,
    found: Vec<Detection>,
}

impl Search<'_> {
    /// Tries every block that can follow those of `path`, up to the end of the finders of
    /// `sequence`.
    fn extend(&mut self, path: &mut Vec<Seen>, sequence: &[usize]) {
        self.paths += 1;
        if path.len() == sequence.len() {
            self.found.extend(self.symbol(path));
            return;
        }
        for next in self.blocks {
            if self.paths >= MAX_PATHS || self.found.len() >= MAX_ASSEMBLED {
                return;
            }
            if next.block.finder == sequence[path.len()] && self.follows(path, next, sequence.len())
            {
                path.push(*next);
                self.extend(path, sequence);
                path.pop();
            }
        }
    }

    /// Whether `next` lies where the block after those of `path` is printed in a symbol of
    /// `blocks` blocks.
    fn follows(&self, path: &[Seen], next: &Seen, blocks: usize) -> bool {
        let (first, previous) = (&path[0], &path[path.len() - 1]);
        if !(0.65..=1.5).contains(&(next.module / first.module)) {
            return false;
        }
        let place = &next.place;
        if previous.same_row(next, self.step) {
            return place.reverse == previous.place.reverse
                && previous.gap(next).abs() <= next.module * 6.;
        }
        // Blocks in the first row: all so far until one starts a second row.
        let width = path
            .windows(2)
            .position(|pair| !pair[0].same_row(&pair[1], self.step))
            .map_or(path.len(), |i| i + 1);
        // The extent of the rows so far along the lines.
        let above = [
            path.iter().fold(f32::INFINITY, |lo, a| lo.min(a.place.lo)),
            path.iter()
                .fold(f32::NEG_INFINITY, |hi, a| hi.max(a.place.hi)),
        ];
        // The block of the row above that it lies under: along a row that the lines cross at a
        // slant, the previous block sits higher or lower.
        let overlap = |a: &&Seen| a.place.hi.min(place.hi) - a.place.lo.max(place.lo);
        let row = path
            .iter()
            .rev()
            .find(|a| overlap(a) > 0.)
            .unwrap_or(previous);
        let over = path
            .iter()
            .filter(|a| row.same_row(a, self.step))
            .max_by(|a, b| overlap(a).total_cmp(&overlap(b)))
            .map_or(&row.place, |over| &over.place);
        let below = ((place.top + place.bottom) - (over.top + over.bottom)) / 2.
            * if first.place.reverse { -1. } else { 1. };
        let height = (over.bottom - over.top).max(place.bottom - place.top);
        // A block of two finders also reads backwards, as the partner
        // finder with swapped characters, in a direction its row
        // cannot have; the weak checksum alone lets that through.
        (place.reverse != first.place.reverse) == mirrored(path.len(), width, blocks)
            && below > 0.
            && below <= height + next.module * 25.
            && lies_under(above, [place.lo, place.hi])
    }

    /// The symbol of the blocks `path`, if they read and lie in more than one row: `decode`
    /// reads those in one.
    fn symbol(&self, path: &[Seen]) -> Option<Detection> {
        let blocks: Vec<Block> = path.iter().map(|seen| seen.block).collect();
        let places: Vec<Place> = path.iter().map(|seen| seen.place).collect();
        let (text, linked) = text(&blocks)?;
        // Lines at a slant see the blocks of one row at shifting places
        // across them, but at one place along the bars: the middles of
        // the first and the last block lie within a line of each other
        // along the bars, or the blocks themselves overlap there.
        let slant = databar::common_slant(&places);
        let apart = |a: &[[f32; 2]], b: &[[f32; 2]]| {
            let [a, b] = [a, b].map(|points| databar::bar_bounds(points, slant));
            a[0][1].max(b[0][1]) - a[1][1].min(b[1][1])
        };
        let (first, last) = (&places[0], &places[places.len() - 1]);
        if apart(&first.middles(), &last.middles()) <= self.step
            || apart(&first.corners(), &last.corners()) < 0.
        {
            return None;
        }
        let polygon = databar::outline(&places, self.step);
        let support = places.iter().map(|place| place.support).sum();
        let error = blocks.iter().map(|block| block.left.error).sum::<f32>();
        Some(Detection {
            assembled_rows: true,
            linked,
            syntax: Syntax::Gs1,
            ..Detection::new(
                Format::DataBarExpanded,
                text,
                polygon,
                support,
                error / usize_f32(blocks.len()),
            )
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::multiformat::linear_geometry;

    #[test]
    fn characters_have_all_values() {
        assert_eq!(characters().all::<8>().count(), 4096);
    }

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
        assert!(lies_under([100., 300.], [100., 300.]));
        assert!(lies_under([100., 300.], [110., 210.]));
        // The next block of an upright row that lines at 22.5 degrees cut in pieces.
        assert!(!lies_under([100., 200.], [190., 290.]));
        assert!(!lies_under([100., 200.], [260., 360.]));
    }

    fn character(value: usize) -> Character {
        Character {
            value,
            widths: characters().all().nth(value).unwrap(),
            error: 0.,
        }
    }
    /// The blocks of the symbol with the characters `words` after its check character.
    fn blocks(words: &[usize]) -> Vec<Block> {
        let symbols = words.len() + 1;
        let mut words = words.iter().map(|&word| character(word));
        let sequence = SEQUENCES[(symbols - 3) / 2].iter();
        let mut blocks: Vec<Block> = sequence
            .enumerate()
            .map(|(i, &finder)| Block {
                finder,
                left: if i == 0 {
                    character(0)
                } else {
                    words.next().unwrap()
                },
                right: words.next(),
            })
            .collect();
        let checks = (0..211).map(|sum| character((symbols - 4) * 211 + sum));
        let mut symbols = checks.map(|check| {
            blocks[0].left = check;
            blocks.clone()
        });
        symbols.find(|blocks| text(blocks).is_some()).unwrap()
    }
    /// A compressed GTIN and a weight in two rows of two blocks and in three blocks.
    fn four() -> Vec<Block> {
        blocks(&[512, 0, 0, 0, 0, 0, 0])
    }
    fn three() -> Vec<Block> {
        blocks(&[512, 0, 0, 0, 0])
    }

    /// The elements in modules of the two rows of a symbol, from a bar on.
    pub(crate) fn rows() -> Vec<Vec<u8>> {
        let widths = |block: &Block| {
            let right = block.right.unwrap().widths.into_iter().rev();
            let left = block
                .left
                .widths
                .into_iter()
                .chain(FINDERS[block.finder - 1]);
            left.chain(right).collect::<Vec<_>>()
        };
        let mut rows: Vec<Vec<u8>> = four()
            .chunks(2)
            .map(|row| [vec![1], widths(&row[0]), widths(&row[1]), vec![1, 1]].concat())
            .collect();
        rows[1].reverse();
        rows
    }

    #[test]
    fn rows_are_read_at_every_place_in_a_line() {
        for blocks in [three(), four()] {
            let mut runs = vec![30., 2.];
            for block in &blocks {
                runs.extend(block.left.widths.map(|width| f32::from(width) * 2.));
                runs.extend(FINDERS[block.finder - 1].map(|width| f32::from(width) * 2.));
                let right = block.right.unwrap().widths.into_iter().rev();
                runs.extend(right.map(|width| f32::from(width) * 2.));
            }
            runs.extend([2., 2.]);
            let end = runs.len() - blocks.len() % 2;
            let read = decode(&runs, 1).unwrap();
            assert_eq!(read.text, text(&blocks).unwrap().0);
            assert_eq!([read.start, read.end], [1, end]);
            // Margins in a shadow lie outside of the place.
            (runs[1], runs[end - 1]) = (40., 40.);
            let read = decode(&runs, 1).unwrap();
            assert_eq!([read.start, read.end], [2, end - 1]);
        }
    }

    /// `block` printed 49 pixels wide from `lo` on and 34 high from `top` on.
    fn seen(block: Block, [lo, top]: [f32; 2], reverse: bool) -> Seen {
        Seen {
            block,
            module: 1.,
            place: Place::upright([lo, lo + 49.], [top, top + 34.], 3, reverse),
        }
    }

    #[test]
    fn stacked_rows_are_read_in_their_printed_direction() {
        let reads = |second: [f32; 2], reverse| {
            let places = [0., 49.].map(|lo| [lo, 0.]);
            let places = places.into_iter().chain(second.map(|lo| [lo, 37.]));
            let blocks = four().into_iter().zip(places).enumerate();
            let blocks = blocks.map(|(i, (block, place))| seen(block, place, reverse && i > 1));
            let blocks = blocks.collect();
            Stacked { blocks }.finish(1.).len()
        };
        // The second row is printed mirrored, so it runs from right to left.
        assert_eq!(reads([49., 0.], true), 1);
        // The same characters read from left to right are no such row.
        assert_eq!(reads([0., 49.], false), 0);
    }

    #[test]
    fn stacked_rows_read_on_lines_at_a_slant() {
        let reads = |degrees: f32| {
            let (sin, cos) = degrees.to_radians().sin_cos();
            // A block printed at `lo` along its row and `top` across, seen on
            // lines turned by `degrees` against the rows: from the first to the
            // last line that crosses all of it.
            let slanted = |block, [lo, top]: [f32; 2], reverse| {
                let edges = [lo, lo + 49.];
                let range = |v: f32| edges.map(|u| v * cos - u * sin);
                let first_line = range(top)[0].max(range(top)[1]);
                let last_line = range(top + 34.)[0].min(range(top + 34.)[1]);
                let at = |y: f32| edges.map(|u| u / cos + y * sin / cos);
                let (first, last) = (at(first_line), at(last_line));
                let mut seen = seen(block, [lo, top], reverse);
                seen.place = Place {
                    first,
                    last,
                    lo: first[0].min(last[0]),
                    hi: first[1].max(last[1]),
                    top: first_line,
                    bottom: last_line,
                    ..seen.place
                };
                seen
            };
            let places = [[0., 0.], [49., 0.], [49., 37.], [0., 37.]];
            let blocks = four().into_iter().zip(places);
            let blocks = blocks.map(|(block, place)| slanted(block, place, place[1] > 0.));
            let blocks = blocks.collect();
            Stacked { blocks }.finish(1.)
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
    fn equal_stacked_symbols_side_by_side_are_two_reads() {
        // Scan order sees both upper rows before either lower row. The broad
        // cross-row search admits mixed paths as well as the two real symbols.
        let [a, b, c]: [Block; 3] = three().try_into().ok().unwrap();
        let blocks = vec![
            seen(a, [0., 0.], false),
            seen(b, [49., 0.], false),
            seen(a, [140., 0.], false),
            seen(b, [189., 0.], false),
            seen(c, [1., 37.], false),
            seen(c, [141., 37.], false),
        ];
        // Copies of a lower row multiply the paths: assembly stops at its cap.
        let copies = std::iter::repeat_n(blocks[4], 300);
        let copies = blocks[..2].iter().copied().chain(copies).collect();
        assert_eq!(Stacked { blocks: copies }.finish(1.).len(), MAX_ASSEMBLED);
        let mut reads = Stacked { blocks }.finish(1.);
        // Competing paths must reach the final support-ranked polygon filter.
        linear_geometry::distinct(&mut reads);
        assert_eq!(reads.len(), 2);
        for (read, left) in reads.iter().zip([0., 140.]) {
            assert_eq!(read.text, "01900000000000033103000000");
            assert_eq!(read.support, 9);
            let (right, bottom) = (left + 98., 71.5);
            let corners = [[left, -0.5], [right, -0.5], [right, bottom], [left, bottom]];
            assert_eq!(read.polygon, corners);
        }
    }
}
