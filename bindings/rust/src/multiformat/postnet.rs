//! POSTNET and PLANET: USPS two-state codes of tall and short bars, the short
//! ones aligned with the tall ones at the bottom. A tall frame bar starts and
//! ends the symbol; between them each digit is five bars, two of them tall in
//! POSTNET and two short in PLANET, and a check digit makes the digit sum a
//! multiple of ten.
//!
//! POSTNET reads 5, 9 or 11 digits and PLANET 11 or 13, the lengths USPS
//! prints. Both read 11 digits, but a POSTNET digit has two tall bars and a
//! PLANET digit three, so the bar pattern tells them apart. The short bars give
//! the reading direction, so a symbol reads one way only.
//!
//! The text is the digits and the check digit.
use crate::multiformat::four_state::Bar;

/// Tall bars per digit, the first bar highest (POSTNET; PLANET inverts them).
const TALL: [u8; 10] = [
    0b11000, 0b00011, 0b00101, 0b00110, 0b01001, 0b01010, 0b01100, 0b10001, 0b10010, 0b10100,
];

/// POSTNET text of `bars` in reading order, or `None`.
#[must_use]
pub fn decode_postnet(bars: &[Bar]) -> Option<String> {
    decode(bars, false, &[5, 9, 11])
}

/// PLANET text of `bars` in reading order, or `None`.
#[must_use]
pub fn decode_planet(bars: &[Bar]) -> Option<String> {
    decode(bars, true, &[11, 13])
}

fn decode(bars: &[Bar], planet: bool, lengths: &[usize]) -> Option<String> {
    let n = bars.len().checked_sub(2)?;
    if n % 5 != 0
        || !(n / 5)
            .checked_sub(1)
            .is_some_and(|digits| lengths.contains(&digits))
    {
        return None;
    }
    let tall = |bar: Bar| match bar {
        Bar::Full => Some(true),
        Bar::Descender => Some(false),
        _ => None,
    };
    if !tall(bars[0])? || !tall(bars[bars.len() - 1])? {
        return None;
    }
    let mut text = String::with_capacity(n / 5);
    let mut sum = 0;
    for group in bars[1..=n].as_chunks::<5>().0 {
        let mut pattern = 0u8;
        for &bar in group {
            pattern = pattern << 1 | u8::from(tall(bar)? != planet);
        }
        let digit = TALL.iter().position(|&p| p == pattern)?;
        sum += digit;
        text.push(char::from(b'0' + u8::try_from(digit).ok()?));
    }
    (sum % 10 == 0).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::formats::{PLANET, POSTNET};
    use crate::multiformat::four_state::testing::{render, render_on_paper};

    /// Bars of a Zint 2.16 `--dump` of POSTNET or PLANET: tall row, then all bars.
    fn zint_bars(dump: [&str; 2]) -> Vec<Bar> {
        let bits = dump.map(|row| {
            row.chars()
                .filter_map(|c| c.to_digit(16))
                .flat_map(|v| (0..4).rev().map(move |b| v >> b & 1 == 1))
                .collect::<Vec<_>>()
        });
        (0..bits[1].len())
            .step_by(2)
            .filter(|&i| bits[1][i])
            .map(|i| Bar::new(bits[0][i], true))
            .collect()
    }

    // zint --barcode=POSTNET -d 123456789 --dump
    const ZIP9: [&str; 2] = [
        "80 A0 88 28 20 88 82 82 02 82 22 02 22",
        "AA AA AA AA AA AA AA AA AA AA AA AA AA",
    ];
    // zint --barcode=POSTNET -d 12345678901 --dump
    const ZIP11: [&str; 2] = [
        "80 A0 88 28 20 88 82 82 02 82 22 0A 00 0A 20 A",
        "AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA A",
    ];
    // zint --barcode=PLANET -d 12345678901 --dump
    const PLANET11: [&str; 2] = [
        "AA 0A 22 82 8A 22 28 28 A8 28 88 A0 AA A0 8A 2",
        "AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA A",
    ];
    // zint --barcode=PLANET -d 1234567890123 --dump
    const PLANET13: [&str; 2] = [
        "AA 0A 22 82 8A 22 28 28 A8 28 88 A0 AA A0 A2 28 22 2A",
        "AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA",
    ];
    // zint --barcode=POSTNET -d 12345 --dump
    const ZIP5: [&str; 2] = ["80 A0 88 28 20 88 82 22", "AA AA AA AA AA AA AA AA"];

    #[test]
    fn decodes_zint_symbols() {
        for (dump, postnet, planet) in [
            (ZIP5, Some("123455"), None),
            (ZIP9, Some("1234567895"), None),
            (ZIP11, Some("123456789014"), None),
            (PLANET11, None, Some("123456789014")),
            (PLANET13, None, Some("12345678901239")),
        ] {
            let bars = zint_bars(dump);
            assert_eq!(decode_postnet(&bars).as_deref(), postnet);
            assert_eq!(decode_planet(&bars).as_deref(), planet);
            // Upside down, short bars hang from the top.
            let flipped: Vec<Bar> = bars.iter().rev().map(|b| b.flipped()).collect();
            assert!(decode_postnet(&flipped).is_none() && decode_planet(&flipped).is_none());
        }
    }

    #[test]
    fn rejects_a_wrong_check_digit() {
        let mut bars = zint_bars(ZIP9);
        // Swap the check digit's first two bars: 5 (01010) becomes 8 (10010).
        bars.swap(46, 47);
        assert!(decode_postnet(&bars).is_none());
    }

    #[test]
    fn reads_merged_bars_from_gray_levels() {
        // Bars a module or so wide, blurred or turned, merge in every threshold image.
        for (dump, bit, text) in [
            (ZIP9, POSTNET, "1234567895"),
            (PLANET13, PLANET, "12345678901239"),
        ] {
            let bars = zint_bars(dump);
            for (module, degrees, blur) in
                [(1., 10., 1), (1.25, 35., 2), (1.5, 0., 2), (1.25, 10., 0)]
            {
                let (gray, width, height) = render_on_paper(&bars, module, degrees, blur);
                let scan = |mask| crate::multiformat::postal::scan(&gray, width, height, 1, mask);
                let label = format!("{text} module {module} angle {degrees} blur {blur}");
                assert_eq!(scan(bit), [text], "{label}");
                assert!(
                    scan(crate::multiformat::postal::MASK & !bit).is_empty(),
                    "{label}"
                );
            }
        }
    }

    #[test]
    fn reads_rendered_symbols_only_when_selected() {
        for (dump, bit, text) in [
            (ZIP9, POSTNET, "1234567895"),
            (ZIP11, POSTNET, "123456789014"),
            (PLANET13, PLANET, "12345678901239"),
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
                let scan =
                    |mask| crate::multiformat::postal::scan(&gray, width, height, effort, mask);
                let label = format!("{text} module {module} angle {degrees} blur {blur}");
                assert_eq!(scan(bit), [text], "{label}");
                assert_eq!(scan(crate::multiformat::postal::MASK), [text], "{label}");
                assert!(
                    scan(crate::multiformat::postal::MASK & !bit).is_empty(),
                    "{label}"
                );
            }
        }
    }
}
