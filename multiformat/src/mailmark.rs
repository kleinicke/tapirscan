//! Royal Mail Mailmark 4-state barcodes C (66 bars) and L (78 bars).
//!
//! Three bars form a six-bit extender group; the groups hold the data and
//! Reed-Solomon check symbols in a fixed permutation. The first data symbols
//! have even parity and carry base-30 digits, the others have odd parity and
//! carry base-32 digits, so a misread bar shows as a parity error. The digits
//! are one number that packs version, format, class, supply chain ID, item ID
//! and the destination postcode with its delivery point suffix.
//!
//! The text is the Royal Mail field string: format, version, class, supply
//! chain ID (2 or 6 digits), item ID (8 digits) and the 9-character postcode
//! field padded with spaces.
use crate::four_state::Bar;
use crate::reed_solomon::Field;
use std::sync::OnceLock;

/// Six-bit symbols with even parity, by base-30 digit.
const EVEN: [u8; 30] = [
    0x03, 0x05, 0x06, 0x09, 0x0A, 0x0C, 0x0F, 0x11, 0x12, 0x14, 0x17, 0x18, 0x1B, 0x1D, 0x1E, 0x21,
    0x22, 0x24, 0x27, 0x28, 0x2B, 0x2D, 0x2E, 0x30, 0x33, 0x35, 0x36, 0x39, 0x3A, 0x3C,
];

/// Six-bit symbols with odd parity, by base-32 digit.
const ODD: [u8; 32] = [
    0x01, 0x02, 0x04, 0x07, 0x08, 0x0B, 0x0D, 0x0E, 0x10, 0x13, 0x15, 0x16, 0x19, 0x1A, 0x1C, 0x1F,
    0x20, 0x23, 0x25, 0x26, 0x29, 0x2A, 0x2C, 0x2F, 0x31, 0x32, 0x34, 0x37, 0x38, 0x3B, 0x3D, 0x3E,
];

/// Extender group of each symbol, barcode C.
const GROUPS_C: [usize; 22] = [
    3, 5, 7, 11, 13, 14, 16, 17, 19, 0, 1, 2, 4, 6, 8, 9, 10, 12, 15, 18, 20, 21,
];

/// Extender group of each symbol, barcode L.
const GROUPS_L: [usize; 26] = [
    2, 5, 7, 8, 13, 14, 15, 16, 21, 22, 23, 0, 1, 3, 4, 6, 9, 10, 11, 12, 17, 18, 19, 20, 24, 25,
];

/// Postcode patterns in the order of their value ranges: `A` a letter, `L` a
/// letter of [`LIMITED`], `N` a digit, `S` a space.
const POSTCODES: [&[u8; 9]; 6] = [
    b"ANANLLNLS",
    b"AANNLLNLS",
    b"AANNNLLNL",
    b"AANANLLNL",
    b"ANNLLNLSS",
    b"ANNNLLNLS",
];

/// Letters of the inward code and the delivery point suffix.
const LIMITED: &[u8; 20] = b"ABDEFGHJLNPQRSTUWXYZ";

/// One barcode type's layout.
struct Layout {
    groups: &'static [usize],
    /// Symbols with even parity, the base-30 digits.
    even: usize,
    /// Reed-Solomon check symbols.
    check: usize,
    /// Digits of the supply chain ID.
    supply_chain: u32,
}

const C: Layout = Layout {
    groups: &GROUPS_C,
    even: 9,
    check: 6,
    supply_chain: 2,
};

const L: Layout = Layout {
    groups: &GROUPS_L,
    even: 11,
    check: 7,
    supply_chain: 6,
};

fn field() -> &'static Field<u16> {
    static FIELD: OnceLock<Field<u16>> = OnceLock::new();
    FIELD.get_or_init(|| Field::new(5, 0x25))
}

/// Number of patterns a postcode format has.
fn size(pattern: &[u8; 9]) -> u64 {
    pattern.iter().map(|&p| radix(p)).product()
}

const fn radix(pattern: u8) -> u64 {
    match pattern {
        b'A' => 26,
        b'L' => 20,
        b'N' => 10,
        _ => 1,
    }
}

/// The 9-character postcode field of a destination number, or `None` when the
/// number is beyond the last postcode format.
fn postcode(destination: u64) -> Option<String> {
    let Some(mut value) = destination.checked_sub(1) else {
        // Zero marks international mail.
        return Some("XY11     ".into());
    };
    let pattern = POSTCODES.iter().find(|p| {
        let n = size(p);
        if value < n {
            return true;
        }
        value -= n;
        false
    })?;
    let mut text = [b' '; 9];
    for (c, &p) in text.iter_mut().zip(pattern.iter()).rev() {
        let n = radix(p);
        // The remainder is below 26.
        let digit = usize::try_from(value % n).ok()?;
        value /= n;
        *c = match p {
            b'A' => b'A' + u8::try_from(digit).ok()?,
            b'L' => LIMITED[digit],
            b'N' => b'0' + u8::try_from(digit).ok()?,
            _ => b' ',
        };
    }
    String::from_utf8(text.to_vec()).ok()
}

/// The field string of `bars` read in the given order, or `None` when they are
/// not a valid symbol. Up to two misread symbols are corrected, more when
/// their parity shows them.
#[must_use]
pub fn decode(bars: &[Bar]) -> Option<String> {
    let layout = match bars.len() {
        66 => &C,
        78 => &L,
        _ => return None,
    };
    let symbols = layout.groups.len();
    let mut digits = [0u16; 26];
    let mut erasures = [0usize; 26];
    let mut erased = 0;
    for (i, &group) in layout.groups.iter().enumerate() {
        let (up, down) = bars[3 * group..3 * group + 3]
            .iter()
            .fold((0, 0), |(up, down), bar| {
                (
                    up << 1 | u8::from(bar.up()),
                    down << 1 | u8::from(bar.down()),
                )
            });
        // Odd groups swap the ascender and descender halves.
        let symbol = if group % 2 == 1 {
            down << 3 | up
        } else {
            up << 3 | down
        };
        let table: &[u8] = if i < layout.even { &EVEN } else { &ODD };
        if let Some(digit) = table.iter().position(|&s| s == symbol) {
            digits[i] = u16::try_from(digit).ok()?;
        } else {
            erasures[erased] = i;
            erased += 1;
        }
    }
    let digits = &mut digits[..symbols];
    field().correct_with_erasures(digits, layout.check, 1, &erasures[..erased])?;
    let data = &digits[..symbols - layout.check];
    let mut value: u128 = 0;
    for (i, &digit) in data.iter().enumerate() {
        let base = if i < layout.even { 30 } else { 32 };
        if u128::from(digit) >= base {
            return None;
        }
        value = value * base + u128::from(digit);
    }
    let mut take = |n: u128| {
        let part = value % n;
        value /= n;
        // Every divisor fits 64 bits.
        u64::try_from(part).unwrap_or(0)
    };
    let version = take(4) + 1;
    let format = take(5);
    let class = take(15);
    let supply_chain = take(10u128.pow(layout.supply_chain));
    let item = take(100_000_000);
    let postcode = postcode(u64::try_from(value).ok()?)?;
    let class = char::from_digit(u32::try_from(class).ok()?, 16)?.to_ascii_uppercase();
    Some(format!(
        "{format}{version}{class}{supply_chain:0width$}{item:08}{postcode}",
        width = layout.supply_chain as usize
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::four_state::testing::{render, zint_bars};

    // zint --dump --barcode=MAILMARK_4S -d 1100000000000XY11
    const INTERNATIONAL: [&str; 3] = [
        "00 20 0A 00 A0 0A 00 02 8A 08 A0 2A 00 A0 0A 8A A",
        "AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA A",
        "08 00 80 08 00 80 08 28 00 A0 02 A2 28 0A 80 A8 A",
    ];
    // zint --dump --barcode=MAILMARK_4S -d 21B2254800659JW5O9QA6Y
    const BARCODE_C: [&str; 3] = [
        "28 80 82 82 80 02 20 0A 22 88 0A 02 20 28 0A 08 2",
        "AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA A",
        "80 00 20 02 2A 82 2A AA A8 82 8A 28 08 20 22 8A 8",
    ];
    // zint --dump --barcode=MAILMARK_4S -d "41038422416563762EF61AH8T "
    const BARCODE_L: [&str; 3] = [
        "02 80 08 08 82 A2 22 80 80 82 00 20 8A 82 00 0A 8A 02 80 0",
        "AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA A",
        "82 02 80 00 8A A2 A8 80 20 A2 A8 AA 88 22 88 88 02 A0 02 0",
    ];

    fn scan(gray: &[u8], width: usize, height: usize, effort: usize) -> Vec<String> {
        crate::postal::scan(gray, width, height, effort, crate::postal::MASK)
    }

    #[test]
    fn decodes_zint_symbols() {
        for (dump, text) in [
            (INTERNATIONAL, "1100000000000XY11     "),
            (BARCODE_C, "21B2254800659JW5O9QA6Y"),
            (BARCODE_L, "41038422416563762EF61AH8T "),
        ] {
            let bars = zint_bars(dump);
            assert_eq!(decode(&bars).as_deref(), Some(text));
            let flipped: Vec<Bar> = bars.iter().rev().map(|b| b.flipped()).collect();
            assert!(decode(&flipped).is_none());
        }
    }

    #[test]
    fn postcode_formats() {
        assert_eq!(postcode(0).as_deref(), Some("XY11     "));
        assert_eq!(postcode(1).as_deref(), Some("A0A0AA0A "));
        assert_eq!(postcode(5_408_000_000).as_deref(), Some("Z9Z9ZZ9Z "));
        assert_eq!(postcode(5_408_000_001).as_deref(), Some("AA00AA0A "));
        assert_eq!(postcode(205_504_000_001).as_deref(), Some("A00AA0A  "));
        assert_eq!(postcode(207_792_000_000).as_deref(), Some("Z999ZZ9Z "));
        assert_eq!(postcode(207_792_000_001), None);
    }

    #[test]
    fn corrects_misread_bars() {
        let bars = zint_bars(BARCODE_C);
        let text = decode(&bars);
        // Two wrong symbols whose parity still holds.
        let mut wrong = bars.clone();
        for at in [0, 1, 30, 31] {
            wrong[at] = Bar::new(!wrong[at].up(), !wrong[at].down());
        }
        assert_eq!(decode(&wrong), text);
        // Four symbols with a parity error each.
        let mut marked = bars.clone();
        for at in [3, 20, 40, 63] {
            marked[at] = Bar::new(!marked[at].up(), marked[at].down());
        }
        assert_eq!(decode(&marked), text);
        // Three wrong symbols without a parity error.
        for at in [45, 46] {
            wrong[at] = Bar::new(!wrong[at].up(), !wrong[at].down());
        }
        assert!(decode(&wrong).is_none());
    }

    #[test]
    fn reads_rendered_symbols() {
        for (dump, text) in [
            (BARCODE_C, "21B2254800659JW5O9QA6Y"),
            (BARCODE_L, "41038422416563762EF61AH8T "),
        ] {
            let bars = zint_bars(dump);
            for (module, degrees, blur, effort) in [
                (3., 0., 0, 0),
                (3., 15., 0, 0),
                (3., 90., 0, 0),
                (3., 180., 0, 0),
                (2., 0., 0, 1),
                (4., 20., 1, 1),
            ] {
                let (gray, width, height) = render(&bars, module, degrees, blur);
                assert_eq!(
                    scan(&gray, width, height, effort),
                    [text],
                    "module {module} angle {degrees} blur {blur} effort {effort}"
                );
            }
        }
    }

    #[test]
    fn ignores_plain_bars() {
        for n in [66, 78] {
            assert!(decode(&vec![Bar::Full; n]).is_none());
            assert!(decode(&vec![Bar::Tracker; n]).is_none());
        }
    }
}
