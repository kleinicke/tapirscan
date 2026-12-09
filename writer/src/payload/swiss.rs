//! Swiss QR-bill (SIX Swiss Implementation Guidelines for the QR-bill,
//! version 2.4, data version `SPC 0200`, coding type 1).
//!
//! Fields:
//!
//! - `iban`: a Swiss or Liechtenstein IBAN of 21 characters (checked). With
//!   reference type `QRR` it must be a QR-IBAN (institution identifier 30000
//!   to 31999), with `SCOR` or `NON` a regular IBAN.
//! - `creditor_*` (mandatory) and `debtor_*` (optional, all or none):
//!   `_name` (70), `_street` (70), `_building_number` (16), `_postal_code`
//!   (16, mandatory), `_town` (35, mandatory) and `_country` (a two-letter
//!   code, mandatory) for address type `S`, the default. Type `K` (combined
//!   address lines `_line1`, street and number, 70, and `_line2`, postal code
//!   and town, 70, mandatory) is the older form: guidelines version 2.4
//!   (revision history, chapter 4.2.2) removed the combined address fields, so
//!   a bank may reject a bill that carries it. It is still accepted here to
//!   reproduce existing bills; write new ones with type `S`. The type is
//!   `creditor_address_type` and `debtor_address_type`.
//! - `amount`: 0.00 to 999999999.99 with at most two decimals, written with
//!   exactly two and without leading zeros (`7.50`, not `007.5`; guidelines
//!   chapter 4.2.2); absent when the payer chooses it. The guidelines allow
//!   0.01 to 999999999.99; `0.00` is only for the "DO NOT USE FOR PAYMENT"
//!   notice (chapter 4.4: amount `0.00` and the additional information
//!   `DO NOT USE FOR PAYMENT` or its German, French, Italian or Romansh
//!   wording), which this builder does not check. `currency`: `CHF` or `EUR`;
//!   a QR-IBAN and the QR reference are for `CHF` only (chapter 2.10).
//! - `reference_type`: `QRR` (27 digits, the last a recursive modulo 10 check
//!   digit), `SCOR` (ISO 11649 `RF` creditor reference) or `NON`; derived from
//!   `reference` when absent. `reference` without spaces or with the printed
//!   groups.
//! - `message` (unstructured) and `billing_information` (starts with `//`)
//!   have at most 140 characters together; `alternative_scheme` (at most two,
//!   100 characters each).
//!
//! Text is limited to the character set of guidelines chapter 4.1.1: Basic
//! Latin (U+0020-007E), Latin-1 Supplement (U+00A0-00FF), Latin Extended-A
//! (U+0100-017F), the Romanian comma letters U+0218-021B and the euro sign
//! U+20AC. Anything else (Cyrillic, CJK, typographic quotes) is an error, as
//! are control characters and a leading or trailing space. The payload has at
//! most 997 characters, and as UTF-8 at most 997 bytes: the capacity of
//! version 25 at level M, which a payload with many accented letters (two
//! bytes each) can exceed first. The code must use level M and fit version 25
//! ([`Variant::SwissQr`](crate::Variant)).

use super::iban::{amount, creditor_reference, iban, qr_reference_check_digit};
use super::{Fields, chars, invalid, invalid_option, max_chars, no_edge_spaces, text};
use crate::{Error, Result};

/// Largest payload of the standard in characters.
pub const MAX_CHARS: usize = 997;

const KEYS: &[&str] = &[
    "iban",
    "amount",
    "currency",
    "reference_type",
    "reference",
    "message",
    "billing_information",
    "alternative_scheme",
    "creditor_name",
    "creditor_street",
    "creditor_building_number",
    "creditor_postal_code",
    "creditor_town",
    "creditor_country",
    "creditor_line1",
    "creditor_line2",
    "creditor_address_type",
    "debtor_name",
    "debtor_street",
    "debtor_building_number",
    "debtor_postal_code",
    "debtor_town",
    "debtor_country",
    "debtor_line1",
    "debtor_line2",
    "debtor_address_type",
];

/// Whether the character set of guidelines chapter 4.1.1 contains `c`.
fn allowed(c: char) -> bool {
    matches!(
        u32::from(c),
        0x20..=0x7E | 0xA0..=0xFF | 0x100..=0x17F | 0x218..=0x21B | 0x20AC
    )
}

fn field<'a>(f: &'a Fields, key: &str, max: usize) -> Result<&'a str> {
    let Some(v) = f.get(key) else { return Ok("") };
    value(key, v, max)
}

/// `v` as a text field of at most `max` characters of the Swiss character set.
fn value<'a>(key: &str, v: &'a str, max: usize) -> Result<&'a str> {
    text(key, v, false)?;
    if let Some(c) = v.chars().find(|&c| !allowed(c)) {
        return invalid(format!(
            "`{key}` has the character {c:?} (U+{:04X}), which the Swiss QR Code character \
             set does not contain",
            u32::from(c)
        ));
    }
    no_edge_spaces(key, v)?;
    max_chars(key, v, max)
}

/// The seven lines of an address; `None` when no field of it is given and it
/// is optional.
fn party(f: &Fields, who: &str, required: bool) -> Result<Option<[String; 7]>> {
    let key = |part: &str| format!("{who}_{part}");
    let parts = [
        "name",
        "street",
        "building_number",
        "postal_code",
        "town",
        "country",
        "line1",
        "line2",
        "address_type",
    ];
    if !required && parts.iter().all(|p| f.get(&key(p)).is_none()) {
        return Ok(None);
    }
    let kind = match f.get(&key("address_type")) {
        None | Some("S") => "S",
        Some("K") => "K",
        Some(other) => {
            return invalid_option(format!(
                "`{who}_address_type` must be S or K, got `{other}`"
            ));
        }
    };
    let take = |part: &str, max: usize| field(f, &key(part), max);
    let need = |part: &str, max: usize| -> Result<String> {
        let v = take(part, max)?;
        if v.is_empty() {
            return invalid(format!("`{who}_{part}` is required"));
        }
        Ok(v.to_owned())
    };
    let country = need("country", 2)?;
    if country.len() != 2 || !country.bytes().all(|b| b.is_ascii_uppercase()) {
        return invalid(format!(
            "`{who}_country` must be a two-letter upper-case country code, got `{country}`"
        ));
    }
    let name = need("name", 70)?;
    let lines = if kind == "S" {
        for p in ["line1", "line2"] {
            if f.get(&key(p)).is_some() {
                return invalid(format!("`{who}_{p}` belongs to address type K, not S"));
            }
        }
        [
            "S".to_owned(),
            name,
            take("street", 70)?.to_owned(),
            take("building_number", 16)?.to_owned(),
            need("postal_code", 16)?,
            need("town", 35)?,
            country,
        ]
    } else {
        for p in ["street", "building_number", "postal_code", "town"] {
            if f.get(&key(p)).is_some() {
                return invalid(format!("`{who}_{p}` belongs to address type S, not K"));
            }
        }
        [
            "K".to_owned(),
            name,
            take("line1", 70)?.to_owned(),
            need("line2", 70)?,
            String::new(),
            String::new(),
            country,
        ]
    };
    Ok(Some(lines))
}

fn is_qr_iban(iban: &str) -> bool {
    iban.get(4..9)
        .and_then(|iid| iid.parse::<u32>().ok())
        .is_some_and(|iid| (30000..=31999).contains(&iid))
}

#[allow(clippy::too_many_lines)] // one linear pass over the format's fields; splitting hides the order
pub(super) fn build(f: &Fields) -> Result<String> {
    f.check("swiss_qr", KEYS, &["alternative_scheme"])?;

    let account = iban("iban", f.require("iban")?)?;
    if account.len() != 21 || !(account.starts_with("CH") || account.starts_with("LI")) {
        return invalid(format!(
            "`iban` must be a Swiss or Liechtenstein IBAN of 21 characters, got `{account}`"
        ));
    }
    let creditor = party(f, "creditor", true)?.expect("required");
    let debtor = party(f, "debtor", false)?;
    let amount_text = match f.get("amount") {
        None => String::new(),
        Some(a) => {
            let (units, cents) = amount("amount", a, 9, true)?;
            format!("{units}.{cents:02}")
        }
    };
    let currency = match f.get("currency") {
        Some(c @ ("CHF" | "EUR")) => c,
        Some(other) => {
            return invalid_option(format!("`currency` must be CHF or EUR, got `{other}`"));
        }
        None => return invalid("`currency` (CHF or EUR) is required"),
    };
    if is_qr_iban(&account) && currency != "CHF" {
        return invalid(format!(
            "a QR-IBAN (and the QR reference) can only be used with `currency` CHF, got `{currency}`"
        ));
    }

    let reference: String = f
        .get("reference")
        .map(|r| r.chars().filter(|&c| c != ' ').collect())
        .unwrap_or_default();
    let reference_type = match (f.get("reference_type"), reference.is_empty()) {
        (Some(t @ ("QRR" | "SCOR" | "NON")), _) => t,
        (Some(other), _) => {
            return invalid_option(format!(
                "`reference_type` must be QRR, SCOR or NON, got `{other}`"
            ));
        }
        (None, true) => "NON",
        (None, false) if reference.starts_with("RF") => "SCOR",
        (None, false)
            if reference
                .get(..2)
                .is_some_and(|p| p.eq_ignore_ascii_case("RF")) =>
        {
            return invalid(format!(
                "a creditor reference starts with RF in upper case, got `{reference}`"
            ));
        }
        (None, false) if reference.len() == 27 => "QRR",
        (None, false) => {
            return invalid(format!(
                "cannot tell the type of reference `{reference}`: give `reference_type`"
            ));
        }
    };
    let qr_iban = is_qr_iban(&account);
    match reference_type {
        "QRR" => {
            if !qr_iban {
                return invalid(
                    "reference type QRR needs a QR-IBAN (institution identifier 30000-31999), \
                     `iban` is a regular IBAN",
                );
            }
            let body = reference.get(..26).unwrap_or("");
            if reference.len() != 27 || !reference.bytes().all(|b| b.is_ascii_digit()) {
                return invalid(format!(
                    "a QRR `reference` has 27 digits (spaces allowed), got `{reference}`"
                ));
            }
            let check = qr_reference_check_digit(body);
            if reference.as_bytes()[26] - b'0' != check {
                return invalid(format!(
                    "the check digit of the QRR `reference` is wrong: {body} is completed \
                     by {check}, not {}",
                    &reference[26..]
                ));
            }
        }
        "SCOR" => {
            if qr_iban {
                return invalid("reference type SCOR needs a regular IBAN, `iban` is a QR-IBAN");
            }
            creditor_reference("reference", &reference)?;
        }
        _ => {
            if qr_iban {
                return invalid(
                    "reference type NON needs a regular IBAN, `iban` is a QR-IBAN (use QRR)",
                );
            }
            if !reference.is_empty() {
                return invalid("`reference` is set but `reference_type` is NON");
            }
        }
    }

    let message = field(f, "message", 140)?;
    let billing = field(f, "billing_information", 140)?;
    if chars(message) + chars(billing) > 140 {
        return invalid(format!(
            "`message` and `billing_information` have {} characters together, at most 140 allowed",
            chars(message) + chars(billing)
        ));
    }
    if !billing.is_empty() && !billing.starts_with("//") {
        return invalid("`billing_information` must start with // and a two-character code");
    }
    let alternatives = f.list("alternative_scheme");
    if alternatives.len() > 2 {
        return invalid("at most two `alternative_scheme` values are allowed");
    }

    let mut lines: Vec<String> = ["SPC", "0200", "1", account.as_str()]
        .into_iter()
        .map(str::to_owned)
        .collect();
    lines.extend(creditor);
    lines.extend(std::iter::repeat_n(String::new(), 7));
    lines.push(amount_text);
    lines.push(currency.to_owned());
    lines.extend(debtor.unwrap_or_else(|| std::array::from_fn(|_| String::new())));
    lines.push(reference_type.to_owned());
    lines.push(reference);
    lines.push(message.to_owned());
    lines.push("EPD".to_owned());
    if !billing.is_empty() || !alternatives.is_empty() {
        lines.push(billing.to_owned());
    }
    for a in alternatives {
        lines.push(value("alternative_scheme", a, 100)?.to_owned());
    }
    let out = lines.join("\n");
    if chars(&out) > MAX_CHARS {
        return Err(Error::InvalidData(format!(
            "the payload has {} characters, the Swiss QR Code allows {MAX_CHARS}",
            chars(&out)
        )));
    }
    // UTF-8 is what the code carries (accented letters take two bytes), and
    // version 25 at level M holds 997 bytes.
    if out.len() > MAX_CHARS {
        return Err(Error::InvalidData(format!(
            "the payload has {} bytes as UTF-8 (accented letters take two), the largest \
             Swiss QR Code holds {MAX_CHARS}",
            out.len()
        )));
    }
    Ok(out)
}
