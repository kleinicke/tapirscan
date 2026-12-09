//! Wi-Fi network login: `WIFI:T:WPA;S:name;P:password;H:true;;`.
//!
//! A WPA password is 8 to 63 bytes of UTF-8 text (a passphrase; non-ASCII
//! letters count by their UTF-8 bytes) or 64 hexadecimal digits (a raw key); a
//! SAE (WPA3) password is 1 to 128 bytes of UTF-8. WEP takes 5 or 13 ASCII
//! characters or 10 or 26 hexadecimal digits. A name or passphrase made only
//! of hexadecimal digits (`12345678`) is written in double quotes
//! (`S:"12345678"`) so that phones do not read it as raw bytes; that quoting
//! follows the `ZXing` convention and has not been verified on real
//! Android or iOS devices.

use super::{Fields, backslash, invalid, invalid_option, text};
use crate::Result;
use std::fmt::Write as _;

const SPECIAL: &[char] = &[';', ',', ':', '"'];

/// `value` is only hexadecimal digits and has one of the `lengths`.
fn hex(value: &str, lengths: &[usize]) -> bool {
    lengths.contains(&value.len()) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn printable_ascii(value: &str) -> bool {
    value.bytes().all(|b| (0x20..=0x7E).contains(&b))
}

/// `value` escaped; one that is only hexadecimal digits is put in double
/// quotes (unless `bare`), because readers (Android, iOS, `zxing-cpp`) take an
/// unquoted all-hex `S:` or `P:` value as raw bytes, not as text. The
/// escapes inside the quotes are the usual ones.
fn quoted(value: &str, bare: bool) -> String {
    let escaped = backslash(value, SPECIAL);
    if !bare && !value.is_empty() && value.bytes().all(|b| b.is_ascii_hexdigit()) {
        format!("\"{escaped}\"")
    } else {
        escaped
    }
}

pub(super) fn build(f: &Fields) -> Result<String> {
    f.check("wifi", &["ssid", "password", "security", "hidden"], &[])?;
    let ssid = text("ssid", f.require("ssid")?, false)?;
    if ssid.len() > 32 {
        return invalid(format!(
            "`ssid` has {} bytes, at most 32 allowed",
            ssid.len()
        ));
    }
    let password = f
        .get("password")
        .map(|p| text("password", p, false))
        .transpose()?;
    let security = match f.get("security") {
        None if password.is_some() => "WPA",
        None => "nopass",
        Some(s @ ("WPA" | "WEP" | "nopass" | "SAE")) => s,
        Some(other) => {
            return invalid_option(format!(
                "`security` must be WPA, WEP, SAE or nopass, got `{other}`"
            ));
        }
    };
    match (security, password) {
        ("nopass", Some(_)) => return invalid("`password` is set but `security` is nopass"),
        ("nopass", None) => {}
        (_, None) => return invalid(format!("`security` {security} needs a `password`")),
        ("WEP", Some(p)) => {
            if !(matches!(p.len(), 5 | 13) && printable_ascii(p) || hex(p, &[10, 26])) {
                return invalid(
                    "a WEP `password` is 5 or 13 ASCII characters, or 10 or 26 hexadecimal digits",
                );
            }
        }
        ("SAE", Some(p)) => {
            if !(1..=128).contains(&p.len()) {
                return invalid(format!(
                    "a SAE `password` is 1 to 128 bytes of UTF-8, got {} bytes",
                    p.len()
                ));
            }
        }
        (_, Some(p)) => {
            if !((8..=63).contains(&p.len()) || hex(p, &[64])) {
                return invalid(format!(
                    "a WPA `password` is 8 to 63 bytes of UTF-8 or 64 hexadecimal digits, \
                     got {} bytes",
                    p.len()
                ));
            }
        }
    }
    let mut out = format!("WIFI:T:{security};S:{};", quoted(ssid, false));
    if let Some(p) = password {
        // A raw key (10 or 26 hex digits for WEP, 64 for WPA) stays bare; a passphrase
        // that merely looks like hex is quoted.
        let raw = hex(p, if security == "WEP" { &[10, 26] } else { &[64] });
        let _ = write!(out, "P:{};", quoted(p, raw));
    }
    if f.flag("hidden")? {
        out.push_str("H:true;");
    }
    out.push(';');
    Ok(out)
}
