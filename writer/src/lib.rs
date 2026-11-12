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
//! let image = render::gray(&symbol, &RenderOptions { module_size: 4.0, ..RenderOptions::default() });
//! assert_eq!(image.width, (symbol.width() as usize + 8) * 4);
//! ```

// Pixel and geometry code reads best with x, y, u, v, w, h as in the formulas.
#![allow(clippy::many_single_char_names)]

mod bits;
mod format;
mod gf;
mod gs1;
mod symbol;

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

pub use format::Format;
pub use render::{Image, RenderOptions};
pub use symbol::{
    BitMatrix, DOT_FILL, FourState, FourStateBar, Linear, QuietZone, Symbol, SymbolKind,
};
pub use variant::Variant;

/// Encoding failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The payload contains characters or a length the format cannot encode.
    InvalidData(String),
    /// The payload does not fit the largest symbol allowed by the options.
    DataTooLong,
    /// An option is out of range or does not apply to the format.
    InvalidOption(String),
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

/// Data Matrix symbol shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    /// Smallest square or rectangular symbol (square preferred on ties).
    #[default]
    Auto,
    /// Square symbols only.
    Square,
    /// Rectangular symbols only (including DMRE sizes when `dmre` is set).
    Rectangular,
}

/// Encoder options. Every field is optional; each format reads the ones that
/// apply to it and rejects values out of range. Fields a format does not use
/// are ignored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // independent format switches, not a state machine
pub struct Options {
    /// Error-correction level. QR/Micro QR/rMQR: 0=L, 1=M, 2=Q, 3=H. PDF417:
    /// 0-8 (`MicroPDF417` ignores it). Aztec: minimum percent of check words
    /// (default 23). Han Xin: 1-4. `MaxiCode`: ignored (mode decides).
    pub ecc: Option<u8>,
    /// Symbol size. QR: version 1-40. Micro QR: 1-4 (M1-M4). rMQR: index 0-31
    /// in the order of the standard's size table. Data Matrix: index into the
    /// size table (see [`datamatrix_sizes`]). Aztec: layers (1-4 compact, 1-32
    /// full); Han Xin: version 1-84. PDF417: number of rows (3-90).
    /// `DotCode`: number of columns (5-200).
    pub version: Option<u16>,
    /// QR/Micro QR/Han Xin mask pattern (`DotCode`: 0-7, 4-7 with corner
    /// dots); default picks the lowest penalty.
    pub mask: Option<u8>,
    /// PDF417 data columns (1-30), `MicroPDF417` columns (1-4), `DataBar`
    /// Expanded Stacked segments per row (2-20, even).
    pub columns: Option<u8>,
    /// Extended Channel Interpretation for QR, Data Matrix, PDF417, Aztec,
    /// `MaxiCode` and Han Xin. The payload bytes are written unchanged.
    pub eci: Option<u32>,
    /// Treat the payload as GS1 element strings written as `(01)09501101530003(17)250101`
    /// or with square brackets; the encoder inserts FNC1 where required.
    pub gs1: bool,
    /// Data Matrix shape.
    pub shape: Shape,
    /// Allow Data Matrix Rectangular Extended (ISO/IEC 21471) sizes.
    pub dmre: bool,
    /// Aztec: force compact (`Some(true)`) or full-range (`Some(false)`) symbols.
    pub compact: Option<bool>,
    /// `MaxiCode` mode 2-6 (default: 2 or 3 from the postcode, else 4).
    /// `DataBar`: 1 = stacked, 2 = stacked omnidirectional. Code 11: number
    /// of check digits (0-2, default 2).
    pub mode: Option<u8>,
    /// Add the optional check digit (Code 39 mod 43, ITF, Industrial/IATA/Matrix
    /// 2 of 5, Codabar mod 16). MSI Plessey always carries a mod-10 digit.
    pub check_digit: bool,
    /// Retail two- or five-digit supplement (EAN-2/EAN-5).
    pub add_on: Option<String>,
    /// Mark the symbol for reader initialization (QR does not support it).
    pub reader_init: bool,
    /// Structured append: (index starting at 1, total count, file id).
    /// `DotCode` takes 2-35 symbols and no id.
    pub structured_append: Option<(u8, u8, u16)>,
    /// `MaxiCode` modes 2/3 primary message: postcode, 3-digit country and
    /// 3-digit service class separated by spaces or commas, e.g. `152382802 840 001`.
    pub primary: Option<String>,
    /// Pack Shift JIS pairs in QR Kanji mode (QR, Micro QR, rMQR) and GB 18030
    /// characters in the Han Xin Chinese modes, like Zint's full multibyte
    /// option. Off by default because UTF-8 text also contains such byte
    /// pairs; ECI 20 (QR) and ECI 29/31/32 (Han Xin) turn it on.
    pub multibyte: bool,
    /// GS1 Composite: the 2D component's GS1 element string, printed as
    /// CC-A, CC-B or CC-C above the linear symbol. Applies to EAN-13, EAN-8,
    /// UPC-A, UPC-E, every `DataBar` and GS1-128 (`Code128` with `gs1`).
    pub composite: Option<String>,
    /// Composite component type: 1 = CC-A, 2 = CC-B, 3 = CC-C (GS1-128
    /// only). Default: the smallest of CC-A and CC-B that fits, then CC-C
    /// for GS1-128, as Zint does.
    pub composite_type: Option<u8>,
    /// Application variant of the format (ITF-14, HIBC, SSCC-18, UPNQR,
    /// ...): data rules, check digits and fixed options on top of the base
    /// symbology; see [`Variant`]. The symbol keeps the base format and
    /// records the variant in [`Symbol::variant`].
    pub variant: Option<Variant>,
    /// ITF bearer bars: width of the box drawn around the symbol, in modules
    /// (0 = none). Default 5 for [`Variant::Itf14`], else none.
    pub bearer: Option<u8>,
}

/// Encode `data` as `format`. Text formats expect ASCII (or their documented
/// character set); 2D formats encode arbitrary bytes.
///
/// # Errors
///
/// Returns [`Error::InvalidData`] for characters or lengths the format cannot
/// carry, [`Error::DataTooLong`] when it does not fit, and
/// [`Error::InvalidOption`] for out-of-range options.
pub fn encode(format: Format, data: &[u8], options: &Options) -> Result<Symbol> {
    if let Some(v) = options.variant {
        return variant::encode(v, format, data, options);
    }
    if options.bearer.is_some_and(|b| b > 0) && format == Format::Itf {
        let mut symbol = encode(
            format,
            data,
            &Options {
                bearer: None,
                ..options.clone()
            },
        )?;
        variant::bearer_box(&mut symbol, options.bearer.unwrap_or(0));
        return Ok(symbol);
    }
    if options.composite.is_some() {
        let (kind, text) = composite::encode(format, data, options)?;
        return Ok(Symbol::new(format, kind, text));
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
        Format::Industrial25 | Format::Iata25 | Format::Matrix25 => {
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
    Ok(Symbol::new(format, kind, text))
}

/// Encode a UTF-8 string; see [`encode`].
///
/// # Errors
///
/// As [`encode`].
pub fn encode_str(format: Format, text: &str, options: &Options) -> Result<Symbol> {
    encode(format, text.as_bytes(), options)
}

/// Data Matrix sizes as (rows, columns), in the order [`Options::version`] indexes.
#[must_use]
pub fn datamatrix_sizes() -> Vec<(u16, u16)> {
    datamatrix::sizes()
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
