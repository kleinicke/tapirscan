//! Laetus Pharmacode (one track).
//!
//! The payload is a decimal number from 3 to 131070. Reading from the right,
//! each bar is worth 1 (narrow) or 2 (wide) times a power of two. Narrow bars
//! are 1 module, wide bars 3 and spaces 2. The reader needs at least five bars
//! (numbers from 31). The text is the number without leading zeros.

use crate::symbol::{Linear, SymbolKind};
use crate::{Encoded, Error, Options, Result, digits};

pub(crate) fn encode(data: &[u8], _options: &Options) -> Result<Encoded> {
    let d = digits(data, "Pharmacode")?;
    let mut n = d.iter().try_fold(0u32, |v, &x| {
        v.checked_mul(10)
            .and_then(|v| v.checked_add(u32::from(x)))
            .filter(|&v| v <= 131_070)
    });
    if d.is_empty() || n.is_none_or(|v| v < 3) {
        return Err(Error::InvalidData(
            "Pharmacode is a number from 3 to 131070".into(),
        ));
    }
    let text = n.unwrap_or(0).to_string();
    let mut bars = Vec::with_capacity(16);
    while let Some(v) = n.filter(|&v| v > 0) {
        let wide = v % 2 == 0;
        bars.push(if wide { 3 } else { 1 });
        n = Some((v - if wide { 2 } else { 1 }) / 2);
    }
    let mut widths = Vec::with_capacity(bars.len() * 2);
    for (i, &b) in bars.iter().rev().enumerate() {
        if i > 0 {
            widths.push(2);
        }
        widths.push(b);
    }
    Ok((
        SymbolKind::Linear(Linear::new(widths, Linear::DEFAULT_HEIGHT)),
        text,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bars(n: &[u8]) -> Vec<u8> {
        match encode(n, &Options::default()).unwrap().0 {
            SymbolKind::Linear(l) => l.widths.into_iter().step_by(2).collect(),
            _ => unreachable!(),
        }
    }

    #[test]
    fn values() {
        // 3 = narrow(1) * 2 + narrow... from the right: 3 -> narrow, 1 -> narrow.
        assert_eq!(bars(b"3"), [1, 1]);
        assert_eq!(bars(b"131070"), [3; 16]);
        assert_eq!(bars(b"31"), [1; 5]);
        assert!(encode(b"2", &Options::default()).is_err());
        assert!(encode(b"131071", &Options::default()).is_err());
    }
}
