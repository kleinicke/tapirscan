//! Email, phone call and text message.

use super::{Fields, backslash, email, invalid, invalid_option, percent, text, unix_newlines};
use crate::Result;
use std::fmt::Write as _;

/// `mailto:to1,to2?cc=..&bcc=..&subject=..&body=..` (RFC 6068). Line breaks in
/// the body are written as `%0D%0A`.
pub(super) fn mailto(f: &Fields) -> Result<String> {
    f.check(
        "mailto",
        &["to", "cc", "bcc", "subject", "body"],
        &["to", "cc", "bcc"],
    )?;
    let to = f.list("to");
    if to.is_empty() {
        return invalid("`to` is required");
    }
    let addresses = |key: &str| -> Result<Vec<String>> {
        f.list(key)
            .into_iter()
            .map(|a| email(key, a).map(|()| percent(a, "@+!$'*")))
            .collect()
    };
    let mut query = Vec::new();
    for key in ["cc", "bcc"] {
        let list = addresses(key)?;
        if !list.is_empty() {
            query.push(format!("{key}={}", list.join(",")));
        }
    }
    for key in ["subject", "body"] {
        if let Some(v) = f.get(key) {
            query.push(format!(
                "{key}={}",
                percent(text(key, v, key == "body")?, "")
            ));
        }
    }
    let mut out = format!("mailto:{}", addresses("to")?.join(","));
    if !query.is_empty() {
        out.push('?');
        out.push_str(&query.join("&"));
    }
    Ok(out)
}

/// `MATMSG:TO:a@b.c;SUB:subject;BODY:text;;`: one recipient, no copies. Line
/// breaks of the body are written as a single LF.
pub(super) fn matmsg(f: &Fields) -> Result<String> {
    f.check("matmsg", &["to", "subject", "body"], &["to"])?;
    let to = f.list("to");
    if to.len() != 1 {
        return invalid("MATMSG has exactly one recipient `to`; use mailto for several");
    }
    email("to", to[0])?;
    let esc = |key: &str, v: &str| -> Result<String> {
        Ok(backslash(
            &unix_newlines(text(key, v, key == "body")?),
            &[';', ':', ',', '"'],
        ))
    };
    let mut out = format!("MATMSG:TO:{};", esc("to", to[0])?);
    if let Some(s) = f.get("subject") {
        let _ = write!(out, "SUB:{};", esc("subject", s)?);
    }
    if let Some(b) = f.get("body") {
        let _ = write!(out, "BODY:{};", esc("body", b)?);
    }
    out.push(';');
    Ok(out)
}

/// A phone number: an optional `+`, digits and the visual separators `-`,
/// `.`, `(` and `)` of RFC 3966, `*` and `#` for service codes.
fn number(key: &str, value: &str) -> Result<()> {
    let body = value.strip_prefix('+').unwrap_or(value);
    let ok = body.bytes().any(|b| b.is_ascii_digit())
        && body
            .bytes()
            .all(|b| b.is_ascii_digit() || b"-.()*#".contains(&b));
    if ok {
        Ok(())
    } else {
        invalid(format!(
            "`{key}` must be digits with an optional leading + (and - . ( ) separators, \
             no spaces), got `{value}`"
        ))
    }
}

/// `number` as it goes into a `tel:` or `sms:` URI: RFC 3966 and RFC 3986 do
/// not allow a raw `#` there (it starts the fragment), so it is written `%23`.
/// `*` stays as it is.
fn uri_number(number: &str) -> String {
    number.replace('#', "%23")
}

pub(super) fn tel(f: &Fields) -> Result<String> {
    f.check("tel", &["number"], &[])?;
    let n = f.require("number")?;
    number("number", n)?;
    Ok(format!("tel:{}", uri_number(n)))
}

/// `smsto:number:message` (default) or `sms:number1,number2?body=message`
/// (RFC 5724).
pub(super) fn sms(f: &Fields) -> Result<String> {
    f.check("sms", &["number", "message", "format"], &["number"])?;
    let numbers = f.list("number");
    if numbers.is_empty() {
        return invalid("`number` is required");
    }
    for n in &numbers {
        number("number", n)?;
    }
    let message = f
        .get("message")
        .map(|m| text("message", m, true))
        .transpose()?;
    match f.get("format").unwrap_or("smsto") {
        "smsto" => {
            if numbers.len() != 1 {
                return invalid("smsto takes one `number`; use format `sms` for several");
            }
            Ok(format!(
                "smsto:{}:{}",
                numbers[0],
                unix_newlines(message.unwrap_or(""))
            ))
        }
        "sms" => {
            let numbers: Vec<String> = numbers.iter().map(|n| uri_number(n)).collect();
            let mut out = format!("sms:{}", numbers.join(","));
            if let Some(m) = message {
                let _ = write!(out, "?body={}", percent(m, ""));
            }
            Ok(out)
        }
        other => invalid_option(format!("`format` must be smsto or sms, got `{other}`")),
    }
}
