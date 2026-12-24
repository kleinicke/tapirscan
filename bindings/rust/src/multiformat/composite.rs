//! GS1 Composite (ISO/IEC 24723): the 2D component's data and the combined
//! element string of a linear symbol and its component.
//!
//! The component is a CC-A (a MicroPDF417-like symbol with its own sizes,
//! read in [`crate::micro_pdf417_detect`]), a CC-B (`MicroPDF417` whose data
//! starts with codeword 920) or a CC-C (PDF417 likewise). All three carry one
//! bit stream: CC-A packs it base 928 into its codewords, CC-B and CC-C carry
//! it as bytes. The stream holds the element strings in the same general
//! purpose encodation as `DataBar` Expanded, after a short method prefix.
//!
//! The text is the raw element string with GS (29) between fields that need
//! one, as `DataBar` Expanded and GS1-128 report it; the linear part comes first.

use crate::Format;
use crate::multiformat::bit_reader::Bits;
use crate::multiformat::expanded::{general, general_from};
use crate::multiformat::gs1::{ai_length, predefined_length};
use crate::multiformat::linear;

/// Codeword that marks a PDF417 or `MicroPDF417` symbol as a CC-B or CC-C.
pub const COMPONENT_MARKER: usize = 920;

/// The bit stream of CC-A data codewords: each group of up to seven
/// codewords is a base-928 number of `10 * m - 1` bits.
pub fn bits_from_base928(words: &[usize]) -> Option<Vec<bool>> {
    let mut out = Vec::with_capacity(words.len() * 10);
    for group in words.chunks(7) {
        let mut value = 0u128;
        for &w in group {
            if w >= 928 {
                return None;
            }
            value = value * 928 + w as u128;
        }
        let bits = 10 * group.len() - 1;
        if value >> bits != 0 {
            return None;
        }
        out.extend((0..bits).rev().map(|i| (value >> i) & 1 != 0));
    }
    Some(out)
}

/// The bit stream of CC-B and CC-C data bytes, most significant bit first.
pub fn bits_from_bytes(bytes: &[u8]) -> Vec<bool> {
    bytes
        .iter()
        .flat_map(|&b| (0..8).rev().map(move |i| (b >> i) & 1 != 0))
        .collect()
}

/// The element string of a component's bit stream, or `None` for an invalid
/// stream. A separator returns the general field to numeric encodation, as ISO
/// and GS1 specify.
pub fn payload(data: &[bool]) -> Option<String> {
    let mut bits = Bits::new(data);
    if bits.take(1)? == 0 {
        return general(&mut bits, true, true);
    }
    if bits.take(1)? == 1 {
        return ninety(&mut bits);
    }
    if bits.peek(2)? == 3 {
        bits.take(2)?;
        return Some(format!("10{}", general(&mut bits, true, true)?));
    }
    let packed_date = bits.take(16)?;
    let ai = if bits.take(1)? == 0 { 11 } else { 17 };
    let (year, month, day) = (
        packed_date / 384,
        (packed_date / 32) % 12 + 1,
        packed_date % 32,
    );
    if year > 99 || day > 31 {
        return None;
    }
    let rest = general(&mut bits, true, true)?;
    let lot = match rest.strip_prefix('\u{1d}') {
        Some(rest) => rest.to_owned(),
        None if rest.is_empty() => rest,
        None => format!("10{rest}"),
    };
    Some(format!("{ai}{year:02}{month:02}{day:02}{lot}"))
}

/// The element string of a stream which starts with a compacted AI 90: its
/// digits and first letter, then the rest of its value in alpha, numeric or
/// alphanumeric encodation, where the AI of the next field may be left out.
fn ninety(bits: &mut Bits<'_>) -> Option<String> {
    // `0`, `10` or `11`, first for the encodation and then for the next AI.
    let mut choice = || -> Option<usize> {
        Some(match bits.take(1)? {
            0 => 0,
            _ => 1 + bits.take(1)?,
        })
    };
    let encodation = [
        Encodation::Alphanumeric,
        Encodation::Numeric,
        Encodation::Alpha,
    ][choice()?];
    let next_ai = ["", "21", "8004"][choice()?];
    let short = bits.take(5)?;
    let (number, letter) = if short < 31 {
        (short, *b"BDHIJKLNPQRSTVWZ".get(bits.take(4)?)?)
    } else {
        let number = bits.take(10)?;
        let letter = u8::try_from(bits.take(5)?).ok().filter(|&l| l < 26)?;
        (number, b'A' + letter)
    };
    if number > 999 {
        return None;
    }
    let mut out = String::from("90");
    if number > 0 {
        out.push_str(&number.to_string());
    }
    out.push(char::from(letter));
    if let Encodation::Alpha = encodation {
        // Letters take five bits, digits six; 31 ends the field.
        while let Some(value) = bits.peek(5) {
            if value == 31 {
                bits.take(5)?;
                out.push('\u{1d}');
                break;
            }
            let character = if value < 26 {
                b'A' + u8::try_from(bits.take(5)?).ok()?
            } else {
                b'0' + u8::try_from(bits.take(6)?.checked_sub(52)?).ok()?
            };
            out.push(char::from(character));
        }
    }
    let alphanumeric = matches!(encodation, Encodation::Alphanumeric);
    let rest = general_from(bits, alphanumeric, true, true)?;
    if next_ai.is_empty() {
        out.push_str(&rest);
        if out.ends_with('\u{1d}') {
            out.pop();
        }
    } else if let Encodation::Alpha = encodation {
        if !out.ends_with('\u{1d}') || rest.is_empty() {
            return None;
        }
        out.push_str(next_ai);
        out.push_str(&rest);
    } else {
        let (value, following) = rest.split_once('\u{1d}')?;
        out.push_str(value);
        out.push('\u{1d}');
        out.push_str(next_ai);
        out.push_str(following);
    }
    Some(out)
}

/// How the value of a compacted AI 90 continues after its first letter.
#[derive(Clone, Copy)]
enum Encodation {
    Alpha,
    Numeric,
    Alphanumeric,
}

/// The element string of a CC-B or CC-C component's data bytes.
pub(crate) fn component_text(bytes: &[u8]) -> Option<String> {
    payload(&bits_from_bytes(bytes))
}

/// Whether the element string `text` ends in a field of predefined length,
/// after which the next field needs no GS.
fn ends_predefined(text: &str) -> bool {
    fields(text) == Some(true)
}

/// Whether the last field of a well-formed element string `text` has a
/// predefined length, or `None` when `text` does not split into fields.
fn fields(text: &str) -> Option<bool> {
    let bytes = text.as_bytes();
    let mut at = 0;
    let mut last_predefined = false;
    while at < bytes.len() {
        if bytes[at] == 29 {
            at += 1;
            continue;
        }
        let ai = ai_length(&bytes[at..])?;
        let code = &bytes[at..at + ai];
        at += ai;
        if let Some(length) = predefined_length(code) {
            at += length;
            last_predefined = true;
        } else {
            at += bytes[at..]
                .iter()
                .position(|&b| b == 29)
                .unwrap_or(bytes.len() - at);
            last_predefined = false;
        }
    }
    (at == bytes.len()).then_some(last_predefined)
}

/// The element string of a linear GS1 symbol's text, or `None` for formats
/// that cannot carry a composite component.
pub fn linear_element_string(format: Format, text: &str) -> Option<String> {
    let digits = |n: usize| text.len() == n && text.bytes().all(|b| b.is_ascii_digit());
    match format {
        Format::Ean13 if digits(13) => Some(format!("010{text}")),
        Format::Upca if digits(12) => Some(format!("0100{text}")),
        Format::Ean8 if digits(8) => Some(format!("01000000{text}")),
        Format::Upce if digits(8) => {
            let d: Vec<u8> = text.bytes().map(|b| b - b'0').collect();
            let upca: String = linear::expand_upce(&d)
                .iter()
                .map(|&d| char::from(b'0' + d))
                .collect();
            Some(format!("0100{upca}"))
        }
        Format::DataBar | Format::DataBarLimited | Format::DataBarExpanded | Format::Code128 => {
            Some(text.to_owned())
        }
        _ => None,
    }
}

/// The combined element string of a linear symbol's element string and its
/// component's, with a GS between them unless the linear part ends in a field
/// of predefined length.
pub fn combine(linear: &str, component: &str) -> String {
    if ends_predefined(linear) {
        format!("{linear}{component}")
    } else {
        format!("{linear}\u{1d}{component}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::pdf417;

    /// CC-A data codewords (error correction removed) of Zint symbols
    /// `zint --barcode=EANX_CC --mode=1 --primary=331234567890 -d DATA`.
    const ZINT_CC_A: [(&str, &[usize]); 7] = [
        ("[21]A12345678", &[112, 29, 500, 209, 407, 98, 456, 132]),
        (
            "[10]ABC123[21]x/y",
            &[637, 227, 705, 925, 150, 881, 495, 449, 97, 785, 112],
        ),
        (
            "[17]260412[10]LOT7",
            &[497, 649, 399, 559, 239, 452, 417, 16],
        ),
        ("[11]251231", &[497, 291, 133, 583, 908, 781, 752, 264]),
        ("[10]123456", &[645, 44, 758, 891, 473, 497, 740, 66]),
        ("[99]1234-abcd", &[419, 367, 176, 456, 525, 569, 818, 33]),
        ("[17]260412[21]AB", &[497, 650, 830, 151, 342, 46, 848, 264]),
    ];

    /// Raw element string of Zint's bracketed input.
    fn raw(input: &str) -> String {
        let mut out = String::new();
        for field in input.split('[').skip(1) {
            let (ai, data) = field.split_once(']').unwrap();
            if !out.is_empty() && !ends_predefined(&out) {
                out.push('\u{1d}');
            }
            out.push_str(ai);
            out.push_str(data);
        }
        out
    }

    #[test]
    fn decodes_zint_cc_a_data() {
        for (input, words) in ZINT_CC_A {
            let bits = bits_from_base928(words).unwrap();
            assert_eq!(
                payload(&bits).as_deref(),
                Some(raw(input).as_str()),
                "{input}"
            );
        }
    }

    #[test]
    fn decodes_compacted_ai_90() {
        // `zint --barcode=EANX_CC --mode=1 --verbose` prints the bit streams.
        for (input, stream) in [
            (
                "[90]26E[21]U2IKE",
                "111010111110000011010001000000011110000110100001111010001010101001000010000100",
            ),
            (
                "[90]12K345",
                "111000110001010101101100100100000010000100001000010000100001000010000100001000",
            ),
            (
                "[90]ABCDEFG12[21]XY",
                "111110111110000000000000000000100010000110010000101001101101011101101111100001\
                 101111110000010000100001000010",
            ),
            (
                "[90]7N/xCbb[8004]12345672",
                "110110011101111111100010011100011000010101101110110110111100101010101101100010\
                 110101110000001000010000100001",
            ),
            (
                "[90]100AB7[10]LOT",
                "110011111000110010000000100001011000111100100110000101011101110110011001000010",
            ),
        ] {
            let bits: Vec<bool> = stream
                .chars()
                .filter(|c| !c.is_whitespace())
                .map(|c| c == '1')
                .collect();
            assert_eq!(
                payload(&bits).as_deref(),
                Some(raw(input).as_str()),
                "{input}"
            );
        }
    }

    #[test]
    fn combines_with_the_linear_part() {
        let ean = linear_element_string(Format::Ean13, "3312345678903").unwrap();
        assert_eq!(ean, "0103312345678903");
        assert_eq!(
            combine(&ean, "10ABC"),
            "0103312345678903".to_owned() + "10ABC"
        );
        assert_eq!(
            combine("0103312345678903\u{1d}10LOT", "21X"),
            "0103312345678903\u{1d}10LOT\u{1d}21X"
        );
        assert_eq!(
            combine("01033123456789033103001234", "10X"),
            "0103312345678903310300123410X"
        );
        assert_eq!(
            linear_element_string(Format::Upce, "01234565").unwrap(),
            "0100012345000065"
        );
        assert_eq!(
            linear_element_string(Format::Ean8, "12345670").unwrap(),
            "0100000012345670"
        );
        assert_eq!(
            linear_element_string(Format::Upca, "012345678905").unwrap(),
            "0100012345678905"
        );
        assert!(linear_element_string(Format::QrCode, "x").is_none());
    }

    /// Byte compaction data of Zint's CC-B
    /// `zint --barcode=EANX_CC --mode=2 --primary=331234567890
    /// -d '[10]ABC123[21]X…[91]Y…'`, padded with `00100` to the end.
    #[test]
    fn decodes_zint_cc_b_data() {
        let data = [
            920, 901, 295, 717, 753, 485, 3, 327, 550, 181, 374, 847, 374, 481, 90, 694, 575, 374,
            481, 90, 584, 515, 238, 306, 139, 523, 775, 238, 306, 139, 523, 775, 238, 306, 139,
            523, 775, 238, 306, 139, 510, 26, 27, 610, 352, 885, 316, 221, 383, 123, 782, 732, 33,
            8,
        ];
        let bytes = pdf417::micro_payload(&data).unwrap().bytes;
        let expected = format!(
            "10ABC123\u{1d}21{}\u{1d}91{}",
            "X".repeat(20),
            "Y".repeat(30)
        );
        assert_eq!(component_text(&bytes), Some(expected));
    }
}
