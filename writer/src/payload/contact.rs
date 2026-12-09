//! Contacts as vCard 3.0 and MECARD.
//!
//! Fields (both formats): `first_name`, `middle_name`, `last_name`, `prefix`,
//! `suffix`, `full_name` (the vCard `FN`; derived from the name parts or the
//! organization when absent), `nickname`, `organization`, `title`, `phone`,
//! `email`, `url` (each may repeat), `street`, `city`, `region`,
//! `postal_code`, `country`, `note`, `birthday` (`YYYY-MM-DD`).
//!
//! vCard only: `phone_type`, `email_type` (parallel to `phone` and `email`,
//! empty for none) and `address_type`, each a comma-separated list of
//! standard type names.
//!
//! MECARD only: `last_name` is the first part of `N` and `middle_name`,
//! `prefix`, `suffix` and `full_name` are not part of the format.

use super::{Fields, backslash, date, email, ical_text, invalid, invalid_option, text};
use crate::Result;
use std::fmt::Write as _;

const ALLOWED: &[&str] = &[
    "first_name",
    "middle_name",
    "last_name",
    "prefix",
    "suffix",
    "full_name",
    "nickname",
    "organization",
    "title",
    "phone",
    "phone_type",
    "email",
    "email_type",
    "url",
    "street",
    "city",
    "region",
    "postal_code",
    "country",
    "address_type",
    "note",
    "birthday",
];

/// The keys that may repeat.
const REPEATABLE: &[&str] = &["phone", "phone_type", "email", "email_type", "url"];

const PHONE_TYPES: &[&str] = &[
    "HOME", "WORK", "CELL", "FAX", "VOICE", "PAGER", "MSG", "VIDEO", "CAR", "ISDN", "MODEM", "BBS",
    "PCS", "PREF",
];
const EMAIL_TYPES: &[&str] = &["INTERNET", "HOME", "WORK", "PREF", "X400"];
const ADDRESS_TYPES: &[&str] = &["DOM", "INTL", "POSTAL", "PARCEL", "HOME", "WORK", "PREF"];

fn phone(value: &str) -> Result<()> {
    let ok = value.bytes().any(|b| b.is_ascii_digit())
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || b"+-.()/*# ".contains(&b));
    if ok {
        Ok(())
    } else {
        invalid(format!(
            "`phone` must be digits with + - . ( ) / * # or spaces, got `{value}`"
        ))
    }
}

/// `TYPE=A,B` for a comma-separated list of names from `allowed`, or nothing.
fn types(key: &str, value: &str, allowed: &[&str]) -> Result<String> {
    if value.is_empty() {
        return Ok(String::new());
    }
    let names: Vec<String> = value
        .split(',')
        .map(|n| n.trim().to_ascii_uppercase())
        .collect();
    for n in &names {
        if !allowed.contains(&n.as_str()) {
            return invalid_option(format!(
                "`{key}` has the unknown type `{n}` (one of {})",
                allowed.join(", ").to_ascii_lowercase()
            ));
        }
    }
    Ok(format!(";TYPE={}", names.join(",")))
}

/// Parallel `key` / `key_type` lists.
fn typed<'a>(f: &'a Fields, key: &str) -> Result<Vec<(&'a str, &'a str)>> {
    let values = f.all(key);
    let kinds = f.all(&format!("{key}_type"));
    if !kinds.is_empty() && kinds.len() != values.len() {
        return invalid(format!(
            "`{key}_type` needs one value (possibly empty) for each `{key}`: \
             {} types for {} values",
            kinds.len(),
            values.len()
        ));
    }
    let mut out = Vec::new();
    for (i, v) in values.into_iter().enumerate() {
        if v.is_empty() {
            return invalid(format!("`{key}` is empty"));
        }
        out.push((v, kinds.get(i).copied().unwrap_or("")));
    }
    Ok(out)
}

fn single<'a>(f: &'a Fields, key: &str, multiline: bool) -> Result<Option<&'a str>> {
    f.get(key).map(|v| text(key, v, multiline)).transpose()
}

fn url_value(v: &str) -> Result<&str> {
    if v.chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return invalid(format!(
            "`url` has a space, control character or backslash: `{v}`"
        ));
    }
    Ok(v)
}

fn has_address(f: &Fields) -> bool {
    ["street", "city", "region", "postal_code", "country"]
        .iter()
        .any(|k| f.get(k).is_some())
}

/// vCard 3.0 (RFC 2426), lines ending CRLF; text values escape `\ ; ,` and
/// line breaks (CRLF, LF and a lone CR all become `\n`). Lines are not folded
/// at 75 octets as RFC 2426 asks: QR readers take long lines, a strict
/// importer might not.
pub(super) fn vcard(f: &Fields) -> Result<String> {
    f.check("vcard", ALLOWED, REPEATABLE)?;
    let esc = ical_text;
    let get = |k: &str| single(f, k, false);
    let (first, middle, last) = (get("first_name")?, get("middle_name")?, get("last_name")?);
    let (prefix, suffix) = (get("prefix")?, get("suffix")?);
    let org = get("organization")?;
    let derived = [prefix, first, middle, last, suffix]
        .iter()
        .flatten()
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let full = match (get("full_name")?, derived.is_empty()) {
        (Some(n), _) => n.to_owned(),
        (None, false) => derived,
        (None, true) => match org {
            Some(o) => o.to_owned(),
            None => {
                return invalid(
                    "a contact needs a name (`first_name`, `last_name`, `full_name`) or an \
                     `organization`",
                );
            }
        },
    };
    let mut lines = vec!["BEGIN:VCARD".to_owned(), "VERSION:3.0".to_owned()];
    let parts = [last, first, middle, prefix, suffix];
    lines.push(format!(
        "N:{}",
        parts
            .iter()
            .map(|p| esc(p.unwrap_or("")))
            .collect::<Vec<_>>()
            .join(";")
    ));
    lines.push(format!("FN:{}", esc(&full)));
    if let Some(v) = get("nickname")? {
        lines.push(format!("NICKNAME:{}", esc(v)));
    }
    if let Some(v) = org {
        lines.push(format!("ORG:{}", esc(v)));
    }
    if let Some(v) = get("title")? {
        lines.push(format!("TITLE:{}", esc(v)));
    }
    for (number, kind) in typed(f, "phone")? {
        phone(text("phone", number, false)?)?;
        lines.push(format!(
            "TEL{}:{}",
            types("phone_type", kind, PHONE_TYPES)?,
            esc(number)
        ));
    }
    for (address, kind) in typed(f, "email")? {
        email("email", address)?;
        lines.push(format!(
            "EMAIL{}:{address}",
            types("email_type", kind, EMAIL_TYPES)?
        ));
    }
    for v in f.list("url") {
        lines.push(format!("URL:{}", url_value(v)?));
    }
    if has_address(f) {
        let part = |k: &str| -> Result<String> { Ok(esc(get(k)?.unwrap_or(""))) };
        lines.push(format!(
            "ADR{}:;;{};{};{};{};{}",
            types(
                "address_type",
                f.get("address_type").unwrap_or(""),
                ADDRESS_TYPES
            )?,
            part("street")?,
            part("city")?,
            part("region")?,
            part("postal_code")?,
            part("country")?
        ));
    } else if f.get("address_type").is_some() {
        return invalid("`address_type` is set without an address");
    }
    if let Some(d) = f.get("birthday") {
        let (y, m, day) = date("birthday", d)?;
        lines.push(format!("BDAY:{y:04}-{m:02}-{day:02}"));
    }
    if let Some(v) = single(f, "note", true)? {
        lines.push(format!("NOTE:{}", esc(v)));
    }
    lines.push("END:VCARD".to_owned());
    Ok(lines.join("\r\n"))
}

/// MECARD: `MECARD:N:Last,First;TEL:..;EMAIL:..;;` with `\ ; , : "` escaped.
pub(super) fn mecard(f: &Fields) -> Result<String> {
    f.check("mecard", ALLOWED, REPEATABLE)?;
    for k in ["middle_name", "prefix", "suffix", "full_name"] {
        if f.get(k).is_some() {
            return invalid_option(format!("MECARD has no `{k}`; use vcard"));
        }
    }
    for k in ["phone_type", "email_type", "address_type"] {
        if f.get(k).is_some() {
            return invalid_option(format!("MECARD has no `{k}`; use vcard"));
        }
    }
    let esc = |v: &str| backslash(v, &[';', ',', ':', '"']);
    let get = |k: &str| single(f, k, false);
    let (first, last) = (get("first_name")?, get("last_name")?);
    let name = match (last, first) {
        (Some(l), Some(fi)) => format!("{},{}", esc(l), esc(fi)),
        (Some(l), None) => esc(l),
        (None, Some(_)) => {
            return invalid("MECARD needs `last_name` with `first_name` (N is Last,First)");
        }
        (None, None) => return invalid("MECARD needs a `last_name`"),
    };
    let mut out = format!("MECARD:N:{name};");
    let field = |out: &mut String, key: &str, value: &str| {
        let _ = write!(out, "{key}:{};", esc(value));
    };
    if let Some(v) = get("nickname")? {
        field(&mut out, "NICKNAME", v);
    }
    if let Some(v) = get("organization")? {
        field(&mut out, "ORG", v);
    }
    if let Some(v) = get("title")? {
        field(&mut out, "TITLE", v);
    }
    for v in f.list("phone") {
        phone(text("phone", v, false)?)?;
        field(&mut out, "TEL", v);
    }
    for v in f.list("email") {
        email("email", v)?;
        field(&mut out, "EMAIL", v);
    }
    for v in f.list("url") {
        field(&mut out, "URL", url_value(v)?);
    }
    if has_address(f) {
        let part = |k: &str| -> Result<String> { Ok(esc(get(k)?.unwrap_or(""))) };
        // MECARD ADR (NTT Docomo) is `pobox,room,street,city,region,postcode,country`
        // separated by unescaped commas; the first two are left empty.
        let adr = format!(
            ",,{},{},{},{},{}",
            part("street")?,
            part("city")?,
            part("region")?,
            part("postal_code")?,
            part("country")?
        );
        let _ = write!(out, "ADR:{adr};");
    }
    if let Some(d) = f.get("birthday") {
        let (y, m, day) = date("birthday", d)?;
        field(&mut out, "BDAY", &format!("{y:04}{m:02}{day:02}"));
    }
    if let Some(v) = get("note")? {
        field(&mut out, "NOTE", v);
    }
    out.push(';');
    Ok(out)
}
