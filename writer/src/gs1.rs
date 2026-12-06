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

/// One bracketed element string: its AI and value.
type Element<'a> = (&'a [u8], &'a [u8]);

/// Split bracketed element strings into `(AI, value)` pairs. `None` when the
/// data is not bracketed (it is then assumed to be converted already).
fn elements(data: &[u8]) -> Result<Option<Vec<Element<'_>>>> {
    let (open, close) = match data.first() {
        None => return Err(Error::InvalidData("GS1 data is empty".into())),
        Some(b'(') => (b'(', b')'),
        Some(b'[') => (b'[', b']'),
        _ => return Ok(None),
    };
    let mut out = Vec::new();
    let mut i = 0;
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
        out.push((ai, value));
        i = value_end;
    }
    Ok(Some(out))
}

/// Convert bracketed GS1 element strings to the FNC1-separated form. Data that
/// does not start with `(` or `[` is assumed to be converted already. Empty data
/// is rejected: a symbol holding only the leading FNC1 carries nothing.
pub(crate) fn parse(data: &[u8]) -> Result<Vec<u8>> {
    let Some(elements) = elements(data)? else {
        return Ok(data.to_vec());
    };
    let mut out = Vec::with_capacity(data.len());
    let mut need_fnc1 = false;
    for (ai, value) in elements {
        if need_fnc1 {
            out.push(FNC1);
        }
        out.extend_from_slice(ai);
        out.extend_from_slice(value);
        need_fnc1 = !fixed_length(&ai[..2]);
    }
    Ok(out)
}

/// The printed form of bracketed element strings: every AI in parentheses.
/// `None` when the data is not bracketed.
pub(crate) fn printed(data: &[u8]) -> Option<String> {
    let elements = elements(data).ok().flatten()?;
    let mut out = String::new();
    for (ai, value) in elements {
        out.push('(');
        out.extend(ai.iter().map(|&c| char::from(c)));
        out.push(')');
        out.extend(value.iter().map(|&c| char::from(c)));
    }
    Some(out)
}

/// The GS1 check digit (mod 10, weights 3 and 1 from the right) of `body`.
fn check_digit(body: &[u8]) -> u8 {
    let sum: u32 = body
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| u32::from(d - b'0') * if i % 2 == 0 { 3 } else { 1 })
        .sum();
    b'0' + ((10 - sum % 10) % 10) as u8
}

fn bad(ai: &[u8], what: &str) -> Error {
    Error::InvalidData(format!("GS1 ({}): {what}", String::from_utf8_lossy(ai)))
}

/// How the value of a known AI is checked.
enum Rule {
    /// Exactly `len` digits, the last a GS1 check digit when `check` is set.
    Digits { len: usize, check: bool },
    /// Six digits forming a YYMMDD date (day 00 is allowed).
    Date,
    /// At most `max` characters, digits only when `digits` is set.
    UpTo { max: usize, digits: bool },
}

/// Check bracketed element strings against the GS1 General Specifications for
/// the common AIs: value lengths, digits-only fields, dates and check digits.
/// AIs not listed here pass. The data must be bracketed, because converted data
/// has no AI boundaries to check.
pub(crate) fn validate(data: &[u8]) -> Result<()> {
    let Some(elements) = elements(data)? else {
        return Err(Error::InvalidData(
            "strict GS1 needs bracketed element strings, e.g. (01)09501101530003".into(),
        ));
    };
    for (ai, v) in elements {
        let rule = match ai {
            b"00" => Rule::Digits {
                len: 18,
                check: true,
            },
            b"01" | b"02" => Rule::Digits {
                len: 14,
                check: true,
            },
            b"410" | b"411" | b"412" | b"413" | b"414" | b"415" | b"416" | b"417" => Rule::Digits {
                len: 13,
                check: true,
            },
            [b'1', b'1' | b'2' | b'3' | b'5' | b'6' | b'7'] => Rule::Date,
            b"20" => Rule::Digits {
                len: 2,
                check: false,
            },
            [b'3', b'1'..=b'6', _, _] => Rule::Digits {
                len: 6,
                check: false,
            },
            b"30" | b"37" => Rule::UpTo {
                max: 8,
                digits: true,
            },
            b"10" | b"21" | b"420" => Rule::UpTo {
                max: 20,
                digits: false,
            },
            b"22" | b"240" | b"241" | b"250" | b"400" | b"401" => Rule::UpTo {
                max: 30,
                digits: false,
            },
            _ => continue,
        };
        let all_digits = v.iter().all(u8::is_ascii_digit);
        match rule {
            Rule::Digits { len, check } => {
                if !all_digits || v.len() != len {
                    return Err(bad(ai, &format!("needs exactly {len} digits")));
                }
                if check && v[len - 1] != check_digit(&v[..len - 1]) {
                    return Err(bad(ai, "wrong check digit"));
                }
            }
            Rule::Date => {
                let pair = |i: usize| (v[i] - b'0') * 10 + v[i + 1] - b'0';
                if !all_digits || v.len() != 6 || !(1..=12).contains(&pair(2)) || pair(4) > 31 {
                    return Err(bad(ai, "needs a valid YYMMDD date"));
                }
            }
            Rule::UpTo { max, digits } => {
                if v.len() > max {
                    return Err(bad(ai, &format!("holds at most {max} characters")));
                }
                if digits && !all_digits {
                    return Err(bad(ai, "digits only"));
                }
            }
        }
    }
    Ok(())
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

    #[test]
    fn strict_validation() {
        let ok = |d: &[u8]| super::validate(d).is_ok();
        assert!(ok(b"(01)09501101530003(10)AB(17)250101"));
        assert!(!ok(b"(01)09501101530004"), "check digit");
        assert!(!ok(b"(01)0950110153000"), "length");
        assert!(!ok(b"(17)251301"), "month");
        assert!(ok(b"(00)106141411234567897(3103)000123(37)12"));
        assert!(!ok(b"(10)123456789012345678901"), "too long");
        assert!(ok(b"(99)anything goes"), "unknown AI");
        assert!(!ok(b"010950110153000310AB"), "not bracketed");
    }

    #[test]
    fn strict_is_opt_in_and_needs_gs1() {
        use crate::{Format, Options, encode};
        let o = |gs1, gs1_strict| Options {
            gs1,
            gs1_strict,
            ..Options::default()
        };
        let bad = b"(01)09501101530004";
        assert!(encode(Format::QrCode, bad, &o(true, false)).is_ok());
        assert!(encode(Format::QrCode, bad, &o(true, true)).is_err());
        assert!(encode(Format::QrCode, b"(01)09501101530003", &o(true, true)).is_ok());
        assert!(encode(Format::QrCode, bad, &o(false, true)).is_err());
    }
}
