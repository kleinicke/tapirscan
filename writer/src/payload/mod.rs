//! Payload builders: the text of the standard QR formats.
//!
//! A QR Code carries text; what the text must look like for a phone to join a
//! Wi-Fi network, save a contact or pay a bill is defined by a dozen small
//! standards. [`build`] writes that text from named fields and checks them on
//! the way: a field the format cannot carry, a value out of range or a check
//! digit that does not hold is an error with a message, never a repaired
//! guess. The result is the data to give to [`crate::encode_str`] as a
//! [`Format::QrCode`](crate::Format::QrCode); the `SwissQR` and `EPCQR`
//! [variants](crate::Variant) additionally fix the level and size those two
//! standards demand.
//!
//! | `kind` | Text | Fields |
//! | --- | --- | --- |
//! | `url` | the address itself | `url` |
//! | `wifi` | `WIFI:T:..;S:..;P:..;H:..;;` | `ssid`, `password`, `security`, `hidden` |
//! | `vcard` | vCard 3.0 | see [`contact`] |
//! | `mecard` | `MECARD:` | see [`contact`] |
//! | `mailto` | RFC 6068 `mailto:` | `to`, `cc`, `bcc`, `subject`, `body` |
//! | `matmsg` | `MATMSG:` | `to`, `subject`, `body` |
//! | `tel` | RFC 3966 `tel:` | `number` |
//! | `sms` | `smsto:` or RFC 5724 `sms:` | `number`, `message`, `format` |
//! | `geo` | RFC 5870 `geo:` | `latitude`, `longitude`, `altitude`, `query` |
//! | `event` | iCalendar `VEVENT` | see [`event`] |
//! | `epc` | EPC069-12 Girocode | see [`epc`] |
//! | `swiss_qr` | Swiss QR-bill `SPC 0200` | see [`swiss`] |
//! | `upn_qr` | Slovenian UPN QR | see [`upn`] |
//!
//! Repeated fields (several phone numbers, several recipients) repeat the key.

use std::fmt::Write as _;

use crate::{Error, Result};

pub mod contact;
pub mod epc;
pub mod event;
mod geo;
mod iban;
mod message;
pub mod swiss;
pub mod upn;
mod url;
mod wifi;

pub use iban::{iban_valid, qr_reference_check_digit};

/// Every payload kind [`build`] knows.
pub const KINDS: &[&str] = &[
    "url", "wifi", "vcard", "mecard", "mailto", "matmsg", "tel", "sms", "geo", "event", "epc",
    "swiss_qr", "upn_qr",
];

/// Named text fields of one payload. Keys may repeat; an empty value counts as
/// absent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fields(Vec<(String, String)>);

impl Fields {
    /// No fields.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a field (repeat the key for a repeated field).
    pub fn push(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.0.push((key.into(), value.into()));
    }

    /// Every field in order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// The value of `key` when it is not empty. [`Fields::check`] has already
    /// rejected a repeated scalar key, so there is at most one.
    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty())
    }

    /// Every value of `key`, empty ones included, so that parallel lists
    /// (`phone`, `phone_type`) stay aligned.
    pub(crate) fn all(&self, key: &str) -> Vec<&str> {
        self.0
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    /// Every non-empty value of `key`.
    pub(crate) fn list(&self, key: &str) -> Vec<&str> {
        self.all(key)
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect()
    }

    /// The value of a mandatory field.
    pub(crate) fn require(&self, key: &str) -> Result<&str> {
        self.get(key)
            .ok_or_else(|| Error::InvalidData(format!("`{key}` is required")))
    }

    /// `true` or `false` (also `1` and `0`); absent is `false`. Any other value
    /// is [`Error::InvalidOption`], like every other value that is not one of
    /// a fixed set of names (`security`, `currency`, `format`, ...).
    pub(crate) fn flag(&self, key: &str) -> Result<bool> {
        match self.get(key) {
            None | Some("false" | "0") => Ok(false),
            Some("true" | "1") => Ok(true),
            Some(v) => Err(Error::InvalidOption(format!(
                "`{key}` must be true or false, got `{v}`"
            ))),
        }
    }

    /// Reject keys the payload does not take and every key given twice that
    /// is not one of `repeatable` (a second value of a single-valued field is
    /// an error, never silently the first or the last).
    pub(crate) fn check(&self, kind: &str, allowed: &[&str], repeatable: &[&str]) -> Result<()> {
        for (i, (k, _)) in self.0.iter().enumerate() {
            if !allowed.contains(&k.as_str()) {
                return Err(Error::InvalidOption(format!(
                    "{kind} does not take `{k}` (it takes {})",
                    allowed.join(", ")
                )));
            }
            if !repeatable.contains(&k.as_str()) && self.0[..i].iter().any(|(o, _)| o == k) {
                return Err(Error::InvalidData(format!(
                    "`{k}` is given more than once, but {kind} takes it only once"
                )));
            }
        }
        Ok(())
    }
}

/// Write the text of payload `kind` from `fields`.
///
/// # Errors
///
/// [`Error::InvalidOption`] for an unknown kind, a field the kind does not
/// take or a value that is not one of the allowed names;
/// [`Error::InvalidData`] for a missing field or a value the format cannot
/// carry.
pub fn build(kind: &str, fields: &Fields) -> Result<String> {
    match kind {
        "url" => url::build(fields),
        "wifi" => wifi::build(fields),
        "vcard" => contact::vcard(fields),
        "mecard" => contact::mecard(fields),
        "mailto" => message::mailto(fields),
        "matmsg" => message::matmsg(fields),
        "tel" => message::tel(fields),
        "sms" => message::sms(fields),
        "geo" => geo::build(fields),
        "event" => event::build(fields),
        "epc" => epc::build(fields),
        "swiss_qr" => swiss::build(fields),
        "upn_qr" => upn::build(fields),
        other => Err(Error::InvalidOption(format!(
            "unknown payload kind `{other}` (one of {})",
            KINDS.join(", ")
        ))),
    }
}

pub(crate) fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::InvalidData(message.into()))
}

pub(crate) fn invalid_option<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::InvalidOption(message.into()))
}

/// Reject control characters (line breaks too, unless `multiline`) in a
/// value, which no format here can carry unescaped.
pub(crate) fn text<'a>(key: &str, value: &'a str, multiline: bool) -> Result<&'a str> {
    for c in value.chars() {
        let line_break = matches!(c, '\n' | '\r');
        if c.is_control() && !(multiline && line_break) {
            return invalid(format!(
                "`{key}` has a control character (U+{:04X}){}",
                u32::from(c),
                if line_break {
                    "; it must be a single line"
                } else {
                    ""
                }
            ));
        }
    }
    Ok(value)
}

/// `value` with CRLF, LF and a lone CR all written as one LF.
pub(crate) fn unix_newlines(value: &str) -> String {
    value.replace("\r\n", "\n").replace('\r', "\n")
}

/// Text of a vCard or iCalendar property: backslash, semicolon and comma
/// escaped and every line break (CRLF, LF or a lone CR) written as `\n`, so
/// that a value never ends the property line.
pub(crate) fn ical_text(value: &str) -> String {
    backslash(&unix_newlines(value), &[';', ',']).replace('\n', "\\n")
}

/// `value` with each of `special` and the backslash preceded by a backslash.
pub(crate) fn backslash(value: &str, special: &[char]) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if c == '\\' || special.contains(&c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Percent-encode every byte of `value` but the RFC 3986 unreserved
/// characters and those in `keep`; line breaks (CRLF, LF or a lone CR) become `%0D%0A` (RFC 6068).
pub(crate) fn percent(value: &str, keep: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut bytes = value.bytes().peekable();
    while let Some(b) = bytes.next() {
        match b {
            b'\r' => {
                bytes.next_if_eq(&b'\n');
                out.push_str("%0D%0A");
            }
            b'\n' => out.push_str("%0D%0A"),
            _ if b.is_ascii_alphanumeric()
                || b"-._~".contains(&b)
                || keep.as_bytes().contains(&b) =>
            {
                out.push(char::from(b));
            }
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

/// A plain email address: `local@domain`, ASCII, no spaces. Not a full RFC
/// 5322 parser; it rejects what no mail client would take.
pub(crate) fn email(key: &str, address: &str) -> Result<()> {
    let ok = address.split_once('@').is_some_and(|(local, domain)| {
        let labels = domain.split('.');
        !local.is_empty()
            && local.len() <= 64
            && local
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~.".contains(&b))
            && !local.starts_with('.')
            && !local.ends_with('.')
            && !local.contains("..")
            && domain.len() <= 255
            && labels.clone().count() >= 2
            && labels.into_iter().all(|l| {
                !l.is_empty()
                    && !l.starts_with('-')
                    && !l.ends_with('-')
                    && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
    });
    if ok {
        Ok(())
    } else {
        invalid(format!("`{key}` is not an email address: `{address}`"))
    }
}

/// A calendar date `YYYY-MM-DD` (or `YYYYMMDD`) as year, month, day.
pub(crate) fn date(key: &str, value: &str) -> Result<(u32, u32, u32)> {
    let digits: String = value.chars().filter(|&c| c != '-').collect();
    let extended = value.len() == 10 && value.as_bytes()[4] == b'-' && value.as_bytes()[7] == b'-';
    let shape = (value.len() == 8 && digits == value) || extended;
    let parse = |s: &str| s.parse::<u32>().ok();
    let parts = (
        digits.get(0..4).and_then(parse),
        digits.get(4..6).and_then(parse),
        digits.get(6..8).and_then(parse),
    );
    if let (true, true, (Some(y), Some(m), Some(d))) = (
        shape,
        digits.len() == 8 && digits.bytes().all(|b| b.is_ascii_digit()),
        parts,
    ) {
        let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
        let days = match m {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 => 28 + u32::from(leap),
            _ => 0,
        };
        if (1..=days).contains(&d) && y >= 1 {
            return Ok((y, m, d));
        }
    }
    invalid(format!(
        "`{key}` is not a calendar date (YYYY-MM-DD): `{value}`"
    ))
}

/// `value` as an error when it starts or ends with a space (the Swiss QR-bill
/// and UPN QR text fields forbid both).
pub(crate) fn no_edge_spaces<'a>(key: &str, value: &'a str) -> Result<&'a str> {
    if value != value.trim() {
        return invalid(format!("`{key}` starts or ends with a space"));
    }
    Ok(value)
}

/// Number of characters of `value`, which the length limits of the payment
/// standards count (not bytes).
pub(crate) fn chars(value: &str) -> usize {
    value.chars().count()
}

/// `value` as an error unless it has at most `max` characters.
pub(crate) fn max_chars<'a>(key: &str, value: &'a str, max: usize) -> Result<&'a str> {
    let n = chars(value);
    if n > max {
        return invalid(format!("`{key}` has {n} characters, at most {max} allowed"));
    }
    Ok(value)
}

#[cfg(test)]
mod tests;
