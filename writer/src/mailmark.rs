//! Royal Mail Mailmark 4-state barcode C (22 characters) and L (26), after the
//! Royal Mail encoding instructions and Zint's `mailmark.c`.

use crate::gf::Gf;
use crate::symbol::{FourState, FourStateBar as B, SymbolKind};
use crate::{Encoded, Error, Options, Result};

const SET_A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const SET_L: &[u8] = b"ABDEFGHJLNPQRSTUWXYZ";

/// Destination postcode layouts (Table 3): A letter, L limited letter,
/// N digit, S space.
const POSTCODE: [&[u8; 9]; 6] = [
    b"ANANLLNLS",
    b"AANNLLNLS",
    b"AANNNLLNL",
    b"AANANLLNL",
    b"ANNLLNLSS",
    b"ANNNLLNLS",
];

/// Offset of each postcode type in the destination value (types 1-6).
const POSTCODE_BASE: [u128; 6] = [
    1,
    1 + 5_408_000_000,
    1 + 2 * 5_408_000_000,
    1 + 2 * 5_408_000_000 + 54_080_000_000,
    1 + 2 * 5_408_000_000 + 54_080_000_000 + 140_608_000_000,
    1 + 2 * 5_408_000_000 + 54_080_000_000 + 140_608_000_000 + 208_000_000,
];

const SYMBOL_ODD: [u8; 32] = [
    0x01, 0x02, 0x04, 0x07, 0x08, 0x0B, 0x0D, 0x0E, 0x10, 0x13, 0x15, 0x16, 0x19, 0x1A, 0x1C, 0x1F,
    0x20, 0x23, 0x25, 0x26, 0x29, 0x2A, 0x2C, 0x2F, 0x31, 0x32, 0x34, 0x37, 0x38, 0x3B, 0x3D, 0x3E,
];
const SYMBOL_EVEN: [u8; 30] = [
    0x03, 0x05, 0x06, 0x09, 0x0A, 0x0C, 0x0F, 0x11, 0x12, 0x14, 0x17, 0x18, 0x1B, 0x1D, 0x1E, 0x21,
    0x22, 0x24, 0x27, 0x28, 0x2B, 0x2D, 0x2E, 0x30, 0x33, 0x35, 0x36, 0x39, 0x3A, 0x3C,
];
const EXTENDER_C: [usize; 22] = [
    3, 5, 7, 11, 13, 14, 16, 17, 19, 0, 1, 2, 4, 6, 8, 9, 10, 12, 15, 18, 20, 21,
];
const EXTENDER_L: [usize; 26] = [
    2, 5, 7, 8, 13, 14, 15, 16, 21, 22, 23, 0, 1, 3, 4, 6, 9, 10, 11, 12, 17, 18, 19, 20, 24, 25,
];

fn invalid<T>(message: &str) -> Result<T> {
    Err(Error::InvalidData(message.into()))
}

fn position(set: &[u8], c: u8) -> Option<u128> {
    set.iter().position(|&s| s == c).map(|p| p as u128)
}

/// Value of the destination postcode plus DPS (9 characters).
fn destination(postcode: &[u8]) -> Result<u128> {
    if postcode == b"XY11     " {
        return Ok(0);
    }
    let kind = if postcode[7] == b' ' {
        4
    } else if postcode[8] == b' ' {
        match (postcode[1].is_ascii_digit(), postcode[2].is_ascii_digit()) {
            (true, true) => 5,
            (true, false) => 0,
            (false, _) => 1,
        }
    } else if postcode[3].is_ascii_digit() {
        2
    } else {
        3
    };
    let mut value = 0u128;
    for (&c, &class) in postcode.iter().zip(POSTCODE[kind]) {
        let (set, radix): (&[u8], u128) = match class {
            b'A' => (SET_A, 26),
            b'L' => (SET_L, 20),
            b'N' => (b"0123456789", 10),
            _ => {
                if c != b' ' {
                    return invalid("invalid Mailmark postcode");
                }
                continue;
            }
        };
        let Some(v) = position(set, c) else {
            return invalid("invalid Mailmark postcode");
        };
        value = value * radix + v;
    }
    Ok(value + POSTCODE_BASE[kind])
}

fn number(field: &[u8], what: &str) -> Result<u128> {
    if !field.iter().all(u8::is_ascii_digit) {
        return Err(Error::InvalidData(format!("Mailmark {what}: digits only")));
    }
    Ok(field.iter().fold(0, |n, &d| n * 10 + u128::from(d - b'0')))
}

/// Encode format, version, class, supply chain ID (2 digits for barcode C, 6
/// for L), item ID (8 digits) and destination postcode plus DPS (9). Input of
/// 14-21 characters is padded to 22, 23-25 to 26 with spaces, as Zint does;
/// the text is the padded, upper-cased input.
pub(crate) fn encode(data: &[u8], _options: &Options) -> Result<Encoded> {
    if !(14..=26).contains(&data.len()) {
        return invalid("Mailmark takes 14 to 26 characters");
    }
    let mut src = data.to_ascii_uppercase();
    let len = if src.len() <= 22 { 22 } else { 26 };
    src.resize(len, b' ');
    if !src
        .iter()
        .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase() || *c == b' ')
    {
        return invalid("Mailmark accepts letters, digits and spaces only");
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(u128::from(c - b'0')),
        b'A'..=b'Z' => Some(u128::from(c - b'A') + 10),
        _ => None,
    };
    let format = digit(src[0]).filter(|&f| f <= 4);
    let version = digit(src[1]).filter(|&v| (1..=4).contains(&v));
    let class = digit(src[2]).filter(|&c| c <= 14);
    let (Some(format), Some(version), Some(class)) = (format, version, class) else {
        return invalid("Mailmark format 0-4, version 1-4 and class 0-9/A-E");
    };
    let supply = number(&src[3..len - 17], "supply chain ID")?;
    let item = number(&src[len - 17..len - 9], "item ID")?;
    let dest = destination(&src[len - 9..])?;

    let mut cdv = dest * 100_000_000 + item;
    cdv = cdv * if len == 22 { 100 } else { 1_000_000 } + supply;
    cdv = ((cdv * 15 + class) * 5 + format) * 4 + version - 1;

    let (data_top, data_step, check_count) = if len == 22 { (15, 8, 6) } else { (18, 10, 7) };
    let mut words = vec![0u8; data_top + 1];
    for j in (data_step + 1..=data_top).rev() {
        words[j] = u8::try_from(cdv % 32).unwrap_or(0);
        cdv /= 32;
    }
    for j in (0..=data_step).rev() {
        words[j] = u8::try_from(cdv % 30).unwrap_or(0);
        cdv /= 30;
    }
    let check = Gf::new(5, 0x25).encode_u8(&words, check_count, 1);
    words.extend(check);
    for (i, w) in words.iter_mut().enumerate() {
        *w = if i <= data_step {
            SYMBOL_EVEN[usize::from(*w)]
        } else {
            SYMBOL_ODD[usize::from(*w)]
        };
    }
    let order: &[usize] = if len == 22 { &EXTENDER_C } else { &EXTENDER_L };
    let mut extender = vec![0u8; len];
    for (&slot, &w) in order.iter().zip(&words) {
        extender[slot] = w;
    }
    let mut bars = Vec::with_capacity(len * 3);
    for (i, &e) in extender.iter().enumerate() {
        for j in 0..3 {
            let e = e << j;
            let odd = i % 2 == 1;
            bars.push(match (e & 0x20 != 0, e & 0x04 != 0) {
                (true, true) => B::Full,
                (true, false) if odd => B::Descender,
                (true, false) => B::Ascender,
                (false, true) if odd => B::Ascender,
                (false, true) => B::Descender,
                (false, false) => B::Tracker,
            });
        }
    }
    Ok((
        SymbolKind::FourState(FourState {
            bars,
            pitch: 2,
            height: 8,
            tracker: 2,
        }),
        String::from_utf8_lossy(&src).into_owned(),
    ))
}

/// Mailmark 2D postcode check (Zint's `mailmark_verify_postcode` with
/// `is_2d`): 9 characters (postcode plus DPS) or a 2-4 character outward
/// code; limited-letter positions accept every letter.
pub(crate) fn valid_2d_postcode(p: &[u8]) -> bool {
    let len = p.len();
    if len >= 4 && p == &b"XY11     "[..len] {
        return true;
    }
    let kind = if len == 2 || (len == 9 && p[7] == b' ') {
        4
    } else if len == 3 || (len == 9 && p[8] == b' ') {
        match (p[1].is_ascii_digit(), p[2].is_ascii_digit()) {
            (true, true) => 5,
            (true, false) => 0,
            (false, _) => 1,
        }
    } else if p[3].is_ascii_digit() {
        2
    } else {
        3
    };
    p.iter()
        .zip(POSTCODE[kind])
        .all(|(&c, &class)| match class {
            b'A' | b'L' => c.is_ascii_uppercase(),
            b'N' => c.is_ascii_digit(),
            _ => c == b' ',
        })
}
