//! Independent GS1 `DataBar` Limited decoder (ISO/IEC 24724).
//!
//! A symbol is a one-module bar guard, a left data character, a check character, a
//! right data character and a space/bar guard pair: 73 modules from the first bar.
//! Data characters are seven odd and seven even elements (26 modules) whose width
//! ranks give a value below 2,013,571; the GTIN-13 value without its check digit is
//! `left * 2013571 + right`, so its indicator digit is 0 or 1. The check character
//! (18 modules) is one of 89 patterns selected by the weighted width sum mod 89.
//!
//! The group parameters and weights are the standard's; the 89 check patterns were
//! read from Zint 2.16 output (BSD-licensed encoder; 1,505 generated symbols gave
//! each check sum one pattern). The tests decode one Zint symbol per character
//! group. Width ranking and decoding here are project-owned.

use crate::Format;
use crate::multiformat::databar::{Character, Characters, check_sum, gtin, weights};
use crate::multiformat::databar_tables::LIMITED_CHECKS as CHECKS;
use crate::multiformat::linear::{Read, pattern_error};
use crate::multiformat::module_widths;
use crate::multiformat::syntax::Syntax;
use std::sync::OnceLock;

/// Value offset of a symbol linked to a GS1 Composite 2D component.
const LINKAGE: u64 = 2_015_133_531_096;
const CHARACTER_VALUES: u64 = 2_013_571;
/// Check-sum weights of the 28 data-character elements.
const WEIGHTS: [usize; 28] = weights(89);

fn characters() -> &'static Characters {
    static CHARACTERS: OnceLock<Characters> = OnceLock::new();
    CHARACTERS.get_or_init(|| {
        let groups = [
            (17, 6, [6538, 28]),
            (13, 5, [875, 728]),
            (9, 3, [28, 6454]),
            (15, 5, [2415, 203]),
            (11, 4, [203, 2408]),
            (19, 8, [17_094, 1]),
            (7, 1, [1, 16_632]),
        ];
        Characters::new([14, 26], &groups, 1, 1)
    })
}

/// The widest of `runs` over the narrowest.
fn spread(runs: &[f32]) -> f32 {
    let widest = runs.iter().copied().fold(0., f32::max);
    widest / runs.iter().copied().fold(f32::INFINITY, f32::min)
}

/// `DataBar` Limited runs starting at the guard bar `r[s]`.
pub fn decode(r: &[f32], s: usize) -> Option<Read> {
    let r = r.get(s..s + 45)?;
    // The check character ends with two unit elements, followed by the right
    // data character; the end guard is a unit space and bar. Those five unit
    // elements must agree before the symbol width is summed.
    let units = [r[0], r[27], r[28], r[43], r[44]];
    if spread(&units) > 1.65 / 0.35 {
        return None;
    }
    let module = r.iter().sum::<f32>() / 73.;
    if units.iter().any(|run| (run - module).abs() > module * 0.65) {
        return None;
    }
    let check: [u8; 14] = module_widths(&r[15..], 18, 3)?;
    let packed = check.iter().fold(0, |all, &w| (all << 4) | u64::from(w));
    let check_value = CHECKS.iter().position(|&c| c == packed)?;
    let check_error = pattern_error(&r[15..], &check);
    if check_error >= 0.22 {
        return None;
    }
    let left: Character<14> = characters().read(&r[1..])?;
    let right: Character<14> = characters().read(&r[29..])?;
    let sum = check_sum(&left.widths, &WEIGHTS) + check_sum(&right.widths, &WEIGHTS[14..]);
    if sum % 89 != check_value {
        return None;
    }
    // The three characters share one module width.
    let module = |from: usize, units: f32| r[from..from + 14].iter().sum::<f32>() / units;
    if spread(&[module(1, 26.), module(15, 18.), module(29, 26.)]) > 1.3 {
        return None;
    }
    // A linear component of a GS1 Composite carries the linkage flag as an
    // offset (ISO/IEC 24724); like the other DataBar readers, report the GTIN
    // alone and keep the flag for composite pairing.
    let value = left.value as u64 * CHARACTER_VALUES + right.value as u64;
    let linked = value >= LINKAGE;
    let value = if linked { value - LINKAGE } else { value };
    if value >= 2_000_000_000_000 {
        return None;
    }
    let error = (left.error + right.error + check_error) / 3.;
    Some(Read {
        syntax: Syntax::Gs1,
        linked,
        ..Read::new(Format::DataBarLimited, gtin(value), [s, s + 45], error)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Zint 2.16 `-b 30` symbols: the 13 digits and the element widths from the
    /// first bar, one per character group of the right data character.
    const SYMBOLS: [(&str, &str); 7] = [
        (
            "0000000091532",
            "111111111116163111111211123112131113121511311",
        ),
        (
            "0368622930963",
            "111111111133452121111121131112211111332312311",
        ),
        (
            "1999476913420",
            "124211212121115121111113112111111311111161611",
        ),
        (
            "0000001245898",
            "111111111116163111111123112112123111111424211",
        ),
        (
            "0368624164832",
            "111111111133452111211211122111231151312212111",
        ),
        (
            "1999477991392",
            "124211212121115111311211121112141312111116111",
        ),
        (
            "0000002005255",
            "111111111116163111111211123111214131113111511",
        ),
    ];

    fn runs(widths: &str) -> Vec<u8> {
        widths.bytes().map(|b| b - b'0').collect()
    }

    fn read(widths: &[u8], scale: f32) -> Option<Read> {
        let mut r = vec![12.];
        r.extend(widths.iter().map(|&w| f32::from(w) * scale));
        r.push(12.);
        decode(&r, 1)
    }

    #[test]
    fn reads_zint_symbols_of_every_group() {
        for (digits, widths) in SYMBOLS {
            let widths = runs(widths);
            assert_eq!(widths.len(), 45);
            for scale in [1., 2.5, 3.] {
                let found = read(&widths, scale).expect(digits);
                assert_eq!(found.text, gtin(digits.parse().unwrap()));
                assert_eq!(found.format, Format::DataBarLimited);
            }
        }
    }

    /// Zint 2.16 `-b DBAR_LTD_CC` linear rows: the linkage flag is dropped and
    /// the GTIN read alone.
    #[test]
    fn reads_composite_linear_components() {
        for (digits, widths) in [
            (
                "0112345678901",
                "112134131322111121112111131112113111122412411",
            ),
            (
                "1999999999999",
                "141611111115111121112112121111141133211142111",
            ),
            (
                "0000000000000",
                "111111111115254112111121122111111111111616311",
            ),
        ] {
            let found = read(&runs(widths), 2.).expect(digits);
            assert_eq!(found.text, gtin(digits.parse().unwrap()));
            assert!(found.linked);
        }
    }

    #[test]
    fn rejects_damaged_check_sums() {
        for (_, widths) in SYMBOLS {
            let widths = runs(widths);
            for i in 1..43 {
                // Moving a module between neighbours inside a character keeps the sums.
                if widths[i] < 2 || i == 14 || i == 28 {
                    continue;
                }
                let mut damaged = widths.clone();
                damaged[i] -= 1;
                damaged[i + 1] += 1;
                if let Some(found) = read(&damaged, 2.) {
                    panic!("element {i} read as {}", found.text);
                }
            }
        }
    }

    #[test]
    fn check_patterns_are_unique_and_eighteen_modules() {
        for (i, &a) in CHECKS.iter().enumerate() {
            assert_eq!((0..14).map(|k| a >> (4 * k) & 15).sum::<u64>(), 18);
            assert!(CHECKS[i + 1..].iter().all(|&b| b != a));
        }
    }

    #[test]
    fn characters_have_all_values() {
        assert_eq!(characters().all::<14>().count() as u64, CHARACTER_VALUES);
    }
}
