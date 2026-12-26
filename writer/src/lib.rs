//! Barcode writer for every format the Tapirscan reader reads.
//!
//! [`encode`] turns a payload into a format-independent [`Symbol`]: a module
//! matrix (2D and stacked codes), bar widths (linear codes), four-state bars
//! (postal codes) or a hexagon grid (`MaxiCode`), plus the human-readable text
//! and the required quiet zone. [`render`] draws a symbol at an exact number of
//! pixels per module into a gray or RGBA buffer, and [`svg`] writes it as SVG.
//!
//! With the `augment` feature, [`augment`] places symbols on a canvas with seeded
//! geometric and photometric distortions and returns ground truth for each:
//! payload, format, corner polygon and the smallest effective module size.
//!
//! ```
//! use tapirscan_write::{encode, render, Format, Options, RenderOptions};
//!
//! let symbol = encode(Format::QrCode, b"https://example.com", &Options::default()).unwrap();
//! let mut drawing = RenderOptions::default();
//! drawing.module_size = Some(4.0);
//! let image = render::gray(&symbol, &drawing).unwrap();
//! assert_eq!(image.width, (symbol.width() as usize + 8) * 4);
//! ```

// Pixel and geometry code reads best with x, y, u, v, w, h as in the formulas.
#![allow(clippy::many_single_char_names)]

mod bits;
mod font;
mod format;
mod format_registry;
mod gf;
mod gs1;
mod hrt;
mod options;
mod style;
mod style_draw;
mod symbol;

// Tables the writer shares with the reader.
#[path = "../../bindings/rust/src/multiformat/databar_tables.rs"]
mod databar_tables;
#[path = "../../bindings/rust/src/multiformat/han_xin_tables.rs"]
mod han_xin_tables;
#[path = "../../bindings/rust/src/multiformat/linear_tables.rs"]
mod linear_tables;
#[path = "../../bindings/rust/src/multiformat/maxicode_tables.rs"]
mod maxicode_tables;
#[path = "../../bindings/rust/src/multiformat/postal_tables.rs"]
mod postal_tables;
#[path = "../../bindings/rust/src/multiformat/qr_tables.rs"]
mod qr_tables;
#[path = "../../bindings/rust/src/multiformat/rmqr_tables.rs"]
mod rmqr_tables;

pub mod payload;
pub mod png;
pub mod render;
pub mod svg;

mod aztec;
mod codabar;
mod code11;
mod code128;
mod code39;
mod code93;
mod composite;
mod databar;
mod datamatrix;
mod dotcode;
mod dxfilmedge;
mod ean;
mod hanxin;
mod itf;
mod mailmark;
mod maxicode;
mod msi;
mod pdf417;
mod pharmacode;
mod postal;
mod qr;
mod telepen;
mod two_of_five;
mod variant;

#[cfg(feature = "augment")]
pub mod augment;

pub use format_registry::Format;
pub use options::{Options, Shape, StructuredAppend};
pub use render::{Image, Padding, RenderOptions};
pub use style::{EyeShape, Logo, ModuleShape, Style};
pub use symbol::{
    BitMatrix, DOT_FILL, FourState, FourStateBar, Linear, QrInfo, QuietZone, Symbol, SymbolKind,
};
pub use variant::Variant;

/// Encoding failure.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The payload contains characters or a length the format cannot encode.
    InvalidData(String),
    /// The payload does not fit the largest symbol allowed by the options.
    DataTooLong,
    /// An option is out of range or does not apply to the format.
    InvalidOption(String),
}

impl Error {
    /// Stable machine-readable code, the same one the JavaScript and Python
    /// bindings report: `invalid_data`, `data_too_long` or `invalid_option`.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidData(_) => "invalid_data",
            Self::DataTooLong => "data_too_long",
            Self::InvalidOption(_) => "invalid_option",
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidData(m) => write!(f, "invalid data: {m}"),
            Self::DataTooLong => f.write_str("data too long for the symbol"),
            Self::InvalidOption(m) => write!(f, "invalid option: {m}"),
        }
    }
}

impl std::error::Error for Error {}

/// Result of an encoder.
pub type Result<T> = std::result::Result<T, Error>;

/// Encode `data` as `format`. Text formats expect ASCII (or their documented
/// character set); 2D formats encode arbitrary bytes.
///
/// # Errors
///
/// Returns [`Error::InvalidData`] for characters or lengths the format cannot
/// carry, [`Error::DataTooLong`] when it does not fit, and
/// [`Error::InvalidOption`] for out-of-range options.
pub fn encode(format: Format, data: &[u8], options: &Options) -> Result<Symbol> {
    options::check(format, options)?;
    if options.gs1_strict {
        gs1::validate(data)?;
        if let Some(component) = &options.composite {
            gs1::validate(component.as_bytes())?;
        }
    }
    let mut symbol = match options.variant {
        Some(v) => variant::encode(v, format, data, options)?,
        None => encode_plain(format, data, options)?,
    };
    hrt::variant(&mut symbol);
    let bearer = options.bearer.unwrap_or(match options.variant {
        Some(Variant::Itf14) => 5,
        _ => 0,
    });
    if bearer > 0 {
        variant::bearer_box(&mut symbol, bearer);
    }
    Ok(symbol)
}

/// Encode with checked options, without the variant rules or bearer box.
pub(crate) fn encode_plain(format: Format, data: &[u8], options: &Options) -> Result<Symbol> {
    if options.composite.is_some() {
        return finish(
            format,
            composite::encode(format, data, options)?,
            data,
            options,
        );
    }
    let encoded = match format {
        Format::Ean13 | Format::Upca | Format::Ean8 | Format::Upce => {
            ean::encode(format, data, options)?
        }
        Format::Code128 => code128::encode(data, options)?,
        Format::Code39 | Format::Code39Extended | Format::Code32 | Format::Pzn => {
            code39::encode(format, data, options)?
        }
        Format::Code93 => code93::encode(data, options)?,
        Format::Itf => itf::encode(data, options)?,
        Format::Codabar => codabar::encode(data, options)?,
        Format::MsiPlessey => msi::encode(data, options)?,
        Format::Industrial25 | Format::Iata25 | Format::Matrix25 | Format::Datalogic25 => {
            two_of_five::encode(format, data, options)?
        }
        Format::Pharmacode => pharmacode::encode(data, options)?,
        Format::Telepen | Format::TelepenNumeric => telepen::encode(format, data, options)?,
        Format::DataBar | Format::DataBarLimited | Format::DataBarExpanded => {
            databar::encode(format, data, options)?
        }
        Format::QrCode | Format::MicroQrCode | Format::RmQrCode => {
            qr::encode(format, data, options)?
        }
        Format::DataMatrix => datamatrix::encode(data, options)?,
        Format::Pdf417 | Format::MicroPdf417 => pdf417::encode(format, data, options)?,
        Format::Aztec => aztec::encode(data, options)?,
        Format::MaxiCode => maxicode::encode(data, options)?,
        Format::HanXin => hanxin::encode(data, options)?,
        Format::Rm4scc
        | Format::Kix
        | Format::AustraliaPost
        | Format::JapanPost
        | Format::IntelligentMail
        | Format::KoreaPost
        | Format::Postnet
        | Format::Planet => postal::encode(format, data, options)?,
        Format::DotCode => dotcode::encode(data, options)?,
        Format::Mailmark => mailmark::encode(data, options)?,
        Format::Code11 => code11::encode(data, options)?,
        Format::DxFilmEdge => dxfilmedge::encode(data, options)?,
    };
    finish(format, encoded, data, options)
}

/// Add the common [`Symbol`] fields to the output of an encoder.
fn finish(format: Format, (kind, text): Encoded, data: &[u8], options: &Options) -> Result<Symbol> {
    let mut symbol = Symbol::new(format, kind, text);
    if options.gs1 {
        // A reader returns the element strings without their brackets.
        symbol.text = String::from_utf8_lossy(&gs1::parse(data)?).into_owned();
    }
    hrt::complete(&mut symbol, data, options);
    Ok(symbol)
}

/// Encode a UTF-8 string; see [`encode`].
///
/// Non-ASCII text is written with its character set declared, so that readers
/// do not have to guess it. Formats whose standard has ECIs (see
/// [`Options::eci`]) start with ECI 26 (UTF-8) unless `eci` is set,
/// `multibyte` or `gs1` is on, or a `variant` or `composite` is chosen. Code
/// 128 has no ECI: the text is written as ISO 8859-1 through the standard FNC4
/// extension, and a character outside Latin-1 is an error. ASCII text is encoded
/// as [`encode`] does; pass bytes to [`encode`] to control the bytes yourself.
///
/// # Errors
///
/// As [`encode`]; also [`Error::InvalidData`] for a character Code 128 cannot
/// carry.
pub fn encode_str(format: Format, text: &str, options: &Options) -> Result<Symbol> {
    let plain =
        text.is_ascii() || options.variant.is_some() || options.composite.is_some() || options.gs1;
    if plain {
        return encode(format, text.as_bytes(), options);
    }
    if format == Format::Code128 {
        let latin1 = text
            .chars()
            .map(|c| {
                u8::try_from(u32::from(c)).map_err(|_| {
                    Error::InvalidData(format!(
                        "Code 128 carries ISO 8859-1 only; {c:?} (U+{:04X}) cannot be written",
                        u32::from(c)
                    ))
                })
            })
            .collect::<Result<Vec<u8>>>()?;
        return encode(format, &latin1, options);
    }
    if options::takes_eci(format) && options.eci.is_none() && !options.multibyte {
        let utf8 = Options {
            eci: Some(26),
            ..options.clone()
        };
        return encode(format, text.as_bytes(), &utf8);
    }
    encode(format, text.as_bytes(), options)
}

/// Output of a format encoder before the common [`Symbol`] fields are added.
pub(crate) type Encoded = (SymbolKind, String);

pub(crate) fn ascii(data: &[u8], what: &str) -> Result<String> {
    if data.is_ascii() {
        Ok(String::from_utf8_lossy(data).into_owned())
    } else {
        Err(Error::InvalidData(format!("{what} accepts ASCII only")))
    }
}

pub(crate) fn digits(data: &[u8], what: &str) -> Result<Vec<u8>> {
    if data.iter().all(u8::is_ascii_digit) {
        Ok(data.iter().map(|d| d - b'0').collect())
    } else {
        Err(Error::InvalidData(format!("{what} accepts digits only")))
    }
}

#[cfg(test)]
mod text_tests {
    use super::*;

    const ECI: [Format; 9] = [
        Format::QrCode,
        Format::RmQrCode,
        Format::DataMatrix,
        Format::Pdf417,
        Format::MicroPdf417,
        Format::Aztec,
        Format::MaxiCode,
        Format::HanXin,
        Format::DotCode,
    ];

    fn with_eci(eci: u32) -> Options {
        Options {
            eci: Some(eci),
            ..Options::default()
        }
    }

    #[test]
    fn non_ascii_text_gets_eci_26_and_nothing_else_changes() {
        let plain = Options::default();
        for f in ECI {
            let text = "café";
            let bytes = text.as_bytes();
            assert_eq!(
                encode_str(f, text, &plain),
                encode(f, bytes, &with_eci(26)),
                "{f:?}"
            );
            // Bytes and ASCII text are written as given.
            assert_ne!(
                encode(f, bytes, &plain),
                encode(f, bytes, &with_eci(26)),
                "{f:?}"
            );
            assert_eq!(
                encode_str(f, "CAFE 1", &plain),
                encode(f, b"CAFE 1", &plain),
                "{f:?}"
            );
            // An explicit ECI wins.
            assert_eq!(
                encode_str(f, text, &with_eci(3)),
                encode(f, bytes, &with_eci(3)),
                "{f:?}"
            );
        }
    }

    #[test]
    fn multibyte_and_variants_keep_their_character_set() {
        let multibyte = Options {
            multibyte: true,
            ..Options::default()
        };
        for f in [Format::QrCode, Format::RmQrCode, Format::HanXin] {
            let text = "日本";
            assert_eq!(
                encode_str(f, text, &multibyte),
                encode(f, text.as_bytes(), &multibyte),
                "{f:?}"
            );
        }
        let epc = Options {
            variant: Some(Variant::EpcQr),
            ..Options::default()
        };
        let text = "BCD\n002\n1\nSCT\n\nMüller\nDE89370400440532013000";
        assert_eq!(
            encode_str(Format::QrCode, text, &epc),
            encode(Format::QrCode, text.as_bytes(), &epc)
        );
    }

    #[test]
    fn code128_text_is_latin1() {
        let o = Options::default();
        let text = encode_str(Format::Code128, "café", &o).unwrap();
        let bytes = encode(Format::Code128, b"caf\xe9", &o).unwrap();
        assert_eq!(text, bytes);
        assert_eq!(text.text, "café");
        assert_eq!(text.printed, "café");
        let error = encode_str(Format::Code128, "5 €", &o).unwrap_err();
        assert!(
            matches!(&error, Error::InvalidData(m) if m.contains("U+20AC")),
            "{error}"
        );
    }

    #[test]
    fn formats_without_eci_are_unchanged() {
        let o = Options::default();
        assert_eq!(
            encode_str(Format::MicroQrCode, "é", &o),
            encode(Format::MicroQrCode, "é".as_bytes(), &o)
        );
        assert_eq!(
            encode_str(Format::Code39, "é", &o),
            encode(Format::Code39, "é".as_bytes(), &o)
        );
    }
}
