//! Code 39, Extended Code 39, Code 32 and PZN.
//!
//! All four are plain Code 39 symbols (wide:narrow 3:1, one narrow module
//! between characters, `*` start and stop). Extended Code 39, Code 32 and PZN
//! differ only in how the character string is made:
//!
//! * Code 39 takes `0-9 A-Z - . space $ / + %`; the optional mod-43 check
//!   character (`Options::check_digits`) is appended and, like the reader, the
//!   reported text contains it.
//! * Extended Code 39 takes any ASCII character: those outside the plain set
//!   become a shift character (`$ % / +`) and a letter. The check character is
//!   not supported (the reader could not tell a check character `$ % / +`
//!   from a dangling shift).
//! * Code 32 takes the 8 digits of the pharmacy number or the 9 digits with the
//!   check digit, and prints them as six base-32 characters. The text is the
//!   9-digit number.
//! * PZN takes 6 digits (PZN-7 without check digit), 7 digits (PZN-8 without
//!   check digit) or 8 digits (PZN-8 with check digit, verified), and prints
//!   `-` and the digits including the mod-11 check digit. A 7-digit input is
//!   always read as PZN-8 without check digit. The text is the number without
//!   `-`.

use crate::symbol::{Linear, SymbolKind};
use crate::{Encoded, Error, Format, Options, Result, ascii, digits};

pub(crate) const ALPHABET: &[u8; 43] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";
const CODE32_ALPHABET: &[u8; 32] = b"0123456789BCDFGHJKLMNPQRSTUVWXYZ";
/// Wide-element bit masks (first element in the highest of nine bits) per
/// `ALPHABET` index; entry 43 is the `*` start/stop character.
const PATTERNS: [u16; 44] = [
    0x034, 0x121, 0x061, 0x160, 0x031, 0x130, 0x070, 0x025, 0x124, 0x064, 0x109, 0x049, 0x148,
    0x019, 0x118, 0x058, 0x00d, 0x10c, 0x04c, 0x01c, 0x103, 0x043, 0x142, 0x013, 0x112, 0x052,
    0x007, 0x106, 0x046, 0x016, 0x181, 0x0c1, 0x1c0, 0x091, 0x190, 0x0d0, 0x085, 0x184, 0x0c4,
    0x0a8, 0x0a2, 0x08a, 0x02a, 0x094,
];

/// Push the `n` elements of `bits` (first element in the highest bit): set is
/// wide (3 modules), clear is narrow.
pub(crate) fn elements(bits: u16, n: u32, out: &mut Vec<u8>) {
    out.extend((0..n).rev().map(|i| if bits >> i & 1 == 1 { 3 } else { 1 }));
}

fn index(c: u8) -> Option<usize> {
    ALPHABET.iter().position(|&a| a == c)
}

/// Full-ASCII pair (shift character, letter) of `b`, if it has no plain character.
pub(crate) fn pair(b: u8) -> Option<[u8; 2]> {
    let (shift, letter) = match b {
        0 => (b'%', b'U'),
        1..=26 => (b'$', b'A' + b - 1),
        27..=31 => (b'%', b'A' + b - 27),
        b'!'..=b'/' if !matches!(b, b'-' | b'.') => (b'/', b'A' + b - b'!'),
        b':' => (b'/', b'Z'),
        b';'..=b'?' => (b'%', b'F' + b - b';'),
        b'@' => (b'%', b'V'),
        b'['..=b'_' => (b'%', b'K' + b - b'['),
        b'`' => (b'%', b'W'),
        b'a'..=b'z' => (b'+', b'A' + b - b'a'),
        b'{'..=127 => (b'%', b'P' + b - b'{'),
        _ => return None,
    };
    Some([shift, letter])
}

/// GS1-style mod-10 of the Code 32 body: odd positions (second, fourth, ...)
/// count the digit sum of twice the digit.
fn code32_check(body: &[u8]) -> u8 {
    let sum: u8 = body
        .iter()
        .enumerate()
        .map(|(i, &d)| {
            if i % 2 == 1 {
                d * 2 / 10 + d * 2 % 10
            } else {
                d
            }
        })
        .sum();
    sum % 10
}

/// Mod-11 check digit of a PZN body (weights from 1 for PZN-8, 2 for PZN-7).
fn pzn_check(body: &[u8]) -> Option<u8> {
    let first = if body.len() == 7 { 1 } else { 2 };
    let sum: u32 = body
        .iter()
        .zip(first..)
        .map(|(&d, w)| u32::from(d) * w)
        .sum();
    // Remainder 10 has no check digit: the number is not issued.
    u8::try_from(sum % 11).ok().filter(|&c| c < 10)
}

fn number(d: &[u8]) -> String {
    d.iter().map(|&x| char::from(b'0' + x)).collect()
}

/// Digits of `data` as `body_len` digits plus a check digit, accepting the check
/// digit given or not; a wrong one is rejected.
fn with_check(
    mut d: Vec<u8>,
    body_len: usize,
    what: &str,
    check: impl Fn(&[u8]) -> Option<u8>,
) -> Result<Vec<u8>> {
    let c = check(&d[..body_len.min(d.len())]);
    if d.len() == body_len {
        d.push(c.ok_or_else(|| Error::InvalidData(format!("{what} has no valid check digit")))?);
    } else if c != Some(d[body_len]) {
        return Err(Error::InvalidData(format!("{what} check digit is wrong")));
    }
    Ok(d)
}

fn content(format: Format, data: &[u8], options: &Options) -> Result<(Vec<u8>, String)> {
    let text = ascii(data, format.name())?;
    if data.is_empty() {
        return Err(Error::InvalidData("Code 39 needs a character".into()));
    }
    match format {
        Format::Code32 => {
            let d = digits(data, "Code 32")?;
            if !matches!(d.len(), 8 | 9) {
                return Err(Error::InvalidData("Code 32 needs 8 or 9 digits".into()));
            }
            let d = with_check(d, 8, "Code 32", |b| Some(code32_check(b)))?;
            let mut value = d.iter().fold(0u32, |v, &x| v * 10 + u32::from(x));
            let mut chars = [b'0'; 6];
            for c in chars.iter_mut().rev() {
                *c = CODE32_ALPHABET[(value % 32) as usize];
                value /= 32;
            }
            Ok((chars.to_vec(), number(&d)))
        }
        Format::Pzn => {
            let d = digits(data, "PZN")?;
            let d = match d.len() {
                6 | 7 => {
                    let body = d.len();
                    with_check(d, body, "PZN", pzn_check)?
                }
                8 => with_check(d, 7, "PZN", pzn_check)?,
                _ => return Err(Error::InvalidData("PZN needs 6, 7 or 8 digits".into())),
            };
            let mut chars = vec![b'-'];
            chars.extend(d.iter().map(|&x| b'0' + x));
            Ok((chars, number(&d)))
        }
        Format::Code39Extended => {
            let mut chars = Vec::with_capacity(data.len() * 2);
            for &b in data {
                match pair(b) {
                    Some(p) if index(b).is_none() || b"$/+%".contains(&b) => chars.extend(p),
                    _ => chars.push(b),
                }
            }
            Ok((chars, text))
        }
        _ => {
            let mut chars = data.to_vec();
            let mut sum = 0;
            for &c in data {
                sum += index(c).ok_or_else(|| {
                    Error::InvalidData(format!("Code 39 cannot encode {:?}", char::from(c)))
                })?;
            }
            if options.check_digits(0, 1, "Code 39")? == 1 {
                chars.push(ALPHABET[sum % 43]);
            }
            let text = String::from_utf8_lossy(&chars).into_owned();
            Ok((chars, text))
        }
    }
}

pub(crate) fn encode(format: Format, data: &[u8], options: &Options) -> Result<Encoded> {
    let (chars, text) = content(format, data, options)?;
    let mut widths = Vec::with_capacity(chars.len() * 10 + 20);
    let framed = std::iter::once(43)
        .chain(chars.iter().map(|&c| index(c).unwrap_or(0)))
        .chain(std::iter::once(43));
    for (i, v) in framed.enumerate() {
        if i > 0 {
            widths.push(1);
        }
        elements(PATTERNS[v], 9, &mut widths);
    }
    Ok((
        SymbolKind::Linear(Linear::new(widths, Linear::DEFAULT_HEIGHT)),
        text,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(format: Format, data: &[u8], check_digit: bool) -> String {
        let o = Options {
            check_digits: Some(u8::from(check_digit)),
            ..Options::default()
        };
        String::from_utf8(content(format, data, &o).unwrap().0).unwrap()
    }

    #[test]
    fn check_character() {
        assert_eq!(chars(Format::Code39, b"AB", true), "ABL");
        assert_eq!(chars(Format::Code39, b"AB", false), "AB");
        assert!(content(Format::Code39, b"ab", &Options::default()).is_err());
    }

    #[test]
    fn code32() {
        let (c, text) = content(Format::Code32, b"01234567", &Options::default()).unwrap();
        assert_eq!((c.as_slice(), text.as_str()), (&b"0CSSBD"[..], "012345676"));
        assert!(content(Format::Code32, b"012345677", &Options::default()).is_err());
        assert!(content(Format::Code32, b"012345676", &Options::default()).is_ok());
    }

    #[test]
    fn pzn() {
        assert_eq!(chars(Format::Pzn, b"0253287", false), "-02532876");
        assert_eq!(chars(Format::Pzn, b"02532876", false), "-02532876");
        // PZN-7: 4*2 + 9*3 + 0*4 + 8*5 + 8*6 + 0*7 = 123, 123 % 11 = 2.
        assert_eq!(chars(Format::Pzn, b"490880", false), "-4908802");
        assert!(content(Format::Pzn, b"02532877", &Options::default()).is_err());
    }

    #[test]
    fn extended_pairs() {
        assert_eq!(chars(Format::Code39Extended, b"a$", false), "+A/D");
        assert_eq!(chars(Format::Code39Extended, b"\t\x7f", false), "$I%T");
    }
}
