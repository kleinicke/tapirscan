//! Code 93 with full ASCII and the two check characters C and K.
//!
//! Characters outside `0-9 A-Z - . space $ / + %` are written as a shift
//! character ($, %, /, +) and a letter, as in Extended Code 39. The text is
//! the payload (ASCII). The symbol ends with the one-module termination bar.

use crate::code39::pair;
use crate::linear_tables::C93 as PATTERNS;
use crate::symbol::{Linear, SymbolKind};
use crate::{Encoded, Error, Options, Result, ascii};

const ALPHABET: &[u8; 43] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";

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
