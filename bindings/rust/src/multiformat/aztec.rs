//! Independent Aztec compact/full matrix decoder, including mode-message ECC.
use crate::multiformat::bit_reader::Bits;
use crate::multiformat::qr::Payload;
use crate::multiformat::syntax::Syntax;
use crate::multiformat::{StructuredAppend, encoding, reed_solomon};
fn value(bits: &[bool]) -> u16 {
    bits.iter().fold(0, |v, &b| (v << 1) | u16::from(b))
}
// The twelve asymmetric corner modules establish reading orientation before
// mode-message correction. An all-white ring is not a compact descriptor.
pub(crate) fn orientation_valid(
    matrix: &[bool],
    n: usize,
    compact: bool,
    turn: usize,
    mirror: bool,
) -> bool {
    let radius = if compact { 5_isize } else { 7 };
    if n < 2 * (radius).cast_unsigned() + 1 || matrix.len() != n * n {
        return false;
    }
    let center = (n / 2).cast_signed();
    let mut errors = 0;
    for (sx, sy, expected) in [
        (-1, -1, [true, true, true]),
        (1, -1, [true, false, true]),
        (1, 1, [false, false, true]),
        (-1, 1, [false, false, false]),
    ] {
        let corner = [sx * radius, sy * radius];
        for ([x, y], expect) in [
            corner,
            [corner[0] - sx, corner[1]],
            [corner[0], corner[1] - sy],
        ]
        .into_iter()
        .zip(expected)
        {
            let (mut x, mut y) = ((center + x).cast_unsigned(), (center + y).cast_unsigned());
            if mirror {
                std::mem::swap(&mut x, &mut y);
            }
            for _ in 0..turn {
                (x, y) = (n - 1 - y, x);
            }
            errors += usize::from(matrix[y * n + x] != expect);
            if errors > 2 {
                return false;
            }
        }
    }
    true
}
fn finder_valid(matrix: &[bool], n: usize, compact: bool) -> bool {
    if !orientation_valid(matrix, n, compact, 0, false) {
        return false;
    }
    let radius = if compact { 5_isize } else { 7 };
    let center = (n / 2).cast_signed();
    let mut bull_errors = 0;
    let inner = radius - 1;
    for y in -inner..=inner {
        for x in -inner..=inner {
            bull_errors += usize::from(
                matrix[(center + y).cast_unsigned() * n + (center + x).cast_unsigned()]
                    != (x.abs().max(y.abs()) % 2 == 0),
            );
        }
    }
    bull_errors * 10 <= (2 * inner + 1).pow(2) as usize
}
fn mode_words(matrix: &[bool], dimension: usize, compact: bool) -> Option<Vec<u16>> {
    if !finder_valid(matrix, dimension, compact) {
        return None;
    }
    let center = dimension / 2;
    let radius = if compact { 5 } else { 7 };
    let count = if compact { 7 } else { 10 };
    let mut mode = Vec::new();
    for side in 0..4 {
        for i in 0..count {
            let offset = if compact {
                i as isize - 3
            } else {
                i as isize + i as isize / 5 - 5
            };
            let c = (center).cast_signed();
            let r = radius as isize;
            let (x, y) = match side {
                0 => (c + offset, c - r),
                1 => (c + r, c + offset),
                2 => (c - offset, c + r),
                _ => (c - r, c - offset),
            };
            mode.push(matrix[(y).cast_unsigned() * dimension + (x).cast_unsigned()]);
        }
    }
    Some(
        mode.as_chunks::<4>()
            .0
            .iter()
            .map(|bits| value(bits))
            .collect(),
    )
}
/// How many of `ecc` check words stay in reserve to confirm a payload. A sampling with more
/// errors than they correct often decodes to another valid-looking payload if they are few.
const fn reserve(ecc: usize) -> usize {
    if ecc > 10 { 0 } else { 2 }
}
/// Aztec Rune: one byte, protected by five GF(16) parity words and the
/// alternating-bit mask specified in ISO/IEC 24778 Annex A.
pub fn decode_rune(matrix: &[bool], n: usize) -> Option<Payload> {
    if n != 11 {
        return None;
    }
    let mut words = mode_words(matrix, n, true)?;
    for word in &mut words {
        *word ^= 0xA;
    }
    let corrected =
        reed_solomon::words(4, 0x13).correct_with_erasures(&mut words, 5, 1, &[], reserve(5))?;
    let value = (words[0] << 4) | words[1];
    let text = format!("{value:03}");
    Some(Payload {
        bytes: text.as_bytes().to_vec(),
        text,
        corrected,
        syntax: Syntax::Rune,
        ..Payload::default()
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub layers: usize,
    pub data_words: usize,
    pub reader_initialization: bool,
}
pub fn read_mode(matrix: &[bool], n: usize, compact: bool) -> Option<Mode> {
    checked_mode(matrix, n, compact).map(|(mode, _)| mode)
}
/// The mode, and whether its check words confirm it with a correction in reserve.
fn checked_mode(matrix: &[bool], n: usize, compact: bool) -> Option<(Mode, bool)> {
    let mut words = mode_words(matrix, n, compact)?;
    let data = if compact { 2 } else { 4 };
    let ecc = words.len() - data;
    let corrected = reed_solomon::words(4, 0x13).correct(&mut words, ecc, 1)?;
    let info = words[..data]
        .iter()
        .fold(0usize, |v, &b| (v << 4) | b as usize);
    let layers = (info >> if compact { 6 } else { 11 }) + 1;
    let mut count = info & if compact { 63 } else { 2047 };
    let word_bits = match layers {
        1..=2 => 6,
        3..=8 => 8,
        9..=22 => 10,
        _ => 12,
    };
    let capacity = layers * (16 * layers + if compact { 88 } else { 112 }) / word_bits;
    let flag = if compact { 32 } else { 1024 };
    // Reader initialization uses the high count bit only at sizes where that
    // bit cannot describe an ordinary data-word count (compact layer 1 / full
    // layers <=22). Larger symbols retain that bit as ordinary count data.
    let reader_initialization = count & flag != 0 && capacity <= flag;
    if reader_initialization {
        count &= !flag;
    }
    let data_words = count + 1;
    if layers > if compact { 4 } else { 32 } {
        return None;
    }
    let mode = Mode {
        layers,
        data_words,
        reader_initialization,
    };
    Some((mode, corrected * 2 + reserve(ecc) <= ecc))
}
pub fn decode_matrix(matrix: &[bool], n: usize) -> Option<Payload> {
    decode_matrix_impl(matrix, n, None)
}
/// Recovery must preserve the separately decoded symbol configuration.
/// Compact and full symbols can share a size, so dimension agreement alone is insufficient.
pub(crate) fn decode_consistent(
    matrix: &[bool],
    n: usize,
    compact: bool,
    mode: &Mode,
) -> Option<Payload> {
    decode_matrix_impl(matrix, n, Some((compact, mode)))
}
/// Modules along a side of a symbol with `base` of them outside its reference grid.
pub(crate) fn symbol_dimension(base: usize, compact: bool) -> usize {
    if compact {
        base
    } else {
        base + 1 + 2 * ((base / 2 - 1) / 15)
    }
}
/// Corrects the `words` of a symbol, of which the last `ecc` are check words, and returns how
/// many were wrong. No data word and few check words are all light or all dark, so if several
/// are and too many words are wrong, something covers the symbol there: those take one check
/// word each instead of two. As they leave less to confirm the rest with, 24 bits of check
/// words stay in reserve.
fn correct_words(
    field: &reed_solomon::Field<u16>,
    words: &mut [u16],
    word_bits: usize,
    ecc: usize,
) -> Option<usize> {
    let corrected = field.correct_with_erasures(words, ecc, 1, &[], reserve(ecc));
    if corrected.is_some() {
        return corrected;
    }
    let max = (1 << word_bits) - 1;
    let blank: Vec<usize> = (0..words.len())
        .filter(|&i| words[i] == 0 || words[i] == max)
        .collect();
    let spare = 24_usize.div_ceil(word_bits);
    if blank.len() < spare {
        return None;
    }
    field.correct_with_erasures(words, ecc, 1, &blank, spare)
}
/// The bits of the data words without the bit stuffed after equal ones. No word has only such.
fn data_bits(words: &[u16], word_bits: usize) -> Option<Vec<bool>> {
    let max = (1u16 << word_bits) - 1;
    let mut bits = Vec::new();
    for &word in words {
        if word == 0 || word == max {
            return None;
        }
        if word == 1 || word == max - 1 {
            bits.extend(std::iter::repeat_n(word > 1, word_bits - 1));
        } else {
            bits.extend((0..word_bits).rev().map(|k| (word >> k) & 1 != 0));
        }
    }
    Some(bits)
}
fn decode_matrix_impl(
    matrix: &[bool],
    n: usize,
    expected: Option<(bool, &Mode)>,
) -> Option<Payload> {
    if n == 11 {
        return decode_rune(matrix, n);
    }
    if !(15..=151).contains(&n) || matrix.len() != n * n || n.is_multiple_of(2) {
        return None;
    }
    for compact in [true, false] {
        if expected.is_some_and(|(wanted, _)| wanted != compact) {
            continue;
        }
        let Some((mode, confirmed)) = checked_mode(matrix, n, compact) else {
            continue;
        };
        if expected.is_some_and(|(_, wanted)| *wanted != mode) {
            continue;
        }
        let layers = mode.layers;
        let data_words = mode.data_words;
        let base = layers * 4 + if compact { 11 } else { 14 };
        if symbol_dimension(base, compact) != n {
            continue;
        }
        let map: Vec<usize> = if compact {
            (0..base).collect()
        } else {
            let mut m = vec![0; base];
            for i in 0..base / 2 {
                let offset = i + i / 15;
                m[base / 2 - i - 1] = n / 2 - offset - 1;
                m[base / 2 + i] = n / 2 + offset + 1;
            }
            m
        };
        let mut raw = Vec::new();
        for layer in 0..layers {
            let size = (layers - layer) * 4 + if compact { 9 } else { 12 };
            let low = layer * 2;
            let high = base - 1 - low;
            let mut ring = vec![false; size * 8];
            for j in 0..size {
                for k in 0..2 {
                    ring[j * 2 + k] = matrix[map[low + j] * n + map[low + k]];
                    ring[size * 2 + j * 2 + k] = matrix[map[high - k] * n + map[low + j]];
                    ring[size * 4 + j * 2 + k] = matrix[map[high - j] * n + map[high - k]];
                    ring[size * 6 + j * 2 + k] = matrix[map[low + k] * n + map[high - j]];
                }
            }
            raw.extend(ring);
        }
        let (word_bits, poly) = match layers {
            1..=2 => (6, 0x43),
            3..=8 => (8, 0x12d),
            9..=22 => (10, 0x409),
            _ => (12, 0x1069),
        };
        let mut words: Vec<u16> = raw[raw.len() % word_bits..]
            .chunks_exact(word_bits)
            .map(value)
            .collect();
        // A single check word confirms nothing.
        if data_words + 1 >= words.len() {
            continue;
        }
        let ecc = words.len() - data_words;
        let field = reed_solomon::words(word_bits, poly);
        let Some(corrected) = correct_words(field, &mut words, word_bits, ecc) else {
            continue;
        };
        // The words of a symbol also fit fewer check words than it has, which would add some of
        // those to its payload. That one more fits shows it.
        if !confirmed && field.correct(&mut words.clone(), ecc + 1, 1) == Some(0) {
            continue;
        }
        if let Some(payload) = data_bits(&words[..data_words], word_bits).and_then(|v| parse(&v)) {
            return Some(Payload {
                reader_initialization: mode.reader_initialization,
                corrected,
                ..payload
            });
        }
    }
    None
}
#[expect(
    clippy::too_many_lines,
    reason = "The Aztec control-table state machine keeps latch, shift, ECI and binary transitions in one audited dispatch loop."
)]
/// The payload of the data bits; the caller adds what the mode message and the
/// error correction tell.
fn parse(bits: &[bool]) -> Option<Payload> {
    let sequence_header = bits.len() >= 10 && value(&bits[..5]) == 29 && value(&bits[5..10]) == 29;
    let mut reader = Bits::new(bits);
    let mut table = 0;
    let mut latch = 0;
    let mut bytes = Vec::new();
    // Where the first FNC1 stands.
    let mut fnc1 = None;
    let mut eci_encoding = None;
    let mut segment_start = 0;
    // Start and ECI of each finished segment, decoded once the header is known.
    let mut segments = Vec::new();
    while reader.remaining() > 0 {
        if table == 5 {
            let Some(mut count) = reader.take(5) else {
                break;
            };
            if count == 0 {
                let Some(extended) = reader.take(11) else {
                    break;
                };
                count = extended + 31;
            }
            // The descriptor defines the data-bit boundary. Trailing binary
            // shift padding may announce bytes beyond that boundary; consume
            // only complete bytes and never manufacture missing data.
            let available = reader.remaining() / 8;
            for _ in 0..count.min(available) {
                bytes.push((reader.take(8)?).to_le_bytes()[0]);
            }
            if count > available {
                break;
            }
            table = latch;
            continue;
        }
        let Some(c) = reader.take(if table == 4 { 4 } else { 5 }) else {
            break;
        };
        let mut control = None;
        match table {
            0 | 1 => match c {
                0 => control = Some((3, false)),
                1 => bytes.push(b' '),
                2..=27 => bytes.push((if table == 0 { b'A' } else { b'a' }) + (c - 2).to_le_bytes()[0]),
                28 => control = Some(if table == 0 { (1, true) } else { (0, false) }),
                29 => control = Some((2, true)),
                30 => control = Some((4, true)),
                31 => control = Some((5, false)),
                _ => return None,
            },
            2 => match c {
                0 => control = Some((3, false)),
                1..=27 => bytes.push(b" \x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c\x0d\x1b\x1c\x1d\x1e\x1f@\\^_`|~\x7f"[c - 1]),
                28 => control = Some((1, true)),
                29 => control = Some((0, true)),
                30 => control = Some((3, true)),
                31 => control = Some((5, false)),
                _ => return None,
            },
            3 => match c {
                0 => {
                    let n = reader.take(3)?;
                    if n == 0 {
                        fnc1.get_or_insert(bytes.len());
                        if !bytes.is_empty() {
                            bytes.push(29);
                        }
                    } else if n <= 6 {
                        let mut eci = 0;
                        for _ in 0..n {
                            let digit = reader.take(4)?;
                            if !(2..=11).contains(&digit) {
                                return None;
                            }
                            eci = eci * 10 + digit - 2;
                        }
                        segments.push((segment_start, eci_encoding));
                        segment_start = bytes.len();
                        eci_encoding = Some(eci);
                    } else {
                        return None;
                    }
                }
                1 => bytes.push(13),
                2 => bytes.extend([13, 10]),
                3 => bytes.extend(b". "),
                4 => bytes.extend(b", "),
                5 => bytes.extend(b": "),
                6..=30 => bytes.push(b"!\"#$%&'()*+,-./:;<=>?[]{}"[c - 6]),
                31 => control = Some((0, true)),
                _ => return None,
            },
            4 => match c {
                0 => control = Some((3, false)),
                1 => bytes.push(b' '),
                2..=11 => bytes.push(b'0' + (c - 2).to_le_bytes()[0]),
                12 => bytes.push(b','),
                13 => bytes.push(b'.'),
                14 => control = Some((0, true)),
                15 => control = Some((0, false)),
                _ => return None,
            },
            _ => return None,
        }
        if let Some((next, permanent)) = control {
            // A second control consumes the previous single-symbol shift.
            // In particular DIGIT -> UPPER shift -> BINARY shift returns to
            // UPPER after the bytes, rather than the earlier DIGIT latch.
            latch = if permanent { next } else { table };
            table = next;
        } else {
            table = latch;
        }
    }
    segments.push((segment_start, eci_encoding));
    let mut header = 0;
    let structured_append = if sequence_header {
        let mut at = 0;
        let id = if bytes.first() == Some(&b' ') {
            let end = bytes[1..].iter().position(|&b| b == b' ')? + 1;
            let id = encoding::decode_segment(&bytes[1..end], None)?;
            at = end + 1;
            Some(id)
        } else {
            None
        };
        let index = *bytes.get(at)?;
        let count = *bytes.get(at + 1)?;
        if !index.is_ascii_uppercase() || !(b'B'..=b'Z').contains(&count) || index > count {
            return None;
        }
        header = at + 2;
        Some(StructuredAppend {
            index: (index - b'A' + 1) as usize,
            count: (count - b'A' + 1) as usize,
            id,
            parity: None,
        })
    } else {
        None
    };
    let syntax = match fnc1 {
        Some(0) => Syntax::Gs1,
        Some(at) => bytes.get(header..at).map_or(Syntax::Plain, Syntax::after),
        None => Syntax::Plain,
    };
    if header > 0 && fnc1 == Some(header) {
        header += 1;
    }
    let mut text = String::new();
    for (i, &(start, eci)) in segments.iter().enumerate() {
        let end = segments.get(i + 1).map_or(bytes.len(), |next| next.0);
        let segment = &bytes[start.max(header)..end.max(header)];
        text.push_str(&encoding::decode_segment(segment, eci)?);
    }
    bytes.drain(..header);
    if bytes.is_empty() {
        return None;
    }
    Some(Payload {
        structured_append,
        bytes,
        text,
        syntax,
        ..Payload::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // "TAPIRSCAN" with nine check words.
    const ROWS: [&str; 15] = [
        "000011011001110",
        "101001010010010",
        "101100000110101",
        "101111111111111",
        "001100000001111",
        "101101111101000",
        "101101000101110",
        "000101010101010",
        "100101000101001",
        "101101111101101",
        "101100000001101",
        "100111111111100",
        "010011000110001",
        "110000001110101",
        "100010010111011",
    ];

    #[test]
    fn a_payload_never_takes_check_words_in() {
        let mut modules: Vec<bool> = ROWS.concat().bytes().map(|module| module == b'1').collect();
        assert_eq!(decode_matrix(&modules, 15).unwrap().text, "TAPIRSCAN");
        // The mode message of a payload one word longer, with two wrong words.
        let changed = [
            [8, 2],
            [9, 2],
            [10, 2],
            [12, 4],
            [12, 7],
            [12, 8],
            [12, 9],
            [9, 12],
            [7, 12],
        ];
        for [x, y] in changed {
            modules[y * 15 + x] ^= true;
        }
        let (mode, confirmed) = checked_mode(&modules, 15, true).unwrap();
        assert_eq!((mode.layers, mode.data_words, confirmed), (1, 9, false));
        assert!(decode_matrix(&modules, 15).is_none());
    }

    #[test]
    fn few_check_words_keep_a_correction_in_reserve() {
        // The Rune 53 with its five.
        const RUNE: [&str; 11] = [
            "11100111101",
            "11111111111",
            "11000000011",
            "01011111011",
            "01010001011",
            "01010101011",
            "01010001011",
            "01011111011",
            "11000000010",
            "01111111111",
            "00111000100",
        ];
        let mut modules: Vec<bool> = ROWS.concat().bytes().map(|module| module == b'1').collect();
        assert_eq!(decode_matrix(&modules, 15).unwrap().text, "TAPIRSCAN");
        // One module of another word each.
        for (row, reads) in [(1, true), (4, true), (7, true), (10, false)] {
            modules[row * 15] ^= true;
            assert_eq!(decode_matrix(&modules, 15).is_some(), reads, "{row}");
        }
        let mut modules: Vec<bool> = RUNE.concat().bytes().map(|module| module == b'1').collect();
        assert_eq!(decode_matrix(&modules, 11).unwrap().text, "053");
        for (column, reads) in [(2, true), (6, false)] {
            modules[column] ^= true;
            assert_eq!(decode_matrix(&modules, 11).is_some(), reads, "{column}");
        }
    }

    fn bits(values: &[(usize, usize)]) -> Vec<bool> {
        values
            .iter()
            .flat_map(|&(v, n)| (0..n).rev().map(move |i| (v >> i) & 1 != 0))
            .collect()
    }
    #[test]
    fn nested_binary_shift_restores_the_shifted_upper_table() {
        let input = bits(&[
            (30, 5),
            (5, 4),
            (5, 4),
            (5, 4),
            (5, 4),
            (15, 4),
            (31, 5),
            (1, 5),
            (b'h' as usize, 8),
            (10, 5),
            (21, 5),
        ]);
        assert_eq!(parse(&input).unwrap().text, "3333hIT");
    }
    #[test]
    fn trailing_binary_padding_stops_at_data_boundary() {
        let input = bits(&[(2, 5), (31, 5), (31, 5), (b'a' as usize, 8)]);
        assert_eq!(parse(&input).unwrap().text, "Aa");
        let input = bits(&[(2, 5), (31, 5), (0, 5)]);
        assert_eq!(parse(&input).unwrap().text, "A");
    }
    #[test]
    fn structured_append_header_is_metadata_not_payload() {
        let header = b" Z1.txt DG3456";
        let mut values = vec![(29, 5), (29, 5), (31, 5), (header.len(), 5)];
        values.extend(header.iter().map(|&b| (b as usize, 8)));
        let read = parse(&bits(&values)).unwrap();
        assert_eq!(read.bytes, b"3456");
        assert_eq!(read.text, "3456");
        assert_eq!(
            read.structured_append,
            Some(StructuredAppend {
                index: 4,
                count: 7,
                id: Some("Z1.txt".into()),
                parity: None
            })
        );
        assert!(parse(&bits(&[(29, 5), (29, 5), (27, 5), (3, 5), (2, 5)])).is_none());
    }
    #[test]
    fn only_fnc1_before_the_data_means_gs1() {
        let fnc1 = [(0, 5), (0, 5), (0, 3)];
        let letters = [(2, 5), (3, 5), (4, 5)];
        let digits = [(30, 5), (3, 4), (4, 4), (14, 4)];
        let part = [(29, 5), (29, 5), (2, 5), (3, 5)];
        for (fields, text, syntax) in [
            (vec![&fnc1[..], &letters], "ABC", Syntax::Gs1),
            (
                vec![&fnc1[..], &letters, &fnc1, &letters],
                "ABC\x1dABC",
                Syntax::Gs1,
            ),
            (
                vec![&letters[..], &fnc1, &letters],
                "ABC\x1dABC",
                Syntax::Plain,
            ),
            // The two forms that name an application.
            (
                vec![&letters[..1], &fnc1, &letters],
                "A\x1dABC",
                Syntax::Application,
            ),
            (
                vec![&digits[..], &fnc1, &letters],
                "12\x1dABC",
                Syntax::Application,
            ),
            // Part 1 of 2.
            (vec![&part[..], &fnc1, &letters], "ABC", Syntax::Gs1),
            (
                vec![&part[..], &letters, &fnc1, &letters],
                "ABC\x1dABC",
                Syntax::Plain,
            ),
        ] {
            let read = parse(&bits(&fields.concat())).unwrap();
            assert_eq!(
                (&*read.text, &*read.bytes, read.syntax),
                (text, text.as_bytes(), syntax)
            );
        }
        // A part without data.
        for fields in [&part[..], &[&part[..], &fnc1].concat()] {
            assert!(parse(&bits(fields)).is_none());
        }
    }
    #[test]
    fn structured_append_survives_mixed_encodings() {
        // A UTF-8 id, and a payload that makes the whole segment invalid UTF-8.
        let data = b" \xc3\xa9 DGZ\xfcrich";
        let mut values = vec![(29, 5), (29, 5), (31, 5), (data.len(), 5)];
        values.extend(data.iter().map(|&b| (b as usize, 8)));
        let read = parse(&bits(&values)).unwrap();
        assert_eq!(read.text, "Z\u{fc}rich");
        assert_eq!(read.bytes, b"Z\xfcrich");
        assert_eq!(
            read.structured_append.unwrap().id.as_deref(),
            Some("\u{e9}")
        );
    }
}

#[cfg(test)]
mod field_cache_tests {
    use super::*;
    #[test]
    fn cached_fields_match_fresh_correction_and_remain_immutable() {
        let mut seed = 73491_u32;
        for (bits, poly) in [(4, 0x13), (6, 0x43), (8, 0x12d), (10, 0x409), (12, 0x1069)] {
            let size = (1_usize << bits) - 1;
            for trial in 0..30 {
                let n = size.min(31);
                let ecc = (n / 3).max(2);
                let mut code = vec![0_u16; n];
                for word in code.iter_mut().take(trial % 6) {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    *word = u16::try_from(usize::try_from(seed).expect("u32 fits usize") % size)
                        .expect("Aztec field word");
                }
                let mut fresh = code.clone();
                let mut cached = code.clone();
                let expected =
                    reed_solomon::Field::<u16>::new(bits, poly).correct(&mut fresh, ecc, 1);
                assert_eq!(
                    expected,
                    reed_solomon::words(bits, poly).correct(&mut cached, ecc, 1)
                );
                assert_eq!(fresh, cached);
                let mut repeated = code;
                assert_eq!(
                    expected,
                    reed_solomon::words(bits, poly).correct(&mut repeated, ecc, 1)
                );
                assert_eq!(fresh, repeated);
            }
        }
    }
}

#[cfg(test)]
mod mode_consistency_tests {
    use super::*;
    fn fixture() -> (Vec<bool>, usize) {
        let rows = [
            "010001010000110101101000011",
            "110011100100001001101011100",
            "010010101101000011110111101",
            "001001001101011100000001101",
            "001010001110111000110110000",
            "000100100111110010011110001",
            "101000010111101011100010101",
            "100001111011101011100110011",
            "010000101111101110101111011",
            "100110001111111111111010000",
            "000011101100000001111111000",
            "001011011101111101100100101",
            "010000001101000101010000000",
            "001010010101010101001110010",
            "100111000101000101110000000",
            "000000010101111101101001110",
            "100000110100000001101000001",
            "010101110111111111101001000",
            "001110000000111100000001000",
            "001101011110110000001010000",
            "010101000010111100101110011",
            "110011011101010111010100100",
            "110111111001001010011010110",
            "011110000101101011000011110",
            "000000111010110010000100000",
            "111100001011010110000101000",
            "000001110101100100001001101",
        ];
        let n = rows.len();
        let bits: Vec<_> = rows
            .iter()
            .flat_map(|row| row.bytes().map(|b| b == b'1'))
            .collect();
        (bits, n)
    }
    #[test]
    fn a_covered_side_reads_although_as_many_wrong_modules_do_not() {
        let (bits, n) = fixture();
        let text = decode_matrix(&bits, n).expect("valid fixture").text;
        // The label over the side is light or dark, or print.
        let covered = |label: &dyn Fn(usize) -> bool| {
            let covered = bits.iter().enumerate();
            let covered = covered.map(|(i, &bit)| if i % n < 4 { label(i) } else { bit });
            decode_matrix(&covered.collect::<Vec<_>>(), n).map(|read| read.text)
        };
        for dark in [false, true] {
            assert_eq!(covered(&|_| dark), Some(text.clone()), "{dark}");
        }
        assert_eq!(covered(&|i| i % 3 == 0), None);
        // More words than the check words restore.
        let lost: Vec<_> = (0..n * n).map(|i| i % n >= 7 && bits[i]).collect();
        assert!(decode_matrix(&lost, n).is_none());
    }
    #[test]
    fn recovery_requires_the_independently_decoded_mode() {
        // Independently generated with ZXing-C++ write_barcode, quiet_zone=0.
        let (bits, n) = fixture();
        let ordinary = decode_matrix(&bits, n).expect("valid independently encoded fixture");
        assert_eq!(
            ordinary.text,
            "MODE-CONSISTENCY-MODE-CONSISTENCY-MODE-CONSISTENCY-MODE-CONSISTENCY-"
        );
        let (compact, mode) = [true, false]
            .into_iter()
            .find_map(|compact| {
                let mode = read_mode(&bits, n, compact)?;
                decode_consistent(&bits, n, compact, &mode).map(|_| (compact, mode))
            })
            .expect("valid mode");
        assert_eq!(
            decode_consistent(&bits, n, compact, &mode)
                .expect("consistent mode")
                .bytes,
            ordinary.bytes
        );
        assert!(decode_consistent(&bits, n, !compact, &mode).is_none());
        for wrong in [
            Mode {
                layers: mode.layers + 1,
                ..mode
            },
            Mode {
                data_words: mode.data_words + 1,
                ..mode
            },
            Mode {
                reader_initialization: !mode.reader_initialization,
                ..mode
            },
        ] {
            assert!(decode_consistent(&bits, n, compact, &wrong).is_none());
        }
    }
}
