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
#[path = "../../multiformat/src/databar_tables.rs"]
mod databar_tables;
#[path = "../../multiformat/src/han_xin_tables.rs"]
mod han_xin_tables;
#[path = "../../multiformat/src/linear_tables.rs"]
mod linear_tables;
#[path = "../../multiformat/src/maxicode_tables.rs"]
mod maxicode_tables;
#[path = "../../multiformat/src/postal_tables.rs"]
mod postal_tables;
#[path = "../../multiformat/src/qr_tables.rs"]
mod qr_tables;
#[path = "../../multiformat/src/rmqr_tables.rs"]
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
        let (kind, text) = composite::encode(format, data, options)?;
        let mut symbol = Symbol::new(format, kind, text);
        hrt::complete(&mut symbol, data, options);
        return Ok(symbol);
    }
    let kind_text = match format {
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
    let (kind, text) = kind_text;
    let mut symbol = Symbol::new(format, kind, text);
    hrt::complete(&mut symbol, data, options);
    Ok(symbol)
}

/// Encode a UTF-8 string; see [`encode`].
///
/// # Errors
///
/// As [`encode`].
pub fn encode_str(format: Format, text: &str, options: &Options) -> Result<Symbol> {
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
