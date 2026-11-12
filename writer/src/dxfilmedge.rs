//! DX film edge barcode (35 mm film), after Zint's `dxfilmedge.c`: a clock
//! track above a data track, each 3 modules high.

use std::fmt::Write as _;

use crate::symbol::{BitMatrix, SymbolKind};
use crate::{Encoded, Error, Options, Result};

const LONG_CLOCK: &[u8] = b"1111101010101010101010101010111";
const SHORT_CLOCK: &[u8] = b"11111010101010101010111";
/// Height of each track in modules.
const TRACK: usize = 3;

fn invalid<T>(message: &str) -> Result<T> {
    Err(Error::InvalidData(message.into()))
}

fn int(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 6 || !s.bytes().all(|c| c.is_ascii_digit()) {
        None
    } else {
        s.parse().ok()
    }
}

/// DX number as `NNN-NN` (parts 1 and 2), up to 4 digits (DX extract) or 6 (DX
/// full), optionally followed by `/` and a frame number 0-63 with an
/// optional `A` (half frame); `S`/`X` = 62, `K`/`00` = 63, `F` = 0. The text
/// is zxing-cpp's form, `part1-part2` plus `/frame` and `A`.
pub(crate) fn encode(data: &[u8], _options: &Options) -> Result<Encoded> {
    if !data.is_ascii() {
        return invalid("DX film edge accepts ASCII only");
    }
    let input = std::str::from_utf8(data).expect("ASCII is UTF-8");
    if input.len() > 10 || !input.starts_with(|c: char| c.is_ascii_digit()) {
        return invalid("DX film edge takes up to 10 characters, starting with a digit");
    }
    let (dx, frame) = match input.split_once('/') {
        Some((dx, frame)) => (dx, Some(frame.to_ascii_uppercase())),
        None => (input, None),
    };
    if dx.len() > 6 {
        return invalid("DX information is at most 6 characters");
    }
    let (part1, part2) = if let Some((a, b)) = dx.split_once('-') {
        match (int(a), int(b)) {
            (Some(a), Some(b)) if (1..=127).contains(&a) && b <= 15 => (a, b),
            _ => return invalid("DX parts: 1-127 and 0-15"),
        }
    } else {
        let digits = match dx.len() {
            6 => &dx[1..5],
            5 => return invalid("DX number: up to 4 digits (extract) or 6 (full)"),
            _ => dx,
        };
        match int(digits) {
            Some(e) if (16..=2047).contains(&e) => (e >> 4, e & 15),
            _ => return invalid("DX extract out of range (16 to 2047)"),
        }
    };
    let mut bits: Vec<bool> = Vec::with_capacity(31);
    let push = |bits: &mut Vec<bool>, value: u32, n: u32| {
        bits.extend((0..n).rev().map(|i| value >> i & 1 == 1));
    };
    bits.extend([true, false, true, false, true, false]);
    push(&mut bits, part1, 7);
    bits.push(false);
    push(&mut bits, part2, 4);
    let mut text = format!("{part1}-{part2}");
    if let Some(frame) = &frame {
        let frame = match frame.as_str() {
            "S" | "X" => "62",
            "SA" | "XA" => "62A",
            "K" | "00" => "63",
            "KA" | "00A" => "63A",
            "F" => "0",
            "FA" => "0A",
            f => f,
        };
        let (number, half) = match frame.strip_suffix('A') {
            Some(n) => (n, true),
            None => (frame, false),
        };
        let Some(number) = int(number).filter(|&n| n <= 63) else {
            return invalid("frame number: 0-63, optionally followed by A");
        };
        push(&mut bits, number, 6);
        bits.push(half);
        bits.push(false);
        let _ = write!(text, "/{number}{}", if half { "A" } else { "" });
    }
    let parity = bits[6..].iter().filter(|&&b| b).count() % 2 == 1;
    bits.push(parity);
    bits.extend([false, true, false, true]);
    let clock = if frame.is_some() {
        LONG_CLOCK
    } else {
        SHORT_CLOCK
    };
    let mut m = BitMatrix::new(bits.len(), 2 * TRACK);
    for (x, (&c, &d)) in clock.iter().zip(&bits).enumerate() {
        for y in 0..TRACK {
            m.set(x, y, c == b'1');
            m.set(x, TRACK + y, d);
        }
    }
    Ok((SymbolKind::Matrix(m), text))
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_non_ascii() {
        let data = "1234\u{e9}".as_bytes();
        assert!(super::encode(data, &crate::Options::default()).is_err());
    }
}
