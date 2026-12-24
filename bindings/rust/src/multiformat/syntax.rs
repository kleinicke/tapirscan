//! What a symbol declares about its text, and the symbology identifier that says so.

use crate::Format;
use crate::content::gs1_check_digit;
use crate::multiformat::code11;

/// What a symbol declares about its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Syntax {
    #[default]
    Plain,
    /// GS1 data: FNC1 in first position, or a format that holds nothing else.
    Gs1,
    /// Data of the application that a letter or two digits before the first FNC1 name.
    Application,
    /// The data of a Code 128 symbol without FNC1, in a `MicroPDF417` symbol.
    Code128,
    /// `MaxiCode` modes 2 and 3: the text starts with an address.
    Address,
    /// The number of an Aztec Rune.
    Rune,
    /// Telepen digit pairs only.
    Numeric,
    /// Telepen digit pairs, then ASCII.
    NumericThenAscii,
    /// Telepen ASCII, then digit pairs.
    AsciiThenNumeric,
}
impl Syntax {
    /// What the first FNC1 of a symbol declares behind `data`.
    pub fn after(data: &[u8]) -> Self {
        match data {
            [] => Self::Gs1,
            [letter] if letter.is_ascii_alphabetic() => Self::Application,
            [a, b] if a.is_ascii_digit() && b.is_ascii_digit() => Self::Application,
            _ => Self::Plain,
        }
    }

    /// The symbology identifier (ISO/IEC 15424) for the `text` of a symbol of `format`; `None`
    /// for formats that share the code for "other". The modifiers for ECI escape sequences
    /// never apply, because `text` is Unicode.
    pub fn identifier(self, format: Format, text: &str) -> Option<&'static str> {
        Some(match (format, self) {
            (Format::Code39, _) => "]A0",
            (Format::Code39Extended, _) => "]A4",
            (Format::Telepen | Format::TelepenNumeric, Self::Numeric) => "]B1",
            (Format::Telepen | Format::TelepenNumeric, Self::NumericThenAscii) => "]B2",
            (Format::Telepen | Format::TelepenNumeric, Self::AsciiThenNumeric) => "]B4",
            (Format::Telepen | Format::TelepenNumeric, _) => "]B0",
            (Format::Code128, Self::Gs1) => "]C1",
            (Format::Code128, Self::Application) => "]C2",
            (Format::Code128, _) => "]C0",
            (Format::DataMatrix, Self::Gs1) => "]d2",
            (Format::DataMatrix, Self::Application) => "]d3",
            (Format::DataMatrix, _) => "]d1",
            (Format::Ean13 | Format::Upca | Format::Upce, _) => "]E0",
            (Format::Ean8, _) => "]E4",
            (
                Format::DataBar
                | Format::DataBarExpanded
                | Format::DataBarLimited
                | Format::Gs1Composite,
                _,
            ) => "]e0",
            (Format::Codabar, _) => "]F0",
            (Format::Code93, _) => "]G0",
            (Format::Code11, _) if code11::two_check_digits(text) => "]H1",
            (Format::Code11, _) => "]H0",
            (Format::HanXin, _) => "]h0",
            // An ITF-14, whose check digit is verified here.
            (Format::Itf, _) if text.len() == 14 && gs1_check_digit(text) => "]I1",
            (Format::Itf, _) => "]I0",
            (Format::DotCode, Self::Gs1) => "]J1",
            (Format::DotCode, _) => "]J0",
            (Format::MicroPdf417, Self::Gs1) => "]L3",
            (Format::MicroPdf417, Self::Application) => "]L4",
            (Format::MicroPdf417, Self::Code128) => "]L5",
            (Format::Pdf417 | Format::MicroPdf417, _) => "]L2",
            (Format::MsiPlessey, _) => "]M0",
            (Format::QrCode | Format::MicroQrCode | Format::RmQrCode, Self::Gs1) => "]Q3",
            (Format::QrCode | Format::MicroQrCode | Format::RmQrCode, Self::Application) => "]Q5",
            (Format::QrCode | Format::MicroQrCode | Format::RmQrCode, _) => "]Q1",
            (Format::Iata25, _) => "]R0",
            (Format::Industrial25, _) => "]S0",
            (Format::MaxiCode, Self::Address) => "]U1",
            (Format::MaxiCode, _) => "]U0",
            (Format::Aztec, Self::Gs1) => "]z1",
            (Format::Aztec, Self::Application) => "]z2",
            (Format::Aztec, Self::Rune) => "]zC",
            (Format::Aztec, _) => "]z0",
            (
                Format::Code32
                | Format::Pzn
                | Format::Pharmacode
                | Format::Matrix25
                | Format::Datalogic25
                | Format::Rm4scc
                | Format::Kix
                | Format::AustraliaPost
                | Format::JapanPost
                | Format::IntelligentMail
                | Format::Mailmark
                | Format::KoreaPost
                | Format::Postnet
                | Format::Planet,
                _,
            ) => return None,
        })
    }
}
