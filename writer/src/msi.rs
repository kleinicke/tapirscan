//! MSI Plessey with a mod-10 check digit (always appended).
//!
//! Each digit is four bits, most significant first; a 1 is a 2-module bar and a
//! 1-module space, a 0 a 1-module bar and a 2-module space. The symbol starts
//! with a 1 pair and ends with a 0 pair and a 1-module bar. The check digit
//! doubles every second digit from the right (digit sums of the products); the
//! text includes it, like the reader's. The reader needs at least three data
//! digits.

use crate::symbol::{Linear, SymbolKind};
use crate::{Encoded, Error, Options, Result, digits};

fn check(data: &[u8]) -> u8 {
    let sum: u32 = data
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| {
            let v = u32::from(d) * if i % 2 == 0 { 2 } else { 1 };
            v / 10 + v % 10
        })
        .sum();
    u8::try_from((10 - sum % 10) % 10).unwrap_or(0)
}

pub(crate) fn encode(data: &[u8], _options: &Options) -> Result<Encoded> {
    let mut d = digits(data, "MSI Plessey")?;
    if d.is_empty() {
        return Err(Error::InvalidData("MSI Plessey needs a digit".into()));
    }
    d.push(check(&d));
    let mut widths = vec![2, 1];
    for &x in &d {
        for bit in (0..4).rev() {
            widths.extend(if x >> bit & 1 == 1 { [2, 1] } else { [1, 2] });
        }
    }
    widths.extend([1, 2, 1]);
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
    fn check_digit() {
        assert_eq!(check(&[1, 2, 3, 4, 5, 6]), 6);
        assert_eq!(check(&[1, 2, 3, 4, 5, 6, 7]), 4);
    }
}
