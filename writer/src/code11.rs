//! Code 11 (USD-8), after Zint's `code11.c`.

use crate::symbol::{Linear, SymbolKind};
use crate::{Encoded, Error, Options, Result};

/// Bar/space widths of 0-9 and `-`; the last entry is start/stop.
const TABLE: [[u8; 6]; 12] = [
    [1, 1, 1, 1, 2, 1],
    [2, 1, 1, 1, 2, 1],
    [1, 2, 1, 1, 2, 1],
    [2, 2, 1, 1, 1, 1],
    [1, 1, 2, 1, 2, 1],
    [2, 1, 2, 1, 1, 1],
    [1, 2, 2, 1, 1, 1],
    [1, 1, 1, 2, 2, 1],
    [2, 1, 1, 2, 1, 1],
    [2, 1, 1, 1, 1, 1],
    [1, 1, 2, 1, 1, 1],
    [1, 1, 2, 2, 1, 1],
];

const CHARS: &[u8; 11] = b"0123456789-";

/// Digits and `-`, up to 140 characters. `mode` is the number of check
/// digits: 2 (C and K, the default), 1 (C only) or 0.
pub(crate) fn encode(data: &[u8], options: &Options) -> Result<Encoded> {
    if data.is_empty() || data.len() > 140 {
        return Err(Error::InvalidData(
            "Code 11 takes 1 to 140 characters".into(),
        ));
    }
    let mut values: Vec<usize> = data
        .iter()
        .map(|&c| CHARS.iter().position(|&x| x == c))
        .collect::<Option<_>>()
        .ok_or_else(|| Error::InvalidData("Code 11 accepts digits and '-' only".into()))?;
    let checks = match options.mode {
        None | Some(2) => 2,
        Some(n @ (0 | 1)) => n,
        Some(n) => {
            return Err(Error::InvalidOption(format!(
                "Code 11 check digits {n} (0, 1 or 2)"
            )));
        }
    };
    let mut text = String::from_utf8_lossy(data).into_owned();
    for max_weight in [10, 9].into_iter().take(usize::from(checks)) {
        let sum: usize = values
            .iter()
            .rev()
            .enumerate()
            .map(|(i, &v)| (i % max_weight + 1) * v)
            .sum();
        let check = sum % 11;
        values.push(check);
        text.push(char::from(CHARS[check]));
    }
    let mut widths = TABLE[11].to_vec();
    for &v in &values {
        widths.extend(TABLE[v]);
    }
    widths.extend(&TABLE[11][..5]);
    Ok((
        SymbolKind::Linear(Linear::new(widths, Linear::DEFAULT_HEIGHT)),
        text,
    ))
}
