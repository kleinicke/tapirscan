//! EPC069-12 SEPA credit transfer QR Code (Girocode, BCD version 002).
//!
//! Fields: `name` (the beneficiary, at most 70 characters), `iban` (checked),
//! `bic` (optional with version 002), `amount` (euros, 0.01 to 999999999.99),
//! `purpose` (a four-letter ISO 20022 purpose code), `reference` (a
//! structured remittance reference of at most 35 characters) or `text` (unstructured remittance, at most
//! 140 characters), never both, and `information` (beneficiary to originator,
//! at most 70 characters). The amount is always written with two decimals
//! (`EUR1.00`), whether given as `1`, `1.0` or `1.00`. A `reference` that starts with `RF` must be a valid
//! ISO 11649 creditor reference (two check digits, mod 97; written without
//! the printed spaces, so at most 25 characters); any other `reference` is
//! taken as a structured reference of another scheme and is not checked
//! beyond its 35 characters. The whole payload has at most 331 bytes and the
//! code must use error correction level M ([`Variant::EpcQr`](crate::Variant)).

use super::iban::{amount, creditor_reference, iban};
use super::{Fields, invalid, max_chars, text};
use crate::Result;

/// Largest payload of the standard in bytes.
pub const MAX_BYTES: usize = 331;

fn bic(value: &str) -> Result<()> {
    let b = value.as_bytes();
    let ok = matches!(b.len(), 8 | 11)
        && b[..6].iter().all(u8::is_ascii_uppercase)
        && b[6..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    if ok {
        Ok(())
    } else {
        invalid(format!(
            "`bic` must be 8 or 11 upper-case letters and digits (4 letters of bank, 2 of \
             country, 2 of place, 3 of branch), got `{value}`"
        ))
    }
}

pub(super) fn build(f: &Fields) -> Result<String> {
    f.check(
        "epc",
        &[
            "name",
            "iban",
            "bic",
            "amount",
            "purpose",
            "reference",
            "text",
            "information",
        ],
        &[],
    )?;
    let one_line = |key: &str, max: usize| -> Result<Option<&str>> {
        f.get(key)
            .map(|v| max_chars(key, text(key, v, false)?, max))
            .transpose()
    };
    let name = one_line("name", 70)?
        .ok_or_else(|| crate::Error::InvalidData("`name` (the beneficiary) is required".into()))?;
    let account = iban("iban", f.require("iban")?)?;
    let bic_text = f.get("bic");
    if let Some(b) = bic_text {
        bic(b)?;
    }
    let amount_text = match f.get("amount") {
        None => String::new(),
        Some(a) => {
            let (units, cents) = amount("amount", a, 9, false)?;
            if units == 0 && cents == 0 {
                return invalid("`amount` must be at least 0.01");
            }
            format!("EUR{units}.{cents:02}")
        }
    };
    let purpose = match f.get("purpose") {
        None => "",
        Some(p) if p.len() == 4 && p.bytes().all(|b| b.is_ascii_uppercase()) => p,
        Some(p) => {
            return invalid(format!(
                "`purpose` must be four upper-case letters, got `{p}`"
            ));
        }
    };
    let reference = match f.get("reference") {
        None => String::new(),
        Some(r) => {
            let r = text("reference", r, false)?;
            if r.starts_with("RF") {
                creditor_reference("reference", r)?
            } else {
                max_chars("reference", r, 35)?.to_owned()
            }
        }
    };
    let remittance = one_line("text", 140)?.unwrap_or("");
    if !reference.is_empty() && !remittance.is_empty() {
        return invalid("give a structured `reference` or an unstructured `text`, not both");
    }
    let information = one_line("information", 70)?.unwrap_or("");
    let mut lines = vec![
        "BCD",
        "002",
        "1",
        "SCT",
        bic_text.unwrap_or(""),
        name,
        &account,
        &amount_text,
        purpose,
        &reference,
        remittance,
        information,
    ];
    while lines.len() > 7 && lines.last() == Some(&"") {
        lines.pop();
    }
    let out = lines.join("\n");
    if out.len() > MAX_BYTES {
        return invalid(format!(
            "the payload has {} bytes, the EPC standard allows {MAX_BYTES}",
            out.len()
        ));
    }
    Ok(out)
}
