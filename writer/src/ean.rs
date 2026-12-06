//! EAN-13, UPC-A, EAN-8 and UPC-E with optional EAN-2/EAN-5 add-ons.

use crate::symbol::{Linear, SymbolKind, pattern};
use crate::{Encoded, Error, Format, Options, Result, digits};

const L: [&str; 10] = [
    "0001101", "0011001", "0010011", "0111101", "0100011", "0110001", "0101111", "0111011",
    "0110111", "0001011",
];
/// EAN-13 first-digit parity (bit set = G code) for the left six digits.
const EAN13_PARITY: [u8; 10] = [
    0, 0b00_1011, 0b00_1101, 0b00_1110, 0b01_0011, 0b01_1001, 0b01_1100, 0b01_0101, 0b01_0110,
    0b01_1010,
];
/// UPC-E parity for number system 0 (bit set = G/even code), by check digit.
const UPCE_PARITY: [u8; 10] = [
    0b11_1000, 0b11_0100, 0b11_0010, 0b11_0001, 0b10_1100, 0b10_0110, 0b10_0011, 0b10_1010,
    0b10_1001, 0b10_0101,
];
const ADDON5_PARITY: [u8; 10] = [
    0b11000, 0b10100, 0b10010, 0b10001, 0b01100, 0b00110, 0b00011, 0b01010, 0b01001, 0b00101,
];

#[derive(Clone, Copy)]
enum Set {
    L,
    G,
    R,
}

fn digit(d: u8, set: Set, out: &mut Vec<bool>) {
    let l = L[usize::from(d)];
    match set {
        Set::L => pattern(l, out),
        Set::R => out.extend(l.bytes().map(|b| b == b'0')),
        Set::G => out.extend(l.bytes().rev().map(|b| b == b'0')),
    }
}

/// GS1 mod-10 check digit of `body` (weights 3,1 from the right).
pub(crate) fn check_digit(body: &[u8]) -> u8 {
    let sum: u32 = body
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| u32::from(d) * if i % 2 == 0 { 3 } else { 1 })
        .sum();
    u8::try_from((10 - sum % 10) % 10).unwrap_or(0)
}

/// Accept the payload with or without its check digit; verify a given one.
fn with_check(d: Vec<u8>, len: usize, what: &str, check: impl Fn(&[u8]) -> u8) -> Result<Vec<u8>> {
    let mut d = d;
    if d.len() == len - 1 {
        let c = check(&d);
        d.push(c);
    } else if d.len() != len {
        return Err(Error::InvalidData(format!(
            "{what} needs {} or {len} digits",
            len - 1
        )));
    } else if check(&d[..len - 1]) != d[len - 1] {
        return Err(Error::InvalidData(format!("{what} check digit is wrong")));
    }
    Ok(d)
}

/// UPC-A digits (without check) that a UPC-E body `ns d1..d6` expands to.
pub(crate) fn upce_to_upca(d: &[u8]) -> Vec<u8> {
    let (ns, x) = (d[0], &d[1..7]);
    let mut out = vec![ns];
    match x[5] {
        0..=2 => out.extend([x[0], x[1], x[5], 0, 0, 0, 0, x[2], x[3], x[4]]),
        3 => out.extend([x[0], x[1], x[2], 0, 0, 0, 0, 0, x[3], x[4]]),
        4 => out.extend([x[0], x[1], x[2], x[3], 0, 0, 0, 0, 0, x[4]]),
        _ => out.extend([x[0], x[1], x[2], x[3], x[4], 0, 0, 0, 0, x[5]]),
    }
    out
}

pub(crate) fn encode(format: Format, data: &[u8], options: &Options) -> Result<Encoded> {
    let d = digits(data, format.name())?;
    let mut m = Vec::with_capacity(120);
    let (text, height) = match format {
        Format::Ean13 | Format::Upca => {
            let d = if format == Format::Upca {
                let mut d = with_check(d, 12, "UPC-A", check_digit)?;
                d.insert(0, 0);
                d
            } else {
                with_check(d, 13, "EAN-13", check_digit)?
            };
            pattern("101", &mut m);
            for i in 0..6 {
                let g = EAN13_PARITY[usize::from(d[0])] >> (5 - i) & 1 == 1;
                digit(d[i + 1], if g { Set::G } else { Set::L }, &mut m);
            }
            pattern("01010", &mut m);
            for &x in &d[7..13] {
                digit(x, Set::R, &mut m);
            }
            pattern("101", &mut m);
            let skip = usize::from(format == Format::Upca);
            (to_text(&d[skip..]), 69)
        }
        Format::Ean8 => {
            let d = with_check(d, 8, "EAN-8", check_digit)?;
            pattern("101", &mut m);
            for &x in &d[..4] {
                digit(x, Set::L, &mut m);
            }
            pattern("01010", &mut m);
            for &x in &d[4..] {
                digit(x, Set::R, &mut m);
            }
            pattern("101", &mut m);
            (to_text(&d), 55)
        }
        _ => {
            // UPC-E: 6 digits (number system 0), 7 (with number system) or 8.
            let mut d = d;
            if d.len() == 6 {
                d.insert(0, 0);
            }
            let d = with_check(d, 8, "UPC-E", |b| check_digit(&upce_to_upca(b)))?;
            if d[0] > 1 {
                return Err(Error::InvalidData(
                    "UPC-E number system must be 0 or 1".into(),
                ));
            }
            // GS1 zero-suppression rules: other bodies are not the canonical
            // short form of any UPC-A (Zint errors 271-273).
            let invalid = match d[6] {
                3 => d[3] <= 2,
                4 => d[4] == 0,
                5..=9 => d[5] == 0,
                _ => false,
            };
            if invalid {
                return Err(Error::InvalidData(
                    "not a valid UPC-E zero suppression (last digit 3: 3rd digit 3-9; 4: 4th digit not 0; 5-9: 5th digit not 0)".into(),
                ));
            }
            let parity = UPCE_PARITY[usize::from(d[7])] ^ if d[0] == 1 { 0b11_1111 } else { 0 };
            pattern("101", &mut m);
            for i in 0..6 {
                let g = parity >> (5 - i) & 1 == 1;
                digit(d[i + 1], if g { Set::G } else { Set::L }, &mut m);
            }
            pattern("010101", &mut m);
            (to_text(&d), 69)
        }
    };
    if let Some(add_on) = &options.add_on {
        let a = digits(add_on.as_bytes(), "add-on")?;
        let parity = match a.len() {
            2 => (a[0] * 10 + a[1]) % 4,
            5 => {
                let sum = 3 * (u32::from(a[0]) + u32::from(a[2]) + u32::from(a[4]))
                    + 9 * (u32::from(a[1]) + u32::from(a[3]));
                ADDON5_PARITY[(sum % 10) as usize]
            }
            _ => return Err(Error::InvalidData("add-on needs 2 or 5 digits".into())),
        };
        m.extend(std::iter::repeat_n(false, crate::hrt::add_on_gap(format)));
        pattern("1011", &mut m);
        let n = a.len();
        for (i, &x) in a.iter().enumerate() {
            if i > 0 {
                pattern("01", &mut m);
            }
            // Bit set = G (even parity) code.
            let g = parity >> (n - 1 - i) & 1 == 1;
            digit(x, if g { Set::G } else { Set::L }, &mut m);
        }
    }
    Ok((SymbolKind::Linear(Linear::from_modules(&m, height)), text))
}

fn to_text(d: &[u8]) -> String {
    d.iter().map(|&x| char::from(b'0' + x)).collect()
}
