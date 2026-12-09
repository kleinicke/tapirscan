//! Account numbers, references and amounts shared by the payment payloads.

use super::invalid;
use crate::Result;

/// The ISO 7064 mod-97 remainder of uppercase letters and digits with the
/// first four characters moved to the end (ISO 13616 IBAN and ISO 11649
/// creditor reference).
fn mod97(value: &str) -> u32 {
    value[4..]
        .bytes()
        .chain(value[..4].bytes())
        .fold(0, |remainder, b| {
            if b.is_ascii_digit() {
                (remainder * 10 + u32::from(b - b'0')) % 97
            } else {
                (remainder * 100 + u32::from(b - b'A') + 10) % 97
            }
        })
}

/// Whether `iban` (no spaces) has the shape of an IBAN, two letters, two
/// digits and up to 30 letters or digits, and a correct mod-97 check.
#[must_use]
pub fn iban_valid(iban: &str) -> bool {
    let b = iban.as_bytes();
    (15..=34).contains(&b.len())
        && b[..2].iter().all(u8::is_ascii_uppercase)
        && b[2..4].iter().all(u8::is_ascii_digit)
        && b.iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && mod97(iban) == 1
}

/// An IBAN as printed (groups of four separated by spaces) without the
/// spaces, checked.
pub(crate) fn iban(key: &str, value: &str) -> Result<String> {
    let compact: String = value.chars().filter(|&c| c != ' ').collect();
    if compact.chars().any(|c| c.is_ascii_lowercase()) {
        return invalid(format!("`{key}` must be upper case: `{value}`"));
    }
    if !iban_valid(&compact) {
        return invalid(format!(
            "`{key}` is not a valid IBAN (shape or mod-97 check digits): `{value}`"
        ));
    }
    Ok(compact)
}

/// An ISO 11649 creditor reference (`RF`, two check digits, up to 21
/// letters or digits), spaces removed, checked.
pub(crate) fn creditor_reference(key: &str, value: &str) -> Result<String> {
    let compact: String = value.chars().filter(|&c| c != ' ').collect();
    let shape = (5..=25).contains(&compact.len())
        && compact.starts_with("RF")
        && compact
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    if !shape || mod97(&compact) != 1 {
        return invalid(format!(
            "`{key}` is not an ISO 11649 creditor reference (RF, two check digits, \
             up to 21 upper-case letters or digits, mod-97 check): `{value}`"
        ));
    }
    Ok(compact)
}

/// The check digit that completes the 26 digits of a Swiss QR reference
/// (recursive modulo 10, SIX Swiss Implementation Guidelines, annex B).
///
/// # Panics
///
/// If `digits` holds anything but ASCII digits.
#[must_use]
pub fn qr_reference_check_digit(digits: &str) -> u8 {
    const TABLE: [u8; 10] = [0, 9, 4, 6, 8, 2, 7, 1, 3, 5];
    let carry = digits.bytes().fold(0, |carry, b| {
        assert!(b.is_ascii_digit(), "digits only");
        TABLE[usize::from((carry + (b - b'0')) % 10)]
    });
    (10 - carry) % 10
}

/// An amount as `units` and `cents`: digits with at most two decimals after
/// a dot, at most `max_units` digits before it. With `no_leading_zero` a
/// units part other than `0` may not start with `0` (`007.5` is an error).
pub(crate) fn amount(
    key: &str,
    value: &str,
    max_units: usize,
    no_leading_zero: bool,
) -> Result<(u64, u64)> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (units, decimals) = value.split_once('.').unwrap_or((value, ""));
    let shape = digits(units) && (decimals.is_empty() && !value.contains('.') || digits(decimals));
    if !shape || decimals.len() > 2 {
        return invalid(format!(
            "`{key}` must be a plain amount with at most two decimals after a dot \
             (for example 12.50), got `{value}`"
        ));
    }
    if no_leading_zero && units.len() > 1 && units.starts_with('0') {
        return invalid(format!(
            "`{key}` must be written without leading zeros (`{}` instead of `{value}`)",
            value.trim_start_matches('0')
        ));
    }
    if units.trim_start_matches('0').len() > max_units {
        return invalid(format!(
            "`{key}` has more than {max_units} digits before the dot"
        ));
    }
    let cents = format!("{decimals:0<2}").parse::<u64>().unwrap_or(0);
    // At most 15 digits in all, so this fits.
    let units = units.parse::<u64>().unwrap_or(u64::MAX);
    Ok((units, cents))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_ibans() {
        for ok in [
            "DE89370400440532013000",
            "GB82WEST12345698765432",
            "DE33100205000001194700",
            "CH9300762011623852957",
            "SI56263300012039086",
            "LI21088100002324013AA",
        ] {
            assert!(iban_valid(ok), "{ok}");
        }
        for bad in [
            "DE89370400440532013001",
            "DE8937040044053201300",
            "de89370400440532013000",
        ] {
            assert!(!iban_valid(bad), "{bad}");
        }
    }

    #[test]
    fn iso_11649_example() {
        assert_eq!(
            creditor_reference("reference", "RF18 5390 0754 7034").unwrap(),
            "RF18539007547034"
        );
        assert!(creditor_reference("reference", "RF19 5390 0754 7034").is_err());
    }

    #[test]
    fn swiss_reference_check_digit() {
        // SIX Swiss Implementation Guidelines, annex B.
        assert_eq!(qr_reference_check_digit("21000000000313947143000901"), 7);
        assert_eq!(qr_reference_check_digit("00000000000000000000000000"), 0);
    }

    #[test]
    fn amounts() {
        assert_eq!(amount("a", "123.45", 9, false).unwrap(), (123, 45));
        assert_eq!(amount("a", "7.5", 9, false).unwrap(), (7, 50));
        assert_eq!(amount("a", "7", 9, false).unwrap(), (7, 0));
        for bad in [
            "",
            "1,5",
            "1.",
            ".5",
            "1.234",
            "-1",
            "1e3",
            "1234567890",
            "1 0",
        ] {
            assert!(amount("a", bad, 9, false).is_err(), "{bad}");
        }
        assert_eq!(amount("a", "007.5", 9, false).unwrap(), (7, 50));
        assert_eq!(amount("a", "0.5", 9, true).unwrap(), (0, 50));
        assert_eq!(amount("a", "0", 9, true).unwrap(), (0, 0));
        for bad in ["007.5", "00.50", "01"] {
            assert!(amount("a", bad, 9, true).is_err(), "{bad}");
        }
    }
}
