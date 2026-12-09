//! A place: `geo:latitude,longitude[,altitude]` (RFC 5870), with the optional
//! `?q=label`.
//!
//! `q` is not part of RFC 5870 (which knows only the `crs` and `u` parameters);
//! it is the vendor extension of Google Maps and Apple Maps that makes the map
//! app show a label at the point. Readers that follow the RFC strictly ignore
//! it, so leave `query` out for the plainest URI.

use super::{Fields, invalid, percent, text};
use crate::Result;
use std::fmt::Write as _;

/// A plain decimal number (`-12.5`, no exponent, no sign plus).
fn decimal(key: &str, value: &str) -> Result<f64> {
    let body = value.strip_prefix('-').unwrap_or(value);
    let (int, frac) = body.split_once('.').unwrap_or((body, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if int.is_empty() || !digits(int) || !digits(frac) || (value.contains('.') && frac.is_empty()) {
        return invalid(format!(
            "`{key}` must be a plain decimal number such as 47.3769, got `{value}`"
        ));
    }
    value
        .parse()
        .or_else(|_| invalid(format!("`{key}` is not a number: `{value}`")))
}

pub(super) fn build(f: &Fields) -> Result<String> {
    f.check("geo", &["latitude", "longitude", "altitude", "query"], &[])?;
    let lat = f.require("latitude")?;
    let lon = f.require("longitude")?;
    if !(-90.0..=90.0).contains(&decimal("latitude", lat)?) {
        return invalid(format!("`latitude` must be between -90 and 90, got {lat}"));
    }
    if !(-180.0..=180.0).contains(&decimal("longitude", lon)?) {
        return invalid(format!(
            "`longitude` must be between -180 and 180, got {lon}"
        ));
    }
    let mut out = format!("geo:{lat},{lon}");
    if let Some(alt) = f.get("altitude") {
        decimal("altitude", alt)?;
        let _ = write!(out, ",{alt}");
    }
    if let Some(q) = f.get("query") {
        let _ = write!(out, "?q={}", percent(text("query", q, false)?, ""));
    }
    Ok(out)
}
