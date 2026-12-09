//! A calendar event: `VEVENT` inside `VCALENDAR` (RFC 5545), lines ending CRLF.
//!
//! Fields: `summary` and `start` are required; `end` or `duration` (not both);
//! `location`, `description`, `organizer` (an email address), `url`, `uid`,
//! `timestamp` (the `DTSTAMP`; the standard requires it and `UID`, but a QR
//! Code is no calendar file and phones import it without; both are written only
//! when given).
//!
//! Dates are `YYYY-MM-DD` (an all-day event), `YYYY-MM-DDTHH:MM[:SS]Z` (UTC) or
//! `YYYY-MM-DDTHH:MM[:SS]` (floating local time), or the same without
//! hyphens and colons (`20261224T180000Z`). `start` and `end` must be the same
//! kind and `end` after `start`. `duration` is ISO 8601 such as `PT1H30M`,
//! `P1D` or `P2W`.

use super::{Fields, date, email, ical_text, invalid, text};
use crate::Result;

/// A parsed date or date-time: calendar fields and the kind.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct When {
    /// 0 for a date, 1 for floating, 2 for UTC.
    kind: u8,
    value: (u32, u32, u32, u32, u32, u32),
}

fn when(key: &str, v: &str) -> Result<(When, String)> {
    let bad = || {
        invalid(format!(
            "`{key}` must be YYYY-MM-DD, YYYY-MM-DDTHH:MM[:SS] or the same with a trailing Z, \
             got `{v}`"
        ))
    };
    let (day, time) = match v.split_once('T') {
        Some((d, t)) => (d, Some(t)),
        None => (v, None),
    };
    let (y, m, d) = date(key, day)?;
    let Some(time) = time else {
        return Ok((
            When {
                kind: 0,
                value: (y, m, d, 0, 0, 0),
            },
            format!("{y:04}{m:02}{d:02}"),
        ));
    };
    let (time, utc) = time.strip_suffix('Z').map_or((time, false), |t| (t, true));
    // Fixed width: HH:MM, HH:MM:SS, HHMM or HHMMSS, nothing else.
    let t = time.as_bytes();
    let pairs: &[usize] = match (t.len(), t.get(2)) {
        (4, _) => &[0, 2],
        (6, Some(b'0'..=b'9')) => &[0, 2, 4],
        (5, Some(b':')) => &[0, 3],
        (8, Some(b':')) if t[5] == b':' => &[0, 3, 6],
        _ => return bad(),
    };
    let mut parts = [0u32; 3];
    for (part, &at) in parts.iter_mut().zip(pairs) {
        let two = &t[at..at + 2];
        if !two.iter().all(u8::is_ascii_digit) {
            return bad();
        }
        *part = u32::from(two[0] - b'0') * 10 + u32::from(two[1] - b'0');
    }
    let [h, mi, s] = parts;
    if h > 23 || mi > 59 || s > 60 {
        return bad();
    }
    Ok((
        When {
            kind: 1 + u8::from(utc),
            value: (y, m, d, h, mi, s),
        },
        format!(
            "{y:04}{m:02}{d:02}T{h:02}{mi:02}{s:02}{}",
            if utc { "Z" } else { "" }
        ),
    ))
}

fn duration(v: &str) -> Result<()> {
    // P[nW] | P[nD][T[nH][nM][nS]]
    let bad = || {
        invalid(format!(
            "`duration` must be ISO 8601 such as PT1H30M, P1D or P2W, got `{v}`"
        ))
    };
    let Some(rest) = v.strip_prefix('P') else {
        return bad();
    };
    let units = |s: &str, allowed: &str| -> Option<usize> {
        let mut count = 0;
        let mut digits = 0;
        let mut last = 0;
        for c in s.chars() {
            if c.is_ascii_digit() {
                digits += 1;
            } else {
                let at = allowed.find(c)?;
                if digits == 0 || at < last {
                    return None;
                }
                (digits, last, count) = (0, at + 1, count + 1);
            }
        }
        (digits == 0 && count > 0).then_some(count)
    };
    let ok = if rest.ends_with('W') {
        units(rest, "W").is_some()
    } else {
        match rest.split_once('T') {
            Some((d, t)) => (d.is_empty() || units(d, "D").is_some()) && units(t, "HMS").is_some(),
            None => units(rest, "D").is_some(),
        }
    };
    if ok { Ok(()) } else { bad() }
}

pub(super) fn build(f: &Fields) -> Result<String> {
    f.check(
        "event",
        &[
            "summary",
            "start",
            "end",
            "duration",
            "location",
            "description",
            "organizer",
            "url",
            "uid",
            "timestamp",
        ],
        &[],
    )?;
    let esc = |key: &str, multiline: bool| -> Result<Option<String>> {
        f.get(key)
            .map(|v| Ok(ical_text(text(key, v, multiline)?)))
            .transpose()
    };
    let summary = esc("summary", false)?
        .ok_or_else(|| crate::Error::InvalidData("`summary` is required".into()))?;
    let (start, start_text) = when("start", f.require("start")?)?;
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_owned(),
        "VERSION:2.0".to_owned(),
        "PRODID:-//Tapirscan//QR payload//EN".to_owned(),
        "BEGIN:VEVENT".to_owned(),
    ];
    if let Some(uid) = esc("uid", false)? {
        lines.push(format!("UID:{uid}"));
    }
    if let Some(t) = f.get("timestamp") {
        let (w, s) = when("timestamp", t)?;
        if w.kind != 2 {
            return invalid("`timestamp` must be a UTC date-time ending in Z");
        }
        lines.push(format!("DTSTAMP:{s}"));
    }
    lines.push(format!("SUMMARY:{summary}"));
    let param = if start.kind == 0 { ";VALUE=DATE" } else { "" };
    lines.push(format!("DTSTART{param}:{start_text}"));
    match (f.get("end"), f.get("duration")) {
        (Some(_), Some(_)) => return invalid("give `end` or `duration`, not both"),
        (Some(e), None) => {
            let (end, end_text) = when("end", e)?;
            if end.kind != start.kind {
                return invalid("`start` and `end` must both be dates, local times or UTC times");
            }
            if end <= start {
                return invalid(format!("`end` {e} is not after `start`"));
            }
            lines.push(format!("DTEND{param}:{end_text}"));
        }
        (None, Some(d)) => {
            duration(d)?;
            lines.push(format!("DURATION:{d}"));
        }
        (None, None) => {}
    }
    for (key, name) in [("location", "LOCATION"), ("description", "DESCRIPTION")] {
        if let Some(v) = esc(key, key == "description")? {
            lines.push(format!("{name}:{v}"));
        }
    }
    if let Some(o) = f.get("organizer") {
        email("organizer", o)?;
        lines.push(format!("ORGANIZER:mailto:{o}"));
    }
    if let Some(u) = f.get("url") {
        if u.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return invalid("`url` has a space or control character");
        }
        lines.push(format!("URL:{u}"));
    }
    lines.push("END:VEVENT".to_owned());
    lines.push("END:VCALENDAR".to_owned());
    Ok(lines.join("\r\n"))
}
