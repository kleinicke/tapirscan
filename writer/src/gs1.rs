//! GS1 element strings: `(01)09501101530003(10)ABC` → `0109501101530003` +
//! FNC1 + `10ABC`, with FNC1 written as the ASCII group separator (0x1D).

use crate::{Error, Result};

/// The FNC1 field separator inside converted GS1 data.
pub(crate) const FNC1: u8 = 0x1d;

/// Two-digit AI prefixes whose element strings have a predefined length, so no
/// FNC1 is needed after them (GS1 General Specifications, figure 7.8.5-2).
fn fixed_length(ai: &[u8]) -> bool {
    matches!(
        ai,
        [b'0', b'0' | b'1' | b'2' | b'3' | b'4']
            | [b'1', b'1'..=b'9']
            | [b'2', b'0']
            | [b'3', b'1'..=b'6']
            | [b'4', b'1']
    )
}

/// The data to encode: GS1 element strings converted by [`parse`] when `gs1`
/// is set, otherwise the data unchanged.
pub(crate) fn payload(data: &[u8], gs1: bool) -> Result<Vec<u8>> {
    if gs1 { parse(data) } else { Ok(data.to_vec()) }
}

/// Convert bracketed GS1 element strings to the FNC1-separated form. Data that
/// does not start with `(` or `[` is assumed to be converted already. Empty data
/// is rejected: a symbol holding only the leading FNC1 carries nothing.
pub(crate) fn parse(data: &[u8]) -> Result<Vec<u8>> {
    let (open, close) = match data.first() {
        None => return Err(Error::InvalidData("GS1 data is empty".into())),
        Some(b'(') => (b'(', b')'),
        Some(b'[') => (b'[', b']'),
        _ => return Ok(data.to_vec()),
    };
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    let mut need_fnc1 = false;
    while i < data.len() {
        if data[i] != open {
            return Err(Error::InvalidData("GS1: expected an AI in brackets".into()));
        }
        let end = data[i..]
            .iter()
            .position(|&c| c == close)
            .ok_or_else(|| Error::InvalidData("GS1: unclosed AI".into()))?
            + i;
        let ai = &data[i + 1..end];
        if !(2..=4).contains(&ai.len()) || !ai.iter().all(u8::is_ascii_digit) {
            return Err(Error::InvalidData("GS1: AI must be 2-4 digits".into()));
        }
        let value_end = data[end + 1..]
            .iter()
            .position(|&c| c == open)
            .map_or(data.len(), |p| p + end + 1);
        let value = &data[end + 1..value_end];
        if value.is_empty() || !value.iter().all(|c| (0x20..0x7f).contains(c)) {
            return Err(Error::InvalidData(
                "GS1: empty or non-printable value".into(),
            ));
        }
        if need_fnc1 {
            out.push(FNC1);
        }
        out.extend_from_slice(ai);
        out.extend_from_slice(value);
        need_fnc1 = !fixed_length(&ai[..2]);
        i = value_end;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn inserts_fnc1_after_variable_length_fields() {
        // (17) follows a variable-length (10), so it gets a separator; nothing
        // follows (01) because its length is predefined.
        assert_eq!(
            super::parse(b"(01)09501101530003(10)AB(17)250101").unwrap(),
            b"010950110153000310AB\x1d17250101".to_vec()
        );
    }
}
