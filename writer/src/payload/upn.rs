//! UPN QR, the Slovenian payment order (ZBS technical standard): a header, 18
//! lines of payer, payment and recipient and a three-digit control sum.
//!
//! Fields (all text at most the given characters): `payer_iban` (34),
//! `deposit` and `withdrawal` (flags), `payer_reference` (26), `payer_name`
//! (33), `payer_street` (33), `payer_town` (33), `amount` (euros, at most 9
//! digits and two decimals, written as 11 digits of cents; absent for an
//! amount the payer fills in), `payment_date` (`DD.MM.YYYY`), `urgent` (flag),
//! `purpose_code` (four upper-case letters), `purpose` (42), `due_date`
//! (`DD.MM.YYYY`), `iban` (the recipient's, mandatory), `reference` (the
//! model and the number together, at most 26 characters and no spaces, such as
//! `SI121234-5-67890`; an `RF` reference is checked), `creditor_name` (33,
//! mandatory), `creditor_street` (33) and `creditor_town` (33, mandatory).
//!
//! The names, address lines and purpose (and the references) may not start or
//! end with a space. The text is encoded as ISO 8859-2, so every character of
//! every field must be in it (`"€"` or Cyrillic is an `invalid_data` error
//! naming the field). The control sum is the number of characters of the
//! nineteen lines before it, line feeds included. Level M and version 15 are
//! fixed by [`Variant::UpnQr`](crate::Variant).
//!
//! Source: the ZBS technical standard for UPN QR (`zbs-giz.si`, "Tehnicni
//! standard UPN QR"), which defines the 19 lines, the field rules and the
//! control sum (three digits and a line feed; the sum is `strlen(line + LF)`
//! over lines 1 to 19). No byte-exact specimen of a complete payload was
//! available; the expected texts in the tests are written out by hand from the
//! field table.

use super::iban::{amount, creditor_reference, iban};
use super::{Fields, chars, invalid, max_chars, no_edge_spaces, text};
use crate::Result;
use std::fmt::Write as _;

const KEYS: &[&str] = &[
    "payer_iban",
    "deposit",
    "withdrawal",
    "payer_reference",
    "payer_name",
    "payer_street",
    "payer_town",
    "amount",
    "payment_date",
    "urgent",
    "purpose_code",
    "purpose",
    "due_date",
    "iban",
    "reference",
    "creditor_name",
    "creditor_street",
    "creditor_town",
];

/// `value` when every character is in ISO 8859-2, the character set of the
/// code; otherwise an error naming the field.
fn latin2<'a>(key: &str, value: &'a str) -> Result<&'a str> {
    match value
        .chars()
        .find(|&c| crate::variant::latin2_byte(c).is_none())
    {
        None => Ok(value),
        Some(c) => invalid(format!(
            "`{key}` has the character {c:?} (U+{:04X}), which is not in ISO 8859-2, the \
             character set of UPN QR",
            u32::from(c)
        )),
    }
}

/// `DD.MM.YYYY`, a real date.
fn dotted_date(key: &str, v: &str) -> Result<()> {
    let b = v.as_bytes();
    if b.len() == 10 && b[2] == b'.' && b[5] == b'.' {
        let iso = format!("{}-{}-{}", &v[6..10], &v[3..5], &v[0..2]);
        if super::date(key, &iso).is_ok() {
            return Ok(());
        }
    }
    invalid(format!(
        "`{key}` must be a calendar date as DD.MM.YYYY, got `{v}`"
    ))
}

/// A creditor or payer reference: a model such as `SI12` or `RF18` followed by
/// the number, together without spaces (at most 26 characters).
fn reference(key: &str, v: &str) -> Result<String> {
    if v.contains(' ') {
        return invalid(format!(
            "`{key}` must be the model and the number together without spaces              (`SI121234-5-67890`, not `SI12 1234-5-67890`), got `{v}`"
        ));
    }
    let b = v.as_bytes();
    let model = b.len() > 4
        && (v.starts_with("SI") || v.starts_with("RF"))
        && b[2..4].iter().all(u8::is_ascii_digit);
    if !model {
        return invalid(format!(
            "`{key}` must start with a model such as SI12 or RF18, got `{v}`"
        ));
    }
    if v.starts_with("RF") {
        creditor_reference(key, v)?;
    }
    latin2(key, text(key, v, false)?)?;
    max_chars(key, v, 26).map(str::to_owned)
}

pub(super) fn build(f: &Fields) -> Result<String> {
    f.check("upn_qr", KEYS, &[])?;
    let line = |key: &str, max: usize| -> Result<String> {
        match f.get(key) {
            None => Ok(String::new()),
            Some(v) => Ok(latin2(
                key,
                max_chars(key, no_edge_spaces(key, text(key, v, false)?)?, max)?,
            )?
            .to_owned()),
        }
    };
    let flag = |key: &str| -> Result<String> {
        Ok(if f.flag(key)? {
            "X".to_owned()
        } else {
            String::new()
        })
    };
    let payer_iban = match f.get("payer_iban") {
        None => String::new(),
        Some(v) => iban("payer_iban", v)?,
    };
    let amount_text = match f.get("amount") {
        None => "00000000000".to_owned(),
        Some(a) => {
            let (units, cents) = amount("amount", a, 9, false)?;
            format!("{:011}", units * 100 + cents)
        }
    };
    let date = |key: &str| -> Result<String> {
        let v = f.get(key).unwrap_or("");
        if !v.is_empty() {
            dotted_date(key, v)?;
        }
        Ok(v.to_owned())
    };
    let purpose_code = match f.get("purpose_code") {
        None => String::new(),
        Some(p) if p.len() == 4 && p.bytes().all(|b| b.is_ascii_uppercase()) => p.to_owned(),
        Some(p) => {
            return invalid(format!(
                "`purpose_code` must be four upper-case letters, got `{p}`"
            ));
        }
    };
    let creditor_iban = iban("iban", f.require("iban")?)?;
    let required = |key: &str, max: usize| -> Result<String> {
        f.require(key)?;
        line(key, max)
    };
    let lines = [
        "UPNQR".to_owned(),
        payer_iban,
        flag("deposit")?,
        flag("withdrawal")?,
        f.get("payer_reference")
            .map(|r| reference("payer_reference", r))
            .transpose()?
            .unwrap_or_default(),
        line("payer_name", 33)?,
        line("payer_street", 33)?,
        line("payer_town", 33)?,
        amount_text,
        date("payment_date")?,
        flag("urgent")?,
        purpose_code,
        line("purpose", 42)?,
        date("due_date")?,
        creditor_iban,
        f.get("reference")
            .map(|r| reference("reference", r))
            .transpose()?
            .unwrap_or_default(),
        required("creditor_name", 33)?,
        line("creditor_street", 33)?,
        required("creditor_town", 33)?,
    ];
    let mut out = String::new();
    for l in &lines {
        out.push_str(l);
        out.push('\n');
    }
    let sum = chars(&out);
    if sum > 999 {
        return invalid(format!("the control sum {sum} does not fit three digits"));
    }
    let _ = writeln!(out, "{sum:03}");
    Ok(out)
}
