//! Codabar.
//!
//! The payload may begin and end with a start/stop character `A`-`D` (both or
//! neither); without them the symbol is printed `A ... A`. The data characters
//! are `0-9 - $ : / . +`. With `Options::check_digits` set to 1 a mod-16 check character
//! is appended: the sum of the character values (`0-9`, `-`=10, `$`=11, `:`=12,
//! `/`=13, `.`=14, `+`=15, `A`-`D`=16-19) of start, data and stop is completed
//! to a multiple of 16 by a character of value 0-15. The text is the data
//! (and check character) without start and stop, as the reader reports it.
//! Wide:narrow is 3:1, with one narrow module between characters.

use crate::code39::elements;
use crate::symbol::{Linear, SymbolKind};
use crate::{Encoded, Error, Options, Result};

const ALPHABET: &[u8; 20] = b"0123456789-$:/.+ABCD";
/// Wide-element masks (first element in the highest of seven bits) per `ALPHABET` index.
const PATTERNS: [u16; 20] = [
    3, 6, 9, 96, 18, 66, 33, 36, 48, 72, 12, 24, 69, 81, 84, 21, 26, 41, 11, 14,
];

pub(crate) fn encode(data: &[u8], options: &Options) -> Result<Encoded> {
    let value = |c: u8| ALPHABET.iter().position(|&a| a == c);
    let is_guard = |c: u8| (b'A'..=b'D').contains(&c);
    let (start, body, stop) = match data {
        [s, body @ .., e] if is_guard(*s) && is_guard(*e) => (*s, body, *e),
        _ if data.iter().any(|&c| is_guard(c)) => {
            return Err(Error::InvalidData(
                "Codabar start and stop characters must come as a pair around the data".into(),
            ));
        }
        _ => (b'A', data, b'A'),
    };
    if body.is_empty() {
        return Err(Error::InvalidData("Codabar needs a data character".into()));
    }
    let mut chars = body.to_vec();
    let mut values = Vec::with_capacity(chars.len() + 3);
    for &c in &chars {
        match value(c) {
            Some(v) if v < 16 => values.push(v),
            _ => {
                return Err(Error::InvalidData(format!(
                    "Codabar cannot encode {:?}",
                    char::from(c)
                )));
            }
        }
    }
    if options.check_digits(0, 1, "Codabar")? == 1 {
        let sum: usize =
            values.iter().sum::<usize>() + value(start).unwrap_or(0) + value(stop).unwrap_or(0);
        let c = ALPHABET[(16 - sum % 16) % 16];
        chars.push(c);
    }
    let text = String::from_utf8_lossy(&chars).into_owned();
    let mut widths = Vec::with_capacity(chars.len() * 8 + 16);
    for (i, c) in std::iter::once(start)
        .chain(chars)
        .chain(std::iter::once(stop))
        .enumerate()
    {
        if i > 0 {
            widths.push(1);
        }
        elements(PATTERNS[value(c).unwrap_or(0)], 7, &mut widths);
    }
    Ok((
        SymbolKind::Linear(Linear::new(widths, Linear::DEFAULT_HEIGHT)),
        text,
    ))
}
