//! `DotCode` (AIM ISS `DotCode` Rev. 4.0) symbol decoding: dot order, five-of-nine
//! codewords, Reed-Solomon over GF(113), data masks and the code sets.
//!
//! A symbol is a checkerboard of dot positions, those with an even sum of
//! column and row, on a grid of 5 to 200 columns and rows whose sum is odd. The
//! dot positions are read along the rows from the bottom when the height is odd
//! and down the columns when it is even, with the six corner positions last. The
//! stream is a two-dot mask number followed by codewords of nine dots, five of
//! them printed. The mask word, data and check words form one or more
//! interleaved Reed-Solomon codes. The dot patterns are the standard's constants
//! as published in Zint's `backend/dotcode.c` (BSD-3-Clause), whose encoder
//! served as cross-check for the layout and test symbols.
use crate::multiformat::qr::Payload;
use crate::multiformat::syntax::Syntax;
use crate::multiformat::{StructuredAppend, encoding, reed_prime};

/// Fewest and most columns or rows.
pub const SIZES: std::ops::RangeInclusive<usize> = 5..=200;

const GF: usize = 113;
/// Largest Reed-Solomon block.
const BLOCK: usize = GF - 1;
/// Dots of a codeword.
const WORD: usize = 9;
/// Printed dots of a codeword.
const PRINTED: u32 = 5;

/// Symbol character dot patterns (Annex C).
#[rustfmt::skip]
const DOT_PATTERNS: [u16; GF] = [
    0x155, 0x0ab, 0x0ad, 0x0b5, 0x0d5, 0x156, 0x15a, 0x16a, 0x1aa, 0x0ae,
    0x0b6, 0x0ba, 0x0d6, 0x0da, 0x0ea, 0x12b, 0x12d, 0x135, 0x14b, 0x14d,
    0x153, 0x159, 0x165, 0x169, 0x195, 0x1a5, 0x1a9, 0x057, 0x05b, 0x05d,
    0x06b, 0x06d, 0x075, 0x097, 0x09b, 0x09d, 0x0a7, 0x0b3, 0x0b9, 0x0cb,
    0x0cd, 0x0d3, 0x0d9, 0x0e5, 0x0e9, 0x12e, 0x136, 0x13a, 0x14e, 0x15c,
    0x166, 0x16c, 0x172, 0x174, 0x196, 0x19a, 0x1a6, 0x1ac, 0x1b2, 0x1b4,
    0x1ca, 0x1d2, 0x1d4, 0x05e, 0x06e, 0x076, 0x07a, 0x09e, 0x0bc, 0x0ce,
    0x0dc, 0x0e6, 0x0ec, 0x0f2, 0x0f4, 0x117, 0x11b, 0x11d, 0x127, 0x133,
    0x139, 0x147, 0x163, 0x171, 0x18b, 0x18d, 0x193, 0x199, 0x1a3, 0x1b1,
    0x1c5, 0x1c9, 0x1d1, 0x02f, 0x037, 0x03b, 0x03d, 0x04f, 0x067, 0x073,
    0x079, 0x08f, 0x0c7, 0x0e3, 0x0f1, 0x11e, 0x13c, 0x178, 0x18e, 0x19c,
    0x1b8, 0x1c6, 0x1cc,
];

/// Codeword of every nine-dot pattern, or `u8::MAX`.
const VALUES: [u8; 512] = {
    let mut values = [u8::MAX; 512];
    let mut word = 0u8;
    while (word as usize) < GF {
        values[DOT_PATTERNS[word as usize] as usize] = word;
        word += 1;
    }
    values
};

/// Whether `width` columns and `height` rows form a symbol grid.
pub fn valid_size(width: usize, height: usize) -> bool {
    SIZES.contains(&width)
        && SIZES.contains(&height)
        && (width + height) % 2 == 1
        && data_words(width * height / 2).is_some()
}

/// The six corner positions `[column, row]` in stream order.
fn corners(width: usize, height: usize) -> [[usize; 2]; 6] {
    let (right, bottom) = (width - 1, height - 1);
    if height % 2 == 1 {
        [
            [right - 1, 0],
            [right - 1, bottom],
            [right, 1],
            [right, bottom - 1],
            [0, 0],
            [0, bottom],
        ]
    } else {
        [
            [right, bottom - 1],
            [0, bottom - 1],
            [right - 1, bottom],
            [1, bottom],
            [right, 0],
            [0, 0],
        ]
    }
}

/// Grid indices (row-major) of the dot positions in stream order.
pub fn positions(width: usize, height: usize) -> Vec<usize> {
    let corners = corners(width, height);
    let mut out = Vec::with_capacity(width * height / 2);
    let mut push = |column: usize, row: usize| {
        if (column + row).is_multiple_of(2) && !corners.contains(&[column, row]) {
            out.push(row * width + column);
        }
    };
    if height % 2 == 1 {
        for row in (0..height).rev() {
            (0..width).for_each(|column| push(column, row));
        }
    } else {
        for column in 0..width {
            (0..height).for_each(|row| push(column, row));
        }
    }
    out.extend(corners.map(|[column, row]| row * width + column));
    out
}

/// Data codewords of a symbol with `dots` dot positions, or `None` when it
/// is too small.
fn data_words(dots: usize) -> Option<usize> {
    let words = dots.checked_sub(2)? / WORD;
    // A symbol has `data + 3 + data / 2` data and check words, which skips
    // every third total; those leave nine or more spare dots.
    let total = |data: usize| data + 3 + data / 2;
    [words, words.saturating_sub(1)].into_iter().find_map(|n| {
        let data = (n.checked_sub(3)? * 2).div_ceil(3);
        (data > 0 && total(data) == n).then_some(data)
    })
}

/// A codeword as read from its dots.
#[derive(Clone, Copy)]
struct Word {
    value: usize,
    /// The thresholded dots are no codeword.
    invalid: bool,
    /// Confidence: how far the least certain dot is from the threshold, or
    /// the lead of the best pattern over the next one when invalid.
    margin: f32,
}

/// The codeword of nine dot darkness values (threshold one half).
fn word(dots: &[f32]) -> Word {
    let mut pattern = 0usize;
    let mut certain = f32::INFINITY;
    for &dot in dots {
        pattern = pattern << 1 | usize::from(dot > 0.5);
        certain = certain.min((dot - 0.5).abs());
    }
    if VALUES[pattern] != u8::MAX {
        return Word {
            value: usize::from(VALUES[pattern]),
            invalid: false,
            margin: certain,
        };
    }
    // The pattern with the darkest five of its dots.
    let mut best = (f32::NEG_INFINITY, f32::NEG_INFINITY, 0);
    for (value, &candidate) in DOT_PATTERNS.iter().enumerate() {
        debug_assert_eq!(candidate.count_ones(), PRINTED);
        let score: f32 = dots
            .iter()
            .enumerate()
            .filter(|(i, _)| candidate >> (WORD - 1 - i) & 1 == 1)
            .map(|(_, &dot)| dot)
            .sum();
        if score > best.0 {
            best = (score, best.0, value);
        } else if score > best.1 {
            best.1 = score;
        }
    }
    Word {
        value: best.2,
        invalid: true,
        margin: best.0 - best.1,
    }
}

/// Check words that error correction must leave unused, so that short codes do
/// not accept noise.
fn reserve(ecc: usize) -> usize {
    if ecc <= 6 { 2 } else { 1 }
}

/// The values of a Reed-Solomon block after correction.
fn correct(words: &[Word], ecc: usize) -> Option<Vec<usize>> {
    let invalid: Vec<usize> = (0..words.len()).filter(|&i| words[i].invalid).collect();
    let mut weakest: Vec<usize> = (0..words.len()).collect();
    weakest.sort_by(|&a, &b| {
        let [a, b] = [a, b].map(|i| (!words[i].invalid, words[i].margin));
        a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
    });
    let budget = ecc - reserve(ecc);
    // Invalid patterns as erasures, then as guesses, then the least certain
    // half of the check words' worth.
    let attempts: [&[usize]; 3] = [&invalid, &[], &weakest[..(ecc / 2).min(weakest.len())]];
    let mut attempts = attempts
        .into_iter()
        .filter(|erasures| erasures.len() <= budget);
    attempts.find_map(|erasures| {
        let mut code: Vec<usize> = words.iter().map(|w| w.value).collect();
        reed_prime::correct_dots(&mut code, ecc, erasures)?;
        let is_error = |i: &usize| code[*i] != words[*i].value && !erasures.contains(i);
        let errors = (0..code.len()).filter(is_error).count();
        (errors * 2 + erasures.len() <= budget).then_some(code)
    })
}

/// A decoded symbol.
pub struct Read {
    pub payload: Payload,
    /// Check codewords.
    pub check_words: usize,
}

/// Decode a grid of `width` columns and `height` rows, a [`valid_size`]. `dots` holds the
/// darkness of every position, row-major, with the threshold at one half;
/// positions with an odd sum of column and row are not read.
pub fn decode_grid(dots: &[f32], width: usize, height: usize) -> Option<Read> {
    let stream: Vec<f32> = positions(width, height).iter().map(|&i| dots[i]).collect();
    let data = data_words(stream.len())?;
    let ecc = 3 + data / 2;
    let mut words = vec![Word {
        value: usize::from(stream[0] > 0.5) * 2 + usize::from(stream[1] > 0.5),
        invalid: false,
        margin: (stream[0] - 0.5).abs().min((stream[1] - 0.5).abs()),
    }];
    let printed = stream[2..].as_chunks::<WORD>().0.iter();
    words.extend(printed.take(data + ecc).map(|dots| word(dots)));
    // A quarter of invalid patterns exceeds the capacity of every code.
    if words.iter().filter(|w| w.invalid).count() > ecc {
        return None;
    }
    let step = words.len().div_ceil(BLOCK);
    let mut code = vec![0; words.len()];
    for start in 0..step {
        let block: Vec<Word> = words.iter().skip(start).step_by(step).copied().collect();
        let block_data = (1 + data - start).div_ceil(step);
        let block = correct(&block, block.len() - block_data)?;
        for (value, corrected) in code[start..].iter_mut().step_by(step).zip(block) {
            *value = corrected;
        }
    }
    // In a grid that is too large the smaller symbol often passes the checks, too: the words that
    // nobody printed come out as zeros, and its first check words as data.
    let last = code.len() - 1;
    if code[last] == 0 && !has_dots(&stream, last, 0) {
        return None;
    }
    let is_damaged =
        |&i: &usize| code[i] != words[i].value && !(i > 0 && has_dots(&stream, i, code[i]));
    let corrected = (0..code.len()).filter(is_damaged).count();
    let weight = *[0, 3, 7, 17].get(code[0])?;
    let message = code[1..=data].iter().enumerate();
    let message: Vec<usize> = message
        .map(|(j, &c)| (c + GF - j * weight % GF) % GF)
        .collect();
    Some(Read {
        payload: Payload {
            corrected,
            ..parse(&message)?
        },
        check_words: ecc,
    })
}

/// Whether the dots read of codeword `at` are those of `value`, but for printed corners: the
/// mask variants 4 to 7 print the six corners whether their codewords have a dot there or
/// not, so these are no damage.
fn has_dots(stream: &[f32], at: usize, value: usize) -> bool {
    let first = 2 + (at - 1) * WORD;
    (0..WORD).all(|k| {
        let printed = DOT_PATTERNS[value] >> (WORD - 1 - k) & 1 == 1;
        let read = stream[first + k] > 0.5;
        read == printed || read && first + k >= stream.len() - 6
    })
}

/// Code set of the message state machine.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Set {
    A,
    B,
    C,
    Binary,
}

/// Message state: the bytes read so far and their character sets.
struct Message<'a> {
    words: std::slice::Iter<'a, usize>,
    bytes: Vec<u8>,
    text: String,
    segment: usize,
    /// The character set that the message names.
    eci: Option<usize>,
    /// Pending base-103 digits of the binary set.
    binary: Vec<usize>,
    /// Bytes still missing of an ECI number in binary data, and those read.
    binary_eci: Option<(u16, usize)>,
}

impl Message<'_> {
    fn next(&mut self) -> Option<usize> {
        self.words.next().copied()
    }

    fn pairs(&mut self, count: usize) -> Option<()> {
        for _ in 0..count {
            let value = self.next().filter(|&v| v < 100)?;
            self.pair(value);
        }
        Some(())
    }

    fn pair(&mut self, value: usize) {
        self.bytes
            .extend([b'0' + low(value / 10), b'0' + low(value % 10)]);
    }

    /// The next codeword as a character of set A or B; `upper` adds 128.
    fn character(&mut self, set: Set, upper: bool) -> Option<()> {
        let value = self.next()?;
        self.put(set, value, upper)
    }

    fn put(&mut self, set: Set, value: usize, upper: bool) -> Option<()> {
        let byte = match (set, value) {
            (Set::A, 64..96) => low(value) - 64,
            (_, 0..96) => low(value) + 32,
            (Set::B, 96) if !upper => {
                self.bytes.push(13);
                10
            }
            (Set::B, 97) if !upper => 9,
            (Set::B, 98..=100) if !upper => low(value) - 70,
            _ => return None,
        };
        self.bytes
            .push(if upper { byte.checked_add(128)? } else { byte });
        Some(())
    }

    fn characters(&mut self, set: Set, count: usize) -> Option<()> {
        (0..count).try_for_each(|_| self.character(set, false))
    }

    fn extended_channel(&mut self) -> Option<()> {
        let first = self.next()?;
        let eci = if first < 40 {
            first
        } else {
            let second = self.next()?;
            let third = self.next()?;
            (first - 40) * GF * GF + second * GF + third + 40
        };
        self.flush_text()?;
        self.eci = Some(eci);
        Some(())
    }

    fn flush_text(&mut self) -> Option<()> {
        if self.segment < self.bytes.len() {
            self.text.push_str(&encoding::decode_segment(
                &self.bytes[self.segment..],
                self.eci,
            )?);
            self.segment = self.bytes.len();
        }
        Some(())
    }

    /// End a binary group: `k + 1` digits in base 103 hold `k` values in base
    /// 259, bytes and ECI changes.
    fn flush_binary(&mut self) -> Option<()> {
        if self.binary.is_empty() {
            return Some(());
        }
        let count = self.binary.len().checked_sub(1).filter(|&n| n > 0)?;
        let mut value = self.binary.drain(..).fold(0u64, |a, d| a * 103 + d as u64);
        let mut values = [0u16; 5];
        for digit in values[..count].iter_mut().rev() {
            *digit = u16::try_from(value % 259).ok()?;
            value /= 259;
        }
        if value != 0 {
            return None;
        }
        values[..count]
            .iter()
            .try_for_each(|&v| self.binary_value(v))
    }

    /// A value above 255 announces the one to three bytes of an ECI number,
    /// which may continue in the next group.
    fn binary_value(&mut self, value: u16) -> Option<()> {
        let byte = u8::try_from(value).ok();
        match self.binary_eci {
            Some((missing, number)) => {
                let number = number << 8 | usize::from(byte?);
                if missing > 1 {
                    self.binary_eci = Some((missing - 1, number));
                } else {
                    self.binary_eci = None;
                    self.flush_text()?;
                    self.eci = Some(number);
                }
            }
            None => match byte {
                Some(byte) => self.bytes.push(byte),
                None => self.binary_eci = Some((value - 255, 0)),
            },
        }
        Some(())
    }

    /// One codeword in `set`; returns the set of the next one.
    fn step(&mut self, set: Set, value: usize) -> Option<Set> {
        match (set, value) {
            (Set::C, 0..100) => self.pair(value),
            (Set::C, 100) => {
                self.bytes.extend(b"17");
                self.pairs(3)?;
                self.bytes.extend(b"10");
            }
            (Set::C, 101) | (Set::B, 102) => return Some(Set::A),
            (Set::C, 102..=105) => self.characters(Set::B, value - 101)?,
            (Set::C, 106) | (Set::A, 102) => return Some(Set::B),
            (Set::A | Set::B, 103..=105) => self.pairs(value - 101)?,
            (Set::A | Set::B, 106) => return Some(Set::C),
            (Set::A, 0..96) | (Set::B, 0..=100) => self.put(set, value, false)?,
            (Set::A, 96..=101) => self.characters(Set::B, value - 95)?,
            (Set::B, 101) => self.character(Set::A, false)?,
            (Set::Binary, 0..103) => {
                self.binary.push(value);
                if self.binary.len() == 6 {
                    self.flush_binary()?;
                }
            }
            (Set::Binary, 103..=111) => {
                self.flush_binary()?;
                if self.binary_eci.is_some() {
                    return None;
                }
                match value {
                    103..=108 => self.pairs(value - 101)?,
                    109 => return Some(Set::A),
                    110 => return Some(Set::B),
                    _ => return Some(Set::C),
                }
            }
            (_, 107) => self.bytes.push(29),
            (_, 108) => self.extended_channel()?,
            // Reader initialisation is only meaningful in the first position.
            (_, 109) => {}
            (_, 110) => self.character(Set::A, true)?,
            (_, 111) => self.character(Set::B, true)?,
            (Set::A | Set::B | Set::C, 112) => return Some(Set::Binary),
            _ => return None,
        }
        Some(set)
    }
}

/// A byte value known to be below 256.
fn low(value: usize) -> u8 {
    value.to_le_bytes()[0]
}

/// Value of a structured append index or count, a base-36 digit in set B.
fn sequence_number(word: usize) -> Option<usize> {
    match word {
        16..26 => Some(word - 16),
        33..59 => Some(word - 23),
        _ => None,
    }
}

/// The message of the unmasked data codewords.
fn parse(words: &[usize]) -> Option<Payload> {
    // Structured append ends the message with index, count and FNC2.
    let mut structured_append = None;
    let mut body = words;
    if let [rest @ .., index, count, 108] = words
        && let (Some(index), Some(count)) = (sequence_number(*index), sequence_number(*count))
        && (1..=count).contains(&index)
        && count >= 2
    {
        structured_append = Some(StructuredAppend {
            index,
            count,
            id: None,
            parity: None,
        });
        // The latch written before the trailer may have been overtaken by
        // padding, leaving it without a meaning.
        body = match rest {
            [head @ .., 101 | 106 | 109] => head,
            _ => rest,
        };
    }
    let mut message = Message {
        words: body.iter(),
        bytes: Vec::new(),
        text: String::new(),
        segment: 0,
        eci: None,
        binary: Vec::new(),
        binary_eci: None,
    };
    let mut set = Set::C;
    let mut reader_initialization = false;
    // Digits first mean GS1 data, unless two digits before FNC1 name an
    // application; FNC1 first marks other data starting with digits.
    let digits_first = matches!(body, [0..=100, rest @ ..] if rest.first() != Some(&107));
    let mut macro_end: &[u8] = b"";
    match body {
        [107, ..] => {
            message.next();
        }
        [109, ..] => {
            message.next();
            reader_initialization = true;
        }
        // Latch B followed by a control character starts a format macro.
        [106, kind @ 97..=100, ..] => {
            message.next();
            message.next();
            set = Set::B;
            message.bytes.extend(b"[)>\x1e");
            macro_end = b"\x1e\x04";
            match kind {
                97 => message.bytes.extend(b"05\x1d"),
                98 => message.bytes.extend(b"06\x1d"),
                99 => message.bytes.extend(b"12\x1d"),
                _ => {
                    for _ in 0..2 {
                        let digit = message.next().filter(|v| (16..26).contains(v))?;
                        message.bytes.push(low(digit + 32));
                    }
                    macro_end = b"\x04";
                }
            }
        }
        _ => {}
    }
    while let Some(value) = message.next() {
        set = message.step(set, value)?;
    }
    message.flush_binary()?;
    if message.binary_eci.is_some() {
        return None;
    }
    message.bytes.extend_from_slice(macro_end);
    if message.bytes.is_empty() {
        return None;
    }
    message.flush_text()?;
    let gs1 = digits_first && message.eci.is_none() && message.bytes.len() > 2;
    Some(Payload {
        syntax: if gs1 { Syntax::Gs1 } else { Syntax::Plain },
        reader_initialization,
        structured_append,
        text: message.text,
        bytes: message.bytes,
        corrected: 0,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Dot darkness of a `zint --dump` matrix of `width` columns: rows of hex
    /// bytes, leftmost column in the high bit.
    pub(crate) fn grid<const N: usize>((width, rows): (usize, [&str; N])) -> Vec<f32> {
        rows.iter()
            .flat_map(|row| {
                let bits: Vec<bool> = row
                    .split(' ')
                    .flat_map(|hex| {
                        let byte = u8::from_str_radix(&format!("{hex:0<2}"), 16).unwrap();
                        (0..8).map(move |i| byte & 0x80 >> i != 0)
                    })
                    .collect();
                (0..width).map(move |i| f32::from(u8::from(bits.get(i) == Some(&true))))
            })
            .collect()
    }

    fn read<const N: usize>(symbol: (usize, [&str; N])) -> Payload {
        decode_grid(&grid(symbol), symbol.0, N).unwrap().payload
    }

    /// `zint -d 'Tapirscan DotCode 2026'`
    pub(crate) const PLAIN: (usize, [&str; 21]) = (
        32,
        [
            "88 AA 02 0A",
            "45 11 41 51",
            "AA 0A 28 22",
            "41 14 11 04",
            "0A 0A 82 A2",
            "41 11 50 54",
            "2A 28 8A 0A",
            "50 51 04 41",
            "AA 22 0A 0A",
            "15 01 51 10",
            "82 A2 22 22",
            "41 44 55 01",
            "28 82 A2 82",
            "50 50 55 01",
            "22 22 22 0A",
            "51 44 10 55",
            "02 20 AA 02",
            "44 50 15 15",
            "82 A0 8A A0",
            "50 40 54 50",
            "82 0A A0 88",
        ],
    );

    /// `zint -d 'é' --seg1=9,γ`: the ECI changes within binary data.
    const BINARY_ECI: (usize, [&str; 12]) = (
        19,
        [
            "8A A0 2", "40 54 0", "82 88 8", "05 41 4", "08 8A 2", "15 15 0", "A2 2A 2", "44 04 4",
            "A8 22 A", "50 50 4", "20 A8 8", "51 05 4",
        ],
    );

    #[test]
    fn reads_an_eci_change_within_binary_data() {
        let found = read(BINARY_ECI);
        assert_eq!(found.bytes, [0xe9, 0xe3]);
        assert_eq!(found.text, "\u{e9}\u{3b3}");
    }

    /// `zint --binary -i FILE --structapp=11,18`; `FILE` holds the bytes asserted below.
    const BINARY_APPENDED: (usize, [&str; 21]) = (
        30,
        [
            "A8 20 A8 A8",
            "40 54 44 14",
            "A2 02 0A A8",
            "11 54 40 44",
            "22 A0 A2 80",
            "41 51 11 44",
            "22 28 28 28",
            "41 14 54 10",
            "82 22 82 28",
            "04 15 11 50",
            "82 22 A8 28",
            "14 14 51 04",
            "02 A0 8A 28",
            "11 51 14 54",
            "88 22 28 20",
            "04 05 51 44",
            "20 A8 8A 28",
            "54 51 05 44",
            "2A 0A 08 20",
            "41 54 05 54",
            "A2 A0 A0 08",
        ],
    );

    /// `zint --esc -d '[)>\R06\Ga\R\E'`
    const MACRO: (usize, [&str; 10]) = (
        13,
        [
            "AA 20", "00 00", "AA A8", "05 00", "00 88", "44 00", "8A 20", "51 50", "A2 A8",
            "11 40",
        ],
    );

    /// `zint --gs1 -d '[01]09501101530003[10]AB[21]7'`
    const GS1: (usize, [&str; 19]) = (
        28,
        [
            "A8 8A AA A",
            "50 55 01 1",
            "A8 2A 0A 0",
            "45 04 14 1",
            "28 22 22 2",
            "55 15 40 5",
            "28 A0 82 0",
            "05 05 44 5",
            "22 A8 0A 2",
            "14 14 51 0",
            "02 88 AA 2",
            "15 41 05 5",
            "A8 88 28 2",
            "04 44 41 4",
            "82 20 8A A",
            "51 44 11 5",
            "28 88 82 8",
            "51 14 51 1",
            "88 88 8A 2",
        ],
    );

    #[test]
    fn reads_text() {
        let read = read(PLAIN);
        assert_eq!(read.text, "Tapirscan DotCode 2026");
        assert!(read.syntax == Syntax::Plain && read.structured_append.is_none());
        assert_eq!(read.corrected, 0);
    }

    #[test]
    fn reads_binary_data_and_structured_append() {
        let read = read(BINARY_APPENDED);
        assert_eq!(read.bytes, b"\xe9\xf0\x9f\x98\x80\xff\x00\x01abc9");
        let part = read.structured_append.unwrap();
        assert_eq!((part.index, part.count), (11, 18));
    }

    #[test]
    fn expands_format_macros() {
        assert_eq!(read(MACRO).bytes, b"[)>\x1e06\x1da\x1e\x04");
    }

    #[test]
    fn reads_gs1_data() {
        let read = read(GS1);
        assert_eq!(read.text, "010950110153000310AB\u{1d}217");
        assert_eq!(read.syntax, Syntax::Gs1);
        // Two digits before FNC1 name an application, as in other formats.
        for (words, text, syntax) in [
            (&[12, 107, 34, 56], "12\u{1d}3456", Syntax::Plain),
            (&[12, 34, 107, 56], "1234\u{1d}56", Syntax::Gs1),
        ] {
            let read = parse(words).unwrap();
            assert_eq!((&*read.text, read.syntax), (text, syntax));
        }
    }

    #[test]
    fn corrects_damaged_dots_and_rejects_too_many() {
        let (width, height) = (PLAIN.0, PLAIN.1.len());
        let clean = grid(PLAIN);
        let order = positions(width, height);
        let data = data_words(order.len()).unwrap();
        // Words the check words can restore as errors.
        let repairable = (3 + data / 2 - 1) / 2;
        let damage = |count: usize| {
            let mut dots = clean.clone();
            for word in 0..count {
                let at = order[2 + word * WORD * 2 + 1];
                dots[at] = 1. - dots[at];
            }
            decode_grid(&dots, width, height)
        };
        let read = damage(repairable.min(data / 2)).unwrap().payload;
        assert_eq!(read.text, "Tapirscan DotCode 2026");
        assert!(read.corrected > 0);
        let mut noise = clean.clone();
        for (i, &at) in order.iter().enumerate() {
            noise[at] = f32::from(u8::from(i * 7 % 13 < 6));
        }
        assert!(decode_grid(&noise, width, height).is_none());
    }

    #[test]
    fn a_grid_with_columns_that_nobody_printed_reads_nothing() {
        // `zint -d C7O53` passes the checks two columns wider as well, as "C7O53$".
        let rows = [
            "8A 0A 2", "14 51 4", "82 02 2", "55 04 4", "0A AA A", "40 55 0", "A8 A2 8", "45 55 0",
            "20 08 0", "51 00 4", "82 20 A", "45 40 4",
        ];
        assert_eq!(read((19, rows)).text, "C7O53");
        assert!(decode_grid(&grid((21, rows)), 21, rows.len()).is_none());
        // The last word of `zint --mask=5 -d 1N62H4557N00S` is a zero with printed corners.
        let rows = [
            "A2 80 8A 8",
            "44 54 40 0",
            "02 02 2A 8",
            "51 51 41 0",
            "AA 8A A2 0",
            "50 15 10 0",
            "8A 28 A0 0",
            "15 40 55 0",
            "00 20 08 8",
            "05 04 45 0",
            "28 2A A0 0",
            "40 55 14 0",
            "AA 8A 2A 8",
            "15 05 05 0",
            "A2 A0 0A 8",
            "40 50 51 0",
        ];
        assert_eq!(read((25, rows)).text, "1N62H4557N00S");
    }

    #[test]
    fn every_size_orders_each_dot_once() {
        for width in SIZES {
            for height in SIZES.filter(|h| (width + h) % 2 == 1) {
                let mut seen = positions(width, height);
                assert_eq!(seen.len(), width * height / 2);
                assert!(
                    seen.iter()
                        .all(|i| (i % width + i / width).is_multiple_of(2))
                );
                seen.sort_unstable();
                seen.dedup();
                assert_eq!(seen.len(), width * height / 2);
            }
        }
    }
}
