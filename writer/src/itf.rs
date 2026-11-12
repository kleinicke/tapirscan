//! Interleaved 2 of 5.
//!
//! Digits are paired: the first digit of a pair sets the five bars, the second
//! the five spaces (wide:narrow 3:1). The symbol needs an even number of
//! digits. Without a check digit (`Options::check_digits`) an odd count is rejected (padding
//! would change the content silently). With it the mod-10 check digit is
//! appended, and a leading `0` is added first when the data count is even, so
//! the total stays even. The text holds the digits as printed (padding and
//! check digit included), like the reader's.

use crate::symbol::{Linear, SymbolKind};
use crate::{Encoded, Error, Options, Result, digits, ean};

/// Wide-element masks (first element in the highest of five bits) per digit.
pub(crate) const DIGITS: [u8; 10] = [6, 17, 9, 24, 5, 20, 12, 3, 18, 10];

/// Width in modules of element `i` of digit `d`.
pub(crate) fn width(d: u8, i: usize) -> u8 {
    if DIGITS[usize::from(d)] >> (4 - i) & 1 == 1 {
        3
    } else {
        1
    }
}

/// Digits of `data` (at least one) with the optional check digit appended.
pub(crate) fn with_check(
    data: &[u8],
    check_digit: bool,
    what: &str,
    pad_even: bool,
) -> Result<Vec<u8>> {
    let mut d = digits(data, what)?;
    if d.is_empty() {
        return Err(Error::InvalidData(format!("{what} needs a digit")));
    }
    if check_digit {
        if pad_even && d.len() % 2 == 0 {
            d.insert(0, 0);
        }
        let c = ean::check_digit(&d);
        d.push(c);
    }
    Ok(d)
}

pub(crate) fn encode(data: &[u8], options: &Options) -> Result<Encoded> {
    let d = with_check(data, options.check_digits(0, 1, "ITF")? == 1, "ITF", true)?;
    if d.len() % 2 == 1 {
        return Err(Error::InvalidData(
            "ITF needs an even number of digits (or a check digit to complete an odd count)".into(),
        ));
    }
    let mut widths = vec![1, 1, 1, 1];
    for pair in d.chunks(2) {
        for i in 0..5 {
            widths.push(width(pair[0], i));
            widths.push(width(pair[1], i));
        }
    }
    widths.extend([3, 1, 1]);
    let text = d.iter().map(|&x| char::from(b'0' + x)).collect();
    Ok((
        SymbolKind::Linear(Linear::new(widths, Linear::DEFAULT_HEIGHT)),
        text,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_and_check() {
        let (_, t) = encode(b"1234", &Options::default()).unwrap();
        assert_eq!(t, "1234");
        assert!(encode(b"123", &Options::default()).is_err());
        let o = Options {
            check_digits: Some(1),
            ..Options::default()
        };
        // Weights 3,1,3 from the right: 3*3 + 2*1 + 1*3 = 14, check 6.
        assert_eq!(encode(b"123", &o).unwrap().1, "1236");
        assert_eq!(encode(b"12", &o).unwrap().1, "0123");
    }
}
