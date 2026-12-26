//! `MaxiCode` (ISO/IEC 16023) encoder, modes 2-6.
//!
//! The module placement table and the character-set tables are the standard's
//! constants, as published in Zint's `backend/maxicode.h` (BSD-3-Clause,
//! Copyright (C) 2008-2024 Robin Stuart); the reader carries the same copy.

use crate::gf::Gf;
use crate::maxicode_tables::{CHARS, GRID, MARKERS};
use crate::symbol::{BitMatrix, SymbolKind};
use crate::{Encoded, Error, Options, Result};

/// Codeword capacity of the secondary message per mode (data words, without the
/// primary message in modes 2/3).
const fn data_capacity(mode: u8) -> usize {
    match mode {
        2 | 3 => 84,
        5 => 68 + 9,
        _ => 84 + 9,
    }
}

const PAD: u8 = 33;
const NS: u8 = 31;
const ECI: u8 = 27;

/// Shortest-path state: arrival of a transition at (position, set).
#[derive(Clone)]
struct Node {
    cost: usize,
    prev_pos: usize,
    prev_set: usize,
    codes: Vec<u8>,
}

fn code_table() -> [[u8; 256]; 5] {
    let mut t = [[0xff; 256]; 5];
    for (set, row) in CHARS.iter().enumerate() {
        for (code, &v) in row.iter().enumerate() {
            if let Ok(b) = u8::try_from(v) {
                let slot = &mut t[set][usize::from(b)];
                if *slot == 0xff {
                    *slot = u8::try_from(code).unwrap_or(0xff);
                }
            }
        }
    }
    t
}

/// Codes that latch from set `from` to set `to` (both 0-4, different).
fn latch(from: usize, to: usize) -> Vec<u8> {
    match to {
        0 if from == 1 => vec![63],
        0 => vec![58],
        1 => vec![63],
        2 => vec![62, 62],
        3 => vec![60, 60],
        _ => vec![61, 61],
    }
}

/// Code that shifts to set `to` for one character, if one exists.
fn shift(from: usize, to: usize) -> Option<u8> {
    match to {
        0 | 1 if from <= 1 => Some(59),
        2 => Some(62),
        3 => Some(60),
        4 => Some(61),
        _ => None,
    }
}

fn relax(slot: &mut Option<Node>, node: Node) {
    if slot.as_ref().is_none_or(|n| node.cost < n.cost) {
        *slot = Some(node);
    }
}

/// Minimal codeword sequence for `data` (starting in set A).
// The loops index several parallel per-set tables with the set number.
#[allow(clippy::needless_range_loop)]
fn compress(data: &[u8]) -> (Vec<u8>, usize) {
    let table = code_table();
    let n = data.len();
    // Arrival nodes, and the cheapest way to be in a set after optional latching.
    let mut arrive: Vec<[Option<Node>; 5]> = vec![Default::default(); n + 1];
    let mut ready: Vec<[Option<(usize, usize)>; 5]> = vec![[None; 5]; n + 1];
    arrive[0][0] = Some(Node {
        cost: 0,
        prev_pos: usize::MAX,
        prev_set: 0,
        codes: Vec::new(),
    });
    for i in 0..=n {
        for t in 0..5 {
            for s in 0..5 {
                let Some(node) = &arrive[i][s] else { continue };
                let cost = node.cost + if s == t { 0 } else { latch(s, t).len() };
                if ready[i][t].is_none_or(|(c, _)| cost < c) {
                    ready[i][t] = Some((cost, s));
                }
            }
        }
        if i == n {
            break;
        }
        for s in 0..5 {
            let Some((c, _)) = ready[i][s] else { continue };
            let mut go = |len: usize, set: usize, codes: Vec<u8>| {
                let node = Node {
                    cost: c + codes.len(),
                    prev_pos: i,
                    prev_set: s,
                    codes,
                };
                relax(&mut arrive[i + len][set], node);
            };
            let code = table[s][usize::from(data[i])];
            if code != 0xff {
                go(1, s, vec![code]);
            }
            for t in (0..5).filter(|&t| t != s) {
                if let (Some(sh), code) = (shift(s, t), table[t][usize::from(data[i])])
                    && code != 0xff
                {
                    go(1, s, vec![sh, code]);
                }
            }
            if s == 1 {
                for (len, sh) in [(2usize, 56u8), (3, 57)] {
                    if i + len <= n {
                        let codes: Option<Vec<u8>> = data[i..i + len]
                            .iter()
                            .map(|&b| Some(table[0][usize::from(b)]).filter(|&c| c != 0xff))
                            .collect();
                        if let Some(mut codes) = codes {
                            codes.insert(0, sh);
                            go(len, s, codes);
                        }
                    }
                }
            }
            if i + 9 <= n && data[i..i + 9].iter().all(u8::is_ascii_digit) {
                let mut value = 0u32;
                for &d in &data[i..i + 9] {
                    value = value * 10 + u32::from(d - b'0');
                }
                let mut codes = vec![NS];
                codes.extend((0..5).rev().map(|k| ((value >> (6 * k)) & 63) as u8));
                go(9, s, codes);
            }
        }
    }
    // Cheapest final set; on ties prefer A or B (no padding latch needed).
    let mut end = 0;
    for s in 1..5 {
        if ready[n][s].map(|r| r.0) < ready[n][end].map(|r| r.0) {
            end = s;
        }
    }
    let (mut i, mut s) = (n, end);
    let mut segments: Vec<Vec<u8>> = Vec::new();
    while let Some((_, from)) = ready[i][s] {
        let mut seg = Vec::new();
        if from != s {
            seg.extend(latch(from, s));
        }
        let Some(node) = &arrive[i][from] else { break };
        segments.push(seg);
        if node.prev_pos == usize::MAX {
            break;
        }
        segments.push(node.codes.clone());
        (i, s) = (node.prev_pos, node.prev_set);
    }
    (segments.into_iter().rev().flatten().collect(), end)
}

/// Fill the unused codewords: pad characters, after a latch to set A when the
/// message ends in set C, D or E (where code 33 is a character).
fn pad(message: &mut Vec<u8>, capacity: usize, end: usize) {
    if message.len() < capacity && end >= 2 {
        message.push(58);
    }
    message.resize(capacity, PAD);
}

// The shifted values are masked to six bits first.
#[allow(clippy::cast_possible_truncation, clippy::decimal_bitwise_operands)]
fn eci_codes(eci: u32) -> Result<Vec<u8>> {
    let w = |v: u32, bits: u32| ((v >> bits) & 63) as u8;
    Ok(match eci {
        0..=31 => vec![ECI, eci as u8],
        32..=1023 => vec![ECI, 32 | w(eci, 6), w(eci, 0)],
        1024..=32767 => vec![ECI, 48 | w(eci, 12), w(eci, 6), w(eci, 0)],
        32768..=999_999 => vec![ECI, 56 | w(eci, 18), w(eci, 12), w(eci, 6), w(eci, 0)],
        _ => return Err(Error::InvalidOption("ECI must be 0-999999".into())),
    })
}

/// Primary message words 0-9 for modes 2 and 3 (word 0 holds the mode in its
/// low four bits).
// Every word is masked to six bits and the postcode length is at most nine.
#[allow(clippy::cast_possible_truncation)]
fn primary_words(mode: u8, primary: &str) -> Result<[u8; 10]> {
    let bad = || Error::InvalidOption("MaxiCode primary is `postcode country class`".into());
    let fields: Vec<&str> = primary
        .split([' ', ','])
        .filter(|f| !f.is_empty())
        .collect();
    let [postcode, country, class] = fields[..] else {
        return Err(bad());
    };
    let number = |s: &str| -> Result<u32> {
        if s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()) {
            s.parse().map_err(|_| bad())
        } else {
            Err(bad())
        }
    };
    let (country, class) = (number(country)?, number(class)?);
    let mut w = [0u32; 10];
    w[0] = u32::from(mode);
    if mode == 2 {
        let digits = postcode.bytes().all(|b| b.is_ascii_digit());
        if !digits || postcode.len() > 9 {
            return Err(Error::InvalidData("mode 2 postcode is 1-9 digits".into()));
        }
        let value: u32 = postcode.parse().map_err(|_| bad())?;
        let len = postcode.len() as u32;
        w[0] |= (value & 3) << 4;
        w[1] = (value >> 2) & 63;
        w[2] = (value >> 8) & 63;
        w[3] = (value >> 14) & 63;
        w[4] = (value >> 20) & 63;
        w[5] = ((value >> 26) & 15) | ((len & 3) << 4);
        w[6] = (len >> 2) & 15;
    } else {
        let table = code_table();
        if postcode.len() > 6 {
            return Err(Error::InvalidData(
                "mode 3 postcode has at most 6 characters".into(),
            ));
        }
        // The characters are stored last to first, space padded at the front.
        let mut sym = [32u32; 6];
        for (s, b) in sym.iter_mut().rev().zip(postcode.bytes()) {
            let code = table[0][usize::from(b)];
            if code == 0xff
                || b < 32
                || !(b.is_ascii_uppercase() || b.is_ascii_digit() || b == b' ')
            {
                return Err(Error::InvalidData(
                    "mode 3 postcode accepts A-Z, 0-9 and space".into(),
                ));
            }
            *s = u32::from(code);
        }
        for (i, &s) in sym.iter().enumerate() {
            w[i] |= (s & 3) << 4;
            w[i + 1] |= (s >> 2) & 15;
        }
    }
    w[6] |= (country & 3) << 4;
    w[7] = (country >> 2) & 63;
    w[8] = ((country >> 8) & 3) | ((class & 15) << 2);
    w[9] = (class >> 4) & 63;
    Ok(w.map(|v| v as u8))
}

pub(crate) fn encode(data: &[u8], o: &Options) -> Result<Encoded> {
    let mode = match (o.mode, &o.primary) {
        (Some(m @ (2 | 3)), Some(_)) | (Some(m @ 4..=6), None) => m,
        (Some(2..=6), _) => {
            return Err(Error::InvalidOption(
                "MaxiCode modes 2 and 3 need a `primary`, the others have none".into(),
            ));
        }
        (Some(_), _) => return Err(Error::InvalidOption("MaxiCode mode is 2-6".into())),
        (None, Some(p)) => {
            let postcode = p.split([' ', ',']).find(|f| !f.is_empty()).unwrap_or("");
            if postcode.len() <= 9 && postcode.bytes().all(|b| b.is_ascii_digit()) {
                2
            } else {
                3
            }
        }
        (None, None) => 4,
    };
    let mode = if o.reader_init && matches!(mode, 4 | 6) {
        6
    } else {
        mode
    };
    if o.reader_init && !matches!(mode, 4 | 6) {
        return Err(Error::InvalidOption(
            "reader initialization needs MaxiCode mode 4 or 6".into(),
        ));
    }
    if data.len() > 2000 {
        return Err(Error::DataTooLong);
    }

    let mut message: Vec<u8> = Vec::new();
    if let Some(crate::StructuredAppend {
        index,
        count: total,
        ..
    }) = o.structured_append
    {
        if !(2..=8).contains(&total) || index == 0 || index > total {
            return Err(Error::InvalidOption(
                "MaxiCode structured append is index 1-8 of 2-8".into(),
            ));
        }
        message.extend([PAD, ((index - 1) << 3) | (total - 1)]);
    }
    if let Some(eci) = o.eci {
        message.extend(eci_codes(eci)?);
    }
    let (codes, end) = compress(data);
    message.extend(codes);
    let capacity = data_capacity(mode);
    if message.len() > capacity {
        return Err(Error::DataTooLong);
    }
    pad(&mut message, capacity, end);

    let mut words = [0u8; 144];
    if mode <= 3 {
        let primary = o.primary.as_deref().unwrap_or("");
        words[..10].copy_from_slice(&primary_words(mode, primary)?);
        words[20..20 + message.len()].copy_from_slice(&message);
    } else {
        words[0] = mode;
        words[1..10].copy_from_slice(&message[..9]);
        words[20..20 + message.len() - 9].copy_from_slice(&message[9..]);
    }
    let field = Gf::new(6, 0x43);
    let check = field.encode_u8(&words[..10], 10, 1);
    words[10..20].copy_from_slice(&check);
    let ecc = if mode == 5 { 28 } else { 20 };
    for offset in 0..2 {
        let block: Vec<u8> = (20 + offset..124 + 20 - 2 * ecc)
            .step_by(2)
            .map(|i| words[i])
            .collect();
        let check = field.encode_u8(&block, ecc, 1);
        for (j, &c) in check.iter().enumerate() {
            words[144 - 2 * ecc + offset + 2 * j] = c;
        }
    }

    let mut m = BitMatrix::new(30, 33);
    for (i, &pos) in GRID.iter().enumerate() {
        if pos != 0 {
            let bit = usize::from(pos) - 1;
            m.modules[i] = (words[bit / 6] >> (5 - bit % 6)) & 1 == 1;
        }
    }
    for (row, col) in MARKERS {
        m.set(col, row, true);
    }
    let mut text = String::from_utf8_lossy(data).into_owned();
    if let (2 | 3, Some(primary)) = (mode, &o.primary) {
        // A reader puts the address first, or after the header of a transport message.
        let digits = |year: &[u8]| year.iter().all(u8::is_ascii_digit);
        let header = data.starts_with(b"[)>\x1e01\x1d") && data.get(7..9).is_some_and(digits);
        let fields = primary.split([' ', ',']).filter(|f| !f.is_empty());
        let address: String = fields.flat_map(|f| [f, "\x1d"]).collect();
        text.insert_str(if header { 9 } else { 0 }, &address);
    }
    Ok((SymbolKind::Hexagonal(m), text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_is_encodable() {
        let data: Vec<u8> = (0..=255).collect();
        assert_ne!(compress(&data).0.len(), 0);
    }

    #[test]
    fn numeric_compaction() {
        // Nine digits take six codewords instead of nine.
        assert_eq!(compress(b"123456789").0.len(), 6);
        assert_eq!(compress(b"123456789").0[0], NS);
    }

    #[test]
    fn eci_forms() {
        assert_eq!(eci_codes(26).unwrap(), [ECI, 26]);
        assert_eq!(eci_codes(1023).unwrap(), [ECI, 0x20 | 15, 63]);
        assert_eq!(eci_codes(32767).unwrap(), [ECI, 0x30 | 7, 63, 63]);
        assert_eq!(eci_codes(999_999).unwrap().len(), 5);
        assert!(eci_codes(1_000_000).is_err());
    }

    #[test]
    fn primary_mode_nibble() {
        assert_eq!(primary_words(2, "123456789 840 001").unwrap()[0] & 15, 2);
        assert_eq!(primary_words(3, "B10500 016 001").unwrap()[0] & 15, 3);
        assert!(primary_words(3, "B1050056 016 001").is_err());
    }
}
