//! Code 93 with full ASCII and the two check characters C and K.
//!
//! Characters outside `0-9 A-Z - . space $ / + %` are written as a shift
//! character ($, %, /, +) and a letter, as in Extended Code 39. The text is
//! the payload (ASCII). The symbol ends with the one-module termination bar.

use crate::code39::pair;
use crate::symbol::{Linear, SymbolKind};
use crate::{Encoded, Error, Options, Result, ascii};

const ALPHABET: &[u8; 43] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";
/// Module patterns (nine modules, first in the highest bit, set is a bar) per
/// value 0-46 and the `*` start/stop character (47).
const PATTERNS: [u16; 48] = [
    0x114, 0x148, 0x144, 0x142, 0x128, 0x124, 0x122, 0x150, 0x112, 0x10a, 0x1a8, 0x1a4, 0x1a2,
    0x194, 0x192, 0x18a, 0x168, 0x164, 0x162, 0x134, 0x11a, 0x158, 0x14c, 0x146, 0x12c, 0x116,
    0x1b4, 0x1b2, 0x1ac, 0x1a6, 0x196, 0x19a, 0x16c, 0x166, 0x136, 0x13a, 0x12e, 0x1d4, 0x1d2,
    0x1ca, 0x16e, 0x176, 0x1ae, 0x126, 0x1da, 0x1d6, 0x132, 0x15e,
];

/// Check character over `values` with weights 1.. from the right, cycling at `cap`.
fn check(values: &[usize], cap: usize) -> usize {
    values
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &v)| v * (i % cap + 1))
        .sum::<usize>()
        % 47
}

pub(crate) fn encode(data: &[u8], _options: &Options) -> Result<Encoded> {
    let text = ascii(data, "Code 93")?;
    if data.is_empty() {
        return Err(Error::InvalidData("Code 93 needs a character".into()));
    }
    let mut values = Vec::with_capacity(data.len() * 2 + 4);
    for &b in data {
        if let Some(v) = ALPHABET.iter().position(|&a| a == b) {
            values.push(v);
        } else if let Some([shift, letter]) = pair(b) {
            let s = ["$", "%", "/", "+"]
                .iter()
                .position(|x| x.as_bytes()[0] == shift)
                .unwrap_or(0);
            values.push(43 + s);
            values.push(ALPHABET.iter().position(|&a| a == letter).unwrap_or(0));
        }
    }
    let c = check(&values, 20);
    values.push(c);
    let k = check(&values, 15);
    values.push(k);
    let mut modules = Vec::with_capacity(values.len() * 9 + 28);
    for v in std::iter::once(47).chain(values).chain(std::iter::once(47)) {
        modules.extend((0..9).rev().map(|i| PATTERNS[v] >> i & 1 == 1));
    }
    modules.push(true);
    Ok((
        SymbolKind::Linear(Linear::from_modules(&modules, Linear::DEFAULT_HEIGHT)),
        text,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_characters() {
        // "TEST93": spec example, checks + and 6 are C=+ (41) and K=6 (6).
        let v: Vec<usize> = b"TEST93"
            .iter()
            .map(|c| ALPHABET.iter().position(|a| a == c).unwrap())
            .collect();
        let c = check(&v, 20);
        assert_eq!(ALPHABET[c], b'+');
        let mut v = v;
        v.push(c);
        assert_eq!(ALPHABET[check(&v, 15)], b'6');
    }
}
