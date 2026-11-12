//! Telepen (ASCII) and Telepen Numeric.
//!
//! A character is eight bits, least significant bit first: seven data bits and
//! an even-parity bit. Bits become element pairs: `1` is narrow/narrow, `00`
//! wide/narrow, `010` wide/wide, and an isolated `0` narrow/wide, the pair
//! `01` opening and `10` closing such a run of `1`s; every character takes 16
//! modules. A symbol is the start character, the data, a mod-127 check
//! character and the stop character (wide:narrow 3:1).
//!
//! Telepen takes ASCII bytes 0-127, the text is the payload. Telepen Numeric
//! takes digits, where `X` may follow a digit: two characters become one
//! character (`dd` is 27 + the number, `dX` is 17 + `d`). An odd count gets a
//! leading `0` (as Zint does), so the text is the padded string.

use crate::symbol::{Linear, SymbolKind};
use crate::{Encoded, Error, Format, Options, Result};

type Rule = (&'static [u8], [u8; 2], bool);
/// Bit patterns taken, element widths and whether a `01` run is open afterwards.
const CLOSED: [Rule; 4] = [
    (&[1], [1, 1], false),
    (&[0, 0], [3, 1], false),
    (&[0, 1, 0], [3, 3], false),
    (&[0, 1], [1, 3], true),
];
const OPEN: [Rule; 2] = [(&[1], [1, 1], true), (&[1, 0], [1, 3], false)];

/// Append the element widths of `bits`; false if they cannot be tokenized.
fn tokens(bits: &[u8], open: bool, out: &mut Vec<u8>) -> bool {
    if bits.is_empty() {
        return !open;
    }
    let len = out.len();
    for &(pattern, widths, next_open) in if open { &OPEN[..] } else { &CLOSED[..] } {
        if bits.starts_with(pattern) {
            out.extend(widths);
            if tokens(&bits[pattern.len()..], next_open, out) {
                return true;
            }
            out.truncate(len);
        }
    }
    false
}

/// Elements of character `c` (0-127).
fn character(c: u8, out: &mut Vec<u8>) {
    let word = c | (u8::from(c.count_ones() & 1 == 1) << 7);
    let bits: Vec<u8> = (0..8).map(|i| word >> i & 1).collect();
    // Even parity always leaves a tokenization (checked for all 128 in the tests).
    tokens(&bits, false, out);
}

/// Payload characters of Telepen Numeric: digit pairs and `dX` pairs.
fn numeric(data: &[u8]) -> Result<(Vec<u8>, String)> {
    let mut s: Vec<u8> = data.to_vec();
    if s.len() % 2 == 1 {
        s.insert(0, b'0');
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    for p in s.chunks(2) {
        match (p[0], p[1]) {
            (a @ b'0'..=b'9', b @ b'0'..=b'9') => out.push(27 + (a - b'0') * 10 + (b - b'0')),
            (a @ b'0'..=b'9', b'X') => out.push(17 + (a - b'0')),
            _ => {
                return Err(Error::InvalidData(
                    "Telepen Numeric takes digits, with X only after a digit".into(),
                ));
            }
        }
    }
    Ok((out, String::from_utf8_lossy(&s).into_owned()))
}

pub(crate) fn encode(format: Format, data: &[u8], _options: &Options) -> Result<Encoded> {
    if data.is_empty() {
        return Err(Error::InvalidData("Telepen needs a character".into()));
    }
    let (mut words, text) = if format == Format::TelepenNumeric {
        numeric(data)?
    } else if data.is_ascii() {
        (data.to_vec(), String::from_utf8_lossy(data).into_owned())
    } else {
        return Err(Error::InvalidData("Telepen accepts ASCII only".into()));
    };
    let sum: u32 = words.iter().map(|&w| u32::from(w)).sum();
    words.push(u8::try_from((127 - sum % 127) % 127).unwrap_or(0));
    let mut widths = vec![1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 3, 3];
    widths.reserve(words.len() * 12 + 11);
    for &w in &words {
        character(w, &mut widths);
    }
    // The stop mirrors the start; its final one-module space is quiet zone.
    widths.extend([3, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1]);
    Ok((
        SymbolKind::Linear(Linear::new(widths, Linear::DEFAULT_HEIGHT)),
        text,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_character_takes_sixteen_modules() {
        for c in 0..128 {
            let mut w = Vec::new();
            character(c, &mut w);
            assert_eq!(w.iter().map(|&x| u32::from(x)).sum::<u32>(), 16, "{c}");
            assert_eq!(w.len() % 2, 0);
        }
    }

    #[test]
    fn numeric_pairs() {
        assert_eq!(numeric(b"1234").unwrap().0, [39, 61]);
        assert_eq!(
            numeric(b"12345").unwrap(),
            (vec![28, 50, 72], "012345".into())
        );
        assert_eq!(numeric(b"1X").unwrap().0, [18]);
        assert!(numeric(b"X1").is_err());
    }
}
