//! Four-state postal codes: RM4SCC, KIX, Australia Post, Japan Post and USPS
//! Intelligent Mail, Korea Post, POSTNET and PLANET.

use crate::gf::Gf;
use crate::symbol::{BitMatrix, FourState, FourStateBar as B, Linear, SymbolKind};
use crate::{Encoded, Error, Format, Options, Result};

pub(crate) fn encode(format: Format, data: &[u8], _options: &Options) -> Result<Encoded> {
    let (bars, text) = match format {
        Format::KoreaPost => return korea_post(data),
        Format::Postnet | Format::Planet => return postnet(format, data),
        Format::Rm4scc => rm4scc(data)?,
        Format::Kix => kix(data)?,
        Format::AustraliaPost => australia_post(data)?,
        Format::JapanPost => japan_post(data)?,
        Format::IntelligentMail => intelligent_mail(data)?,
        _ => return Err(Error::InvalidOption("not a postal format".into())),
    };
    Ok((
        SymbolKind::FourState(FourState {
            bars,
            pitch: 2,
            height: 8,
            tracker: 2,
        }),
        text,
    ))
}

fn invalid<T>(message: &str) -> Result<T> {
    Err(Error::InvalidData(message.into()))
}

/// Bar from its (ascender, descender) flags.
const fn bar(up: bool, down: bool) -> B {
    match (up, down) {
        (false, false) => B::Tracker,
        (true, false) => B::Ascender,
        (false, true) => B::Descender,
        (true, true) => B::Full,
    }
}

/// Bar from the code used by the Australia Post tables: 0 full, 1 ascender,
/// 2 descender, 3 tracker.
const fn coded(code: u8) -> B {
    match code {
        0 => B::Full,
        1 => B::Ascender,
        2 => B::Descender,
        _ => B::Tracker,
    }
}

// --- RM4SCC and KIX -------------------------------------------------------

const RM_CHARSET: &[u8; 36] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
/// Ascender (or descender) pattern of a row or column 0-5, first bar highest.
const HALF: [u8; 6] = [0b0011, 0b0101, 0b0110, 0b1001, 0b1010, 0b1100];

fn rm_values(data: &[u8]) -> Result<Vec<usize>> {
    data.iter()
        .map(|b| match RM_CHARSET.iter().position(|c| c == b) {
            Some(v) => Ok(v),
            None => invalid("RM4SCC and KIX accept 0-9 and A-Z only"),
        })
        .collect()
}

fn rm_bars(values: &[usize], out: &mut Vec<B>) {
    for &v in values {
        let (up, down) = (HALF[v / 6], HALF[v % 6]);
        out.extend(
            (0..4)
                .rev()
                .map(|b| bar(up >> b & 1 == 1, down >> b & 1 == 1)),
        );
    }
}

fn rm4scc(data: &[u8]) -> Result<(Vec<B>, String)> {
    if data.is_empty() {
        return invalid("RM4SCC needs at least one character");
    }
    let mut values = rm_values(data)?;
    // Row and column sums modulo six; a sum of zero selects the sixth row.
    let row = values.iter().map(|v| v / 6 + 1).sum::<usize>() % 6;
    let column = values.iter().map(|v| v % 6 + 1).sum::<usize>() % 6;
    values.push((row + 5) % 6 * 6 + (column + 5) % 6);
    let mut bars = vec![B::Ascender];
    rm_bars(&values, &mut bars);
    bars.push(B::Full);
    Ok((bars, crate::ascii(data, "RM4SCC")?))
}

fn kix(data: &[u8]) -> Result<(Vec<B>, String)> {
    if data.is_empty() || data.len() > 18 {
        return invalid("KIX takes 1 to 18 characters");
    }
    let mut bars = Vec::new();
    rm_bars(&rm_values(data)?, &mut bars);
    Ok((bars, crate::ascii(data, "KIX")?))
}

// --- Australia Post -------------------------------------------------------

/// Bar codes of the C table in the order of [`C_CHARSET`].
const C_CHARSET: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz #";
const C_TABLE: [[u8; 3]; 64] = [
    [2, 2, 2],
    [3, 0, 0],
    [3, 0, 1],
    [3, 0, 2],
    [3, 1, 0],
    [3, 1, 1],
    [3, 1, 2],
    [3, 2, 0],
    [3, 2, 1],
    [3, 2, 2],
    [0, 0, 0],
    [0, 0, 1],
    [0, 0, 2],
    [0, 1, 0],
    [0, 1, 1],
    [0, 1, 2],
    [0, 2, 0],
    [0, 2, 1],
    [0, 2, 2],
    [1, 0, 0],
    [1, 0, 1],
    [1, 0, 2],
    [1, 1, 0],
    [1, 1, 1],
    [1, 1, 2],
    [1, 2, 0],
    [1, 2, 1],
    [1, 2, 2],
    [2, 0, 0],
    [2, 0, 1],
    [2, 0, 2],
    [2, 1, 0],
    [2, 1, 1],
    [2, 1, 2],
    [2, 2, 0],
    [2, 2, 1],
    [0, 2, 3],
    [0, 3, 0],
    [0, 3, 1],
    [0, 3, 2],
    [0, 3, 3],
    [1, 0, 3],
    [1, 1, 3],
    [1, 2, 3],
    [1, 3, 0],
    [1, 3, 1],
    [1, 3, 2],
    [1, 3, 3],
    [2, 0, 3],
    [2, 1, 3],
    [2, 2, 3],
    [2, 3, 0],
    [2, 3, 1],
    [2, 3, 2],
    [2, 3, 3],
    [3, 0, 3],
    [3, 1, 3],
    [3, 2, 3],
    [3, 3, 0],
    [3, 3, 1],
    [3, 3, 2],
    [3, 3, 3],
    [0, 0, 3],
    [0, 1, 3],
];

fn australia_post(data: &[u8]) -> Result<(Vec<B>, String)> {
    let text = crate::ascii(data, "Australia Post")?;
    if data.len() < 10 || !data[..10].iter().all(u8::is_ascii_digit) {
        return invalid("Australia Post needs a two-digit FCC and an eight-digit DPID");
    }
    let (customer, total) = match (&data[..2], data.len()) {
        (b"11" | b"45" | b"87" | b"92", 10) => (&data[10..], 37),
        (b"59", 10..) => (&data[10..], 52),
        (b"62", 10..) => (&data[10..], 67),
        (b"11" | b"45" | b"87" | b"92", _) => {
            return invalid("this Australia Post FCC carries no customer information");
        }
        _ => return invalid("Australia Post FCC must be 11, 45, 59, 62, 87 or 92"),
    };
    // Bars of the data words: 20 for the FCC and DPID, the rest customer info.
    let room = total - 4 - 12 - 20;
    let mut codes: Vec<u8> = data[..10]
        .iter()
        .flat_map(|d| [(d - b'0') / 3, (d - b'0') % 3])
        .collect();
    if customer.iter().all(u8::is_ascii_digit) {
        if customer.len() * 2 > room {
            return Err(Error::DataTooLong);
        }
        codes.extend(
            customer
                .iter()
                .flat_map(|d| [(d - b'0') / 3, (d - b'0') % 3]),
        );
    } else {
        if customer.len() * 3 > room {
            return Err(Error::DataTooLong);
        }
        if customer.last() == Some(&b'z') {
            // Three trackers are also the filler, so the reader drops a final z.
            return invalid("Australia Post customer information cannot end with z");
        }
        for c in customer {
            let Some(i) = C_CHARSET.iter().position(|x| x == c) else {
                return invalid("Australia Post customer information: 0-9 A-Z a-z space #");
            };
            codes.extend(C_TABLE[i]);
        }
    }
    codes.resize(total - 4 - 12, 3);
    let mut words: Vec<u16> = codes
        .chunks(3)
        .map(|c| u16::from(c[0] << 4 | c[1] << 2 | c[2]))
        .collect();
    words.extend(Gf::new(6, 0x43).encode(&words, 4, 1));
    let mut bars = vec![B::Ascender, B::Tracker];
    for w in words {
        bars.extend([w >> 4, w >> 2 & 3, w & 3].map(|c| coded(u8::try_from(c).unwrap_or(3))));
    }
    bars.extend([B::Ascender, B::Tracker]);
    Ok((bars, text))
}

// --- Japan Post -------------------------------------------------------------

/// Bars of each character by value: 0-9, `-`, CC1-CC8.
const JAPAN: [[B; 3]; 19] = {
    use B::{Ascender as A, Descender as D, Full as F, Tracker as T};
    [
        [F, T, T],
        [F, F, T],
        [F, D, A],
        [D, F, A],
        [F, A, D],
        [F, T, F],
        [D, A, F],
        [A, F, D],
        [A, D, F],
        [T, F, F],
        [T, F, T],
        [D, A, T],
        [D, T, A],
        [A, D, T],
        [T, D, A],
        [A, T, D],
        [T, A, D],
        [T, T, F],
        [F, F, F],
    ]
};

fn japan_post(data: &[u8]) -> Result<(Vec<B>, String)> {
    let mut values = Vec::new();
    for &c in data {
        match c {
            b'0'..=b'9' => values.push(usize::from(c - b'0')),
            b'-' => values.push(10),
            b'A'..=b'Z' => {
                let letter = usize::from(c - b'A');
                values.extend([11 + letter / 10, letter % 10]);
            }
            _ => return invalid("Japan Post accepts 0-9, - and A-Z"),
        }
    }
    if values.is_empty() {
        return invalid("Japan Post needs at least one character");
    }
    if values.len() > 20 {
        return Err(Error::DataTooLong);
    }
    values.resize(20, 14);
    values.push((19 - values.iter().sum::<usize>() % 19) % 19);
    let mut bars = vec![B::Full, B::Descender];
    for v in values {
        bars.extend(JAPAN[v]);
    }
    bars.extend([B::Descender, B::Full]);
    Ok((bars, crate::ascii(data, "Japan Post")?))
}

// --- Intelligent Mail -------------------------------------------------------

/// Bar map: entry `13 * i + j` is the position (1-based) of bit `j` of
/// character `i`; positions 1-65 are descenders, 66-130 ascenders.
const BIT_POSITIONS: [u8; 130] = [
    67, 6, 78, 16, 86, 95, 34, 40, 45, 113, 117, 121, 62, 87, 18, 104, 41, 76, 57, 119, 115, 72,
    97, 2, 127, 26, 105, 35, 122, 52, 114, 7, 24, 82, 68, 63, 94, 44, 77, 112, 70, 100, 39, 30,
    107, 15, 125, 85, 10, 65, 54, 88, 20, 106, 46, 66, 8, 116, 29, 61, 99, 80, 90, 37, 123, 51, 25,
    84, 129, 56, 4, 109, 96, 28, 36, 47, 11, 71, 33, 102, 21, 9, 17, 49, 124, 79, 64, 91, 42, 69,
    53, 60, 14, 1, 27, 103, 126, 75, 89, 50, 120, 19, 32, 110, 92, 111, 130, 59, 31, 12, 81, 43,
    55, 5, 74, 22, 101, 128, 58, 118, 48, 108, 38, 98, 93, 23, 83, 13, 73, 3,
];

/// Table of `length` 13-bit characters with `n` set bits (USPS-B-3200 appendix D).
fn char_table(n: u32, length: usize) -> Vec<u16> {
    let mut table = vec![0; length];
    let (mut low, mut high) = (0, length);
    for count in 0u16..1 << 13 {
        if count.count_ones() != n {
            continue;
        }
        let reverse = count.reverse_bits() >> 3;
        if reverse < count {
            continue;
        }
        if reverse == count {
            high -= 1;
            table[high] = count;
        } else {
            table[low] = count;
            table[low + 1] = reverse;
            low += 2;
        }
    }
    table
}

/// The 11-bit CRC over the 102-bit value held in 13 bytes.
fn frame_check(bytes: &[u8; 13]) -> u16 {
    let mut fcs: u16 = 0x07FF;
    let mut step = |data: &mut u16| {
        fcs = if (fcs ^ *data) & 0x400 == 0 {
            fcs << 1
        } else {
            fcs << 1 ^ 0x0F35
        } & 0x07FF;
        *data <<= 1;
    };
    // The first byte holds only the value's top six bits.
    let mut first = u16::from(bytes[0]) << 5;
    for _ in 0..6 {
        step(&mut first);
    }
    for &byte in &bytes[1..] {
        let mut d = u16::from(byte) << 3;
        for _ in 0..8 {
            step(&mut d);
        }
    }
    fcs
}

fn intelligent_mail(data: &[u8]) -> Result<(Vec<B>, String)> {
    let text = crate::ascii(data, "Intelligent Mail")?;
    // An optional dash separates the tracking code from the routing code.
    let Some((tracking, routing)) = data.split_at_checked(20) else {
        return invalid("Intelligent Mail needs a 20-digit tracking code");
    };
    let routing = routing.strip_prefix(b"-").unwrap_or(routing);
    let tracking = crate::digits(tracking, "Intelligent Mail")?;
    let routing_digits = crate::digits(routing, "Intelligent Mail")?;
    if tracking[1] > 4 {
        return invalid("Intelligent Mail barcode identifier: second digit must be 0-4");
    }
    let routing_value = routing_digits
        .iter()
        .fold(0u128, |v, &d| v * 10 + u128::from(d));
    let mut value: u128 = match routing_digits.len() {
        0 => 0,
        5 => routing_value + 1,
        9 => routing_value + 100_001,
        11 => routing_value + 1_000_100_001,
        _ => return invalid("Intelligent Mail routing code has 0, 5, 9 or 11 digits"),
    };
    value = value * 10 + u128::from(tracking[0]);
    value = value * 5 + u128::from(tracking[1]);
    for &d in &tracking[2..] {
        value = value * 10 + u128::from(d);
    }
    let bytes: [u8; 13] = value.to_be_bytes()[3..]
        .try_into()
        .map_err(|_| Error::DataTooLong)?;
    let mut fcs = frame_check(&bytes);

    // Codewords: base 636 last, 1365 for characters 1-8, the rest in the first.
    let mut words = [0usize; 10];
    let last = u128::from(636u16);
    words[9] = usize::try_from(value % last).unwrap_or(0) * 2;
    value /= last;
    for w in words[1..9].iter_mut().rev() {
        *w = usize::try_from(value % 1365).unwrap_or(0);
        value /= 1365;
    }
    words[0] = usize::try_from(value).unwrap_or(0);
    if fcs & 0x400 != 0 {
        words[0] += 659;
    }
    fcs &= 0x3FF;

    let (table1, table2) = (char_table(5, 1287), char_table(2, 78));
    let mut bars = [[false; 2]; 65];
    for (i, (positions, &word)) in BIT_POSITIONS
        .as_chunks::<13>()
        .0
        .iter()
        .zip(&words)
        .enumerate()
    {
        let mut character = if word < 1287 {
            table1[word]
        } else {
            table2[word - 1287]
        };
        if fcs >> i & 1 == 1 {
            character ^= 0x1FFF;
        }
        for (j, &p) in positions.iter().enumerate() {
            if character >> j & 1 == 1 {
                let p = usize::from(p) - 1;
                // [ascender, descender] of the bar at this position.
                bars[p % 65][usize::from(p < 65)] = true;
            }
        }
    }
    Ok((bars.iter().map(|&[u, d]| bar(u, d)).collect(), text))
}

/// POSTNET/PLANET digit patterns, tall bar = 1.
const POSTNET: [[u8; 5]; 10] = [
    [1, 1, 0, 0, 0],
    [0, 0, 0, 1, 1],
    [0, 0, 1, 0, 1],
    [0, 0, 1, 1, 0],
    [0, 1, 0, 0, 1],
    [0, 1, 0, 1, 0],
    [0, 1, 1, 0, 0],
    [1, 0, 0, 0, 1],
    [1, 0, 0, 1, 0],
    [1, 0, 1, 0, 0],
];
/// Full bar height in modules; short bars are the bottom `POSTNET_SHORT`
/// (0.4 of the full height, as in the USPS specification).
const POSTNET_HEIGHT: usize = 5;
const POSTNET_SHORT: usize = 2;

/// POSTNET or PLANET: digits (up to 38; 5, 9 or 11 for POSTNET and 11 or 13
/// for PLANET are standard) plus a mod-10 check digit. Bars are one module
/// wide with a pitch of 2, drawn on a matrix.
fn postnet(format: Format, data: &[u8]) -> Result<Encoded> {
    let mut digits = crate::digits(data, format.name())?;
    if digits.is_empty() || digits.len() > 38 {
        return invalid("POSTNET/PLANET take 1 to 38 digits");
    }
    let sum: u32 = digits.iter().map(|&d| u32::from(d)).sum();
    digits.push(u8::try_from((10 - sum % 10) % 10).unwrap_or(0));
    let mut tall = vec![true];
    for &d in &digits {
        tall.extend(
            POSTNET[usize::from(d)]
                .iter()
                .map(|&t| (t == 1) != (format == Format::Planet)),
        );
    }
    tall.push(true);
    let mut m = BitMatrix::new(tall.len() * 2 - 1, POSTNET_HEIGHT);
    for (i, &t) in tall.iter().enumerate() {
        let top = if t { 0 } else { POSTNET_HEIGHT - POSTNET_SHORT };
        for y in top..POSTNET_HEIGHT {
            m.set(2 * i, y, true);
        }
    }
    let text = digits.iter().map(|&d| char::from(b'0' + d)).collect();
    Ok((SymbolKind::Matrix(m), text))
}

/// Korea Post bar/space widths per digit (a leading 0 means the digit starts
/// with a space).
const KOREA: [&[u8]; 10] = [
    &[1, 3, 1, 3, 1, 5, 0, 6, 1, 3],
    &[0, 7, 1, 3, 1, 3, 1, 3, 1, 3],
    &[0, 4, 1, 7, 1, 3, 1, 3, 1, 3],
    &[1, 5, 0, 6, 1, 3, 1, 3, 1, 3],
    &[0, 4, 1, 3, 1, 7, 1, 3, 1, 3],
    &[1, 7, 1, 7, 1, 3, 1, 3],
    &[1, 3, 1, 5, 0, 6, 1, 3, 1, 3],
    &[0, 4, 1, 3, 1, 3, 1, 7, 1, 3],
    &[1, 7, 1, 3, 1, 7, 1, 3],
    &[1, 3, 1, 7, 1, 7, 1, 3],
];

/// Korea Post: up to 6 digits (zero-padded on the left) plus a check digit;
/// the digits are drawn right to left, then the check digit.
fn korea_post(data: &[u8]) -> Result<Encoded> {
    if data.is_empty() || data.len() > 6 {
        return invalid("Korea Post takes 1 to 6 digits");
    }
    let mut digits = vec![0u8; 6 - data.len()];
    digits.extend(crate::digits(data, "Korea Post")?);
    let sum: u32 = digits.iter().map(|&d| u32::from(d)).sum();
    let check = u8::try_from((10 - sum % 10) % 10).unwrap_or(0);
    let mut modules = Vec::new();
    for &d in digits.iter().rev().chain(std::iter::once(&check)) {
        for (i, &w) in KOREA[usize::from(d)].iter().enumerate() {
            modules.extend(std::iter::repeat_n(i % 2 == 0, usize::from(w)));
        }
    }
    digits.push(check);
    let text = digits.iter().map(|&d| char::from(b'0' + d)).collect();
    Ok((
        SymbolKind::Linear(Linear::from_modules(&modules, Linear::DEFAULT_HEIGHT)),
        text,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rm4scc_spec_example() {
        // The check character of SN34RD1A is K (zint: SN34RD1AK).
        let (bars, text) = rm4scc(b"SN34RD1A").unwrap();
        assert_eq!(text, "SN34RD1A");
        assert_eq!(bars.len(), 38);
        assert_eq!(bars[0], B::Ascender);
        assert_eq!(bars[37], B::Full);
    }

    #[test]
    fn bar_counts() {
        assert_eq!(australia_post(b"1139987520").unwrap().0.len(), 37);
        assert_eq!(australia_post(b"5939987520ABC").unwrap().0.len(), 52);
        assert_eq!(australia_post(b"62399875201234567890").unwrap().0.len(), 67);
        assert_eq!(japan_post(b"1500033A1-2").unwrap().0.len(), 67);
        let (bars, _) = intelligent_mail(b"01234567094987654321-01234567891").unwrap();
        assert_eq!(bars.len(), 65);
    }

    #[test]
    fn rejects_bad_input() {
        assert!(rm4scc(b"abc").is_err());
        assert!(australia_post(b"1239987520").is_err());
        assert!(australia_post(b"11399875201").is_err());
        assert!(japan_post(&[b'1'; 21]).is_err());
        assert!(intelligent_mail(b"0123456789012345678").is_err());
        assert!(intelligent_mail(b"0123456789012345678901").is_err());
    }
}
