//! Independent `MaxiCode` module extraction, GF(64) correction and payload parser.
//! The standard placement/character constants are attributed separately.
use crate::multiformat::maxicode_tables::{CHARS, GRID};
use crate::multiformat::numeric::usize_u16;
use crate::multiformat::qr::Payload;
use crate::multiformat::syntax::Syntax;
use crate::multiformat::{StructuredAppend, encoding, reed_solomon};

pub fn decode_matrix(matrix: &[bool]) -> Option<Payload> {
    decode_words(&mut codewords(matrix)?)
}
fn codewords(matrix: &[bool]) -> Option<[u16; 144]> {
    if matrix.len() != 990 {
        return None;
    }
    let mut words = [0u16; 144];
    for (&bit, &position) in matrix.iter().zip(GRID.iter()) {
        if position != 0 && bit {
            let index = position as usize - 1;
            words[index / 6] |= 1 << (5 - index % 6);
        }
    }
    Some(words)
}

fn decode_words(words: &mut [u16; 144]) -> Option<Payload> {
    let field = reed_solomon::words(6, 0x43);
    let mut corrected = field.correct(&mut words[..20], 10, 1)?;
    let mode = words[0] & 15;
    if !(2..=6).contains(&mode) || (mode >= 4 && words[0] != mode) {
        return None;
    }
    let ecc = if mode == 5 { 28 } else { 20 };
    for offset in 0..2 {
        let mut block: Vec<_> = (20 + offset..144).step_by(2).map(|i| words[i]).collect();
        corrected += field.correct(&mut block, ecc, 1)?;
        for (i, value) in (20 + offset..144).step_by(2).zip(block) {
            words[i] = value;
        }
    }
    let mut data = Vec::new();
    if mode >= 4 {
        data.extend_from_slice(&words[1..10]);
    }
    data.extend_from_slice(&words[20..144 - 2 * ecc]);
    let mut result = parse(&data)?;
    if mode <= 3 {
        let postal = if mode == 2 {
            let length = ((words[5] >> 4) | ((words[6] & 15) << 2)) as usize;
            if !(1..=9).contains(&length) {
                return None;
            }
            let number = (u32::from(words[0]) >> 4)
                | (u32::from(words[1]) << 2)
                | (u32::from(words[2]) << 8)
                | (u32::from(words[3]) << 14)
                | (u32::from(words[4]) << 20)
                | (u32::from(words[5] & 15) << 26);
            let value = format!("{number:0length$}");
            if value.len() != length {
                return None;
            }
            value
        } else {
            let mut value = String::new();
            for i in (0..6).rev() {
                let symbol = (words[i] >> 4) | ((words[i + 1] & 15) << 2);
                let byte = CHARS[0][symbol as usize];
                if byte < 32 {
                    return None;
                }
                value.push((byte).to_le_bytes()[0] as char);
            }
            value.trim_end_matches(' ').to_owned()
        };
        let country = (words[6] >> 4) | (words[7] << 2) | ((words[8] & 3) << 8);
        let service = (words[8] >> 2) | (words[9] << 4);
        if country > 999 || service > 999 {
            return None;
        }
        let prefix = format!("{postal}\x1d{country:03}\x1d{service:03}\x1d");
        // Insert the structured primary after an existing ISO 15434 SCM header.
        let position = if result.bytes.starts_with(b"[)>\x1e01\x1d")
            && result.bytes.len() >= 9
            && result.bytes[7..9].iter().all(u8::is_ascii_digit)
        {
            9
        } else {
            0
        };
        result.bytes.splice(position..position, prefix.bytes());
        result.text.insert_str(position, &prefix);
        result.syntax = Syntax::Address;
    }
    result.corrected = corrected;
    result.reader_initialization = mode == 6;
    (!result.bytes.is_empty()).then_some(result)
}

#[expect(
    clippy::too_many_lines,
    reason = "The MaxiCode table dispatcher shares shift/latch and structured-append state for a single payload cursor."
)]
fn parse(data: &[u16]) -> Option<Payload> {
    let mut bytes = Vec::new();
    let mut text = String::new();
    let mut segment_start = 0;
    let mut eci = None;
    let mut state = 0usize;
    let mut shift: Option<(usize, usize)> = None;
    let mut index = 0;
    let mut structured_append = None;
    // A second PAD would name part 5 of 2: both fill an empty message.
    if let [33, info, ..] = *data
        && info != 33
    {
        let count = usize::from(info & 7) + 1;
        let sequence_index = usize::from(info >> 3) + 1;
        if count < 2 || sequence_index > count {
            return None;
        }
        structured_append = Some(StructuredAppend {
            index: sequence_index,
            count,
            id: None,
            parity: None,
        });
        index = 2;
    }
    while index < data.len() {
        let code = data[index] as usize;
        index += 1;
        if code >= 64 {
            return None;
        }
        let active = shift.map_or(state, |(s, _)| s);
        if let Some((s, remaining)) = shift {
            shift = (remaining > 1).then(|| (s, remaining - 1));
        }
        let value = CHARS[active][code];
        if value >= 0 {
            bytes.push(value.to_le_bytes()[0]);
            continue;
        }
        match code {
            27 => {
                text.push_str(&encoding::decode_segment(&bytes[segment_start..], eci)?);
                segment_start = bytes.len();
                let first = *data.get(index)? as usize;
                index += 1;
                let (mut value, count) = match first {
                    0..32 => (first, 0),
                    32..48 => (first & 15, 1),
                    48..56 => (first & 7, 2),
                    56..60 => (first & 3, 3),
                    _ => return None,
                };
                for _ in 0..count {
                    value = (value << 6) | *data.get(index)? as usize;
                    index += 1;
                }
                if value > 999_999 {
                    return None;
                }
                eci = Some(value);
            }
            31 => {
                let mut number = 0u32;
                for _ in 0..5 {
                    number = (number << 6) | u32::from(*data.get(index)?);
                    index += 1;
                }
                if number > 999_999_999 {
                    return None;
                }
                bytes.extend(format!("{number:09}").as_bytes());
            }
            28 | 33 => {
                // PAD is terminal; do not trim spaces or other real payload bytes.
                if data[index..].iter().any(|&c| c as usize != code) {
                    return None;
                }
                break;
            }
            56 | 57 if active == 1 => shift = Some((0, code - 54)),
            58 if active >= 2 => {
                state = 0;
                shift = None;
            }
            59 if active <= 1 => shift = Some((1 - active, 1)),
            60..=62 => {
                let target = [3, 4, 2][code - 60];
                if data.get(index) == Some(&usize_u16(code)) {
                    index += 1;
                    state = target;
                    shift = None;
                } else {
                    shift = Some((target, 1));
                }
            }
            63 => {
                state = usize::from(active != 1);
                shift = None;
            }
            _ => return None,
        }
    }
    if shift.is_some() {
        return None;
    }
    text.push_str(&encoding::decode_segment(&bytes[segment_start..], eci)?);
    Some(Payload {
        structured_append,
        bytes,
        text,
        ..Payload::default()
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::multiformat::maxicode_tables::MARKERS;

    /// The check words of a secondary message of PADs, the same in both of its blocks.
    const PADS: [u16; 20] = [
        60, 40, 9, 43, 14, 50, 12, 53, 57, 58, 36, 28, 10, 53, 37, 30, 14, 5, 31, 40,
    ];

    /// The primary message of mode 2 with postal code 1, country 276 and service 1.
    const CARRIER: [u16; 20] = [
        18, 0, 0, 0, 0, 16, 0, 5, 5, 0, 40, 19, 9, 33, 3, 50, 56, 19, 45, 60,
    ];

    /// The words of a symbol with this primary message and an empty secondary one.
    fn words(primary: [u16; 20]) -> [u16; 144] {
        let mut words = [33; 144];
        words[..20].copy_from_slice(&primary);
        for (i, word) in words[104..].iter_mut().enumerate() {
            *word = PADS[i / 2];
        }
        words
    }

    /// What this symbol says.
    fn read(primary: [u16; 20]) -> Option<Payload> {
        decode_words(&mut words(primary))
    }

    /// Whether each module of the symbol with [`CARRIER`] is dark.
    pub(crate) fn matrix() -> Vec<bool> {
        let words = words(CARRIER);
        let is_dark = |(i, &position): (usize, &u16)| match usize::from(position) {
            0 => MARKERS.contains(&(i / 30, i % 30)),
            position => words[(position - 1) / 6] >> (5 - (position - 1) % 6) & 1 == 1,
        };
        GRID.iter().enumerate().map(is_dark).collect()
    }

    #[test]
    fn a_symbol_with_only_a_structured_carrier_message_reads() {
        let empty = read(CARRIER).unwrap();
        assert_eq!(empty.text, "1\x1d276\x1d001\x1d");
        assert_eq!(empty.text.as_bytes(), empty.bytes);
        assert_eq!((empty.structured_append, empty.corrected), (None, 0));
        // Mode 4 has nothing beside its message.
        let message = [
            4, 33, 33, 33, 33, 33, 33, 33, 33, 33, 9, 44, 53, 20, 38, 49, 10, 59, 61, 4,
        ];
        assert!(read(message).is_none());
    }

    #[test]
    fn a_pad_and_a_number_name_the_part_of_a_sequence() {
        let part = parse(&[33, 1, 1]).unwrap();
        let place = part.structured_append.map(|part| (part.index, part.count));
        assert_eq!((&*part.text, place), ("A", Some((1, 2))));
        // Part 3 of 2.
        assert!(parse(&[33, 17, 1]).is_none());
    }
}
