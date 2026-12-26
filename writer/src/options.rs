//! Encoder options and the per-format check of which ones apply.
//!
//! Ranges, and for `ecc`, `rows` and `columns` the unit, depend on the format
//! (see each field). A format rejects fields it does not use instead of
//! ignoring them, and a variant rejects fields it fixes itself, so a setting
//! never silently has no effect.

use crate::{Error, Format, Result, Variant};

/// Data Matrix symbol shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Shape {
    /// Smallest square or rectangular symbol (square preferred on ties).
    #[default]
    Auto,
    /// Square symbols only.
    Square,
    /// Rectangular symbols only (including DMRE sizes when `dmre` is set).
    Rectangular,
}

/// Position of a symbol in a structured append sequence. Build it with
/// [`StructuredAppend::new`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct StructuredAppend {
    /// Position of this symbol, starting at 1.
    pub index: u8,
    /// Number of symbols in the sequence.
    pub count: u8,
    /// File identifier shared by the sequence: QR parity byte (0-255), Data
    /// Matrix file ID (1-254 per byte, as `high * 256 + low`), PDF417 and
    /// Aztec file ID. `MaxiCode` and `DotCode` have none and take 0.
    pub id: u16,
}

impl StructuredAppend {
    /// Symbol `index` (from 1) of `count`, with file identifier `id`.
    #[must_use]
    pub const fn new(index: u8, count: u8, id: u16) -> Self {
        Self { index, count, id }
    }
}

/// Encoder options. Every field is optional. A field a format does not use
/// is an error ([`Error::InvalidOption`]), not ignored.
///
/// Start from [`Options::default`] and set the fields you need; new fields
/// come with new formats:
///
/// ```
/// use tapirscan_write::{encode, Format, Options};
///
/// let mut options = Options::default();
/// options.ecc = Some(3);
/// let symbol = encode(Format::QrCode, b"tapir", &options).unwrap();
/// assert_eq!(symbol.text, "tapir");
/// ```
///
/// | Field | Formats |
/// |---|---|
/// | `ecc` | QR, Micro QR, rMQR, PDF417, Aztec, Han Xin |
/// | `version` | QR, Micro QR, Han Xin |
/// | `layers`, `compact` | Aztec |
/// | `rows` | PDF417, `MicroPDF417`, Data Matrix, rMQR |
/// | `columns` | PDF417, `MicroPDF417`, Data Matrix, rMQR, `DotCode`, `DataBar` Expanded |
/// | `mask` | QR, Micro QR, Han Xin, `DotCode` |
/// | `eci` | QR, rMQR, Data Matrix, PDF417, `MicroPDF417`, Aztec, `MaxiCode`, Han Xin, `DotCode` |
/// | `gs1` | Code 128, QR, rMQR, Data Matrix, Aztec, `DotCode` |
/// | `shape`, `dmre` | Data Matrix |
/// | `mode`, `primary` | `MaxiCode` |
/// | `check_digits` | Code 39 (not Extended), ITF, Codabar, Industrial/IATA/Matrix/Datalogic 2 of 5, Code 11 |
/// | `add_on` | EAN-13, EAN-8, UPC-A, UPC-E |
/// | `reader_init` | Code 128, Data Matrix, PDF417, Aztec, `MaxiCode`, `DotCode` |
/// | `structured_append` | QR, Data Matrix, PDF417, `MicroPDF417`, Aztec, `MaxiCode`, `DotCode` |
/// | `multibyte` | QR, Micro QR, rMQR, Han Xin |
/// | `composite`, `composite_type` | EAN/UPC, every `DataBar`, Code 128 with `gs1` |
/// | `bearer` | ITF |
/// | `logo` | QR |
/// | `swiss_cross` | QR with [`Variant::SwissQr`] |
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
#[allow(clippy::struct_excessive_bools)] // independent format switches, not a state machine
pub struct Options {
    /// Error-correction level. QR: 0-3 = L, M, Q, H (default M). Micro QR:
    /// 0-2 = L, M, Q. rMQR: 1 = M (default) or 3 = H, numbered as in QR.
    /// PDF417: 0-8. Aztec: minimum percentage of check words (default 23).
    /// Han Xin: 1-4.
    pub ecc: Option<u8>,
    /// Symbol version: QR 1-40, Micro QR 1-4 (M1-M4), Han Xin 1-84.
    pub version: Option<u8>,
    /// Aztec data layers: 1-4 compact, 1-32 full range.
    pub layers: Option<u8>,
    /// Symbol rows. PDF417: 3-90 rows of codewords. `MicroPDF417`: 4-44.
    /// Data Matrix and rMQR: height in modules (rMQR 7-17).
    pub rows: Option<u8>,
    /// Symbol columns. PDF417: 1-30 data codeword columns. `MicroPDF417`:
    /// 1-4. Data Matrix and rMQR: width in modules (rMQR 27-139).
    /// `DotCode`: width in dots (5-200). `DataBar` Expanded: segments per
    /// row (2-20, even), which stacks the symbol.
    pub columns: Option<u8>,
    /// Mask pattern: QR 0-7, Micro QR 0-3, Han Xin 0-3, `DotCode` 0-7 (4-7
    /// add corner dots). Default: the lowest penalty.
    pub mask: Option<u8>,
    /// Extended Channel Interpretation. The payload bytes are written
    /// unchanged.
    pub eci: Option<u32>,
    /// Treat the payload as GS1 element strings written as
    /// `(01)09501101530003(17)250101` or with square brackets; the encoder
    /// inserts FNC1 where required.
    pub gs1: bool,
    /// With `gs1`: also check the element strings (value lengths, dates and
    /// check digits of the common AIs). Needs the bracketed form. Without it
    /// only the syntax is checked.
    pub gs1_strict: bool,
    /// Data Matrix shape.
    pub shape: Shape,
    /// Allow Data Matrix Rectangular Extended (ISO/IEC 21471) sizes.
    pub dmre: bool,
    /// Aztec: force compact (`Some(true)`) or full-range (`Some(false)`) symbols.
    pub compact: Option<bool>,
    /// `MaxiCode` mode 2-6 (default: 2 or 3 with a primary message, else 4).
    pub mode: Option<u8>,
    /// Number of optional check characters. Code 39, ITF, Codabar and
    /// Industrial/IATA/Matrix/Datalogic 2 of 5: 0 (default) or 1. Code 11: 0-2
    /// (default 2). Formats whose check digits are mandatory always add them.
    pub check_digits: Option<u8>,
    /// Retail two- or five-digit supplement (EAN-2/EAN-5).
    pub add_on: Option<String>,
    /// Mark the symbol for reader initialization (programming).
    pub reader_init: bool,
    /// Structured append: this symbol's place in a sequence.
    pub structured_append: Option<StructuredAppend>,
    /// `MaxiCode` modes 2/3 primary message: postcode, 3-digit country and
    /// 3-digit service class separated by spaces or commas, e.g. `152382802 840 001`.
    pub primary: Option<String>,
    /// Pack Shift JIS pairs in QR Kanji mode (QR, Micro QR, rMQR) and GB 18030
    /// characters in the Han Xin Chinese modes, like Zint's full multibyte
    /// option. Off by default because UTF-8 text also contains such byte
    /// pairs; ECI 20 (QR) and ECI 29/31/32 (Han Xin) turn it on.
    pub multibyte: bool,
    /// GS1 Composite: the 2D component's GS1 element string, printed as
    /// CC-A, CC-B or CC-C above the linear symbol.
    pub composite: Option<String>,
    /// Composite component type: 1 = CC-A, 2 = CC-B, 3 = CC-C (GS1-128
    /// only). Default: the smallest of CC-A and CC-B that fits, then CC-C
    /// for GS1-128, as Zint does.
    pub composite_type: Option<u8>,
    /// Application variant of the format (ITF-14, HIBC, SSCC-18, UPNQR,
    /// ...): data rules, check digits and fixed options on top of the base
    /// symbology; see [`Variant`]. The symbol keeps the base format and
    /// records the variant in [`crate::Symbol::variant`].
    pub variant: Option<Variant>,
    /// ITF bearer bars: width of the box drawn around the symbol, in modules
    /// (0 = none). Default 5 for [`Variant::Itf14`], else none.
    pub bearer: Option<u8>,
    /// QR Code: the symbol will carry a logo ([`crate::style::Logo`]), so
    /// `ecc` defaults to level H (3) instead of M. The renderer checks that
    /// the logo leaves the code readable; this flag only picks the default
    /// level, so an explicit `ecc` wins. [`crate::Logo::version`] finds a
    /// `version` that is large enough.
    pub logo: bool,
    /// QR Code with [`Variant::SwissQr`]: the symbol will carry the Swiss
    /// cross ([`crate::Style::swiss_cross`]). The cross has a fixed size (7 of
    /// 46 mm), so a small bill's QR Code is too small to carry it within the
    /// error-correction guard rails; with this flag the encoder uses the
    /// smallest version of at least the natural one that can (a larger
    /// version only adds white modules around the data; 25 is the limit of
    /// the QR-bill specification). The renderer still checks the budget.
    pub swiss_cross: bool,
}

/// An [`Options`] field, for the applicability check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Ecc,
    Version,
    Layers,
    Rows,
    Columns,
    Mask,
    Eci,
    Gs1,
    Shape,
    Dmre,
    Compact,
    Mode,
    CheckDigits,
    AddOn,
    ReaderInit,
    StructuredAppend,
    Primary,
    Multibyte,
    Composite,
    CompositeType,
    Bearer,
    Logo,
    SwissCross,
}

impl Field {
    /// The field's name in [`Options`] and in the bindings' key=value form.
    fn name(self) -> &'static str {
        match self {
            Self::Ecc => "ecc",
            Self::Version => "version",
            Self::Layers => "layers",
            Self::Rows => "rows",
            Self::Columns => "columns",
            Self::Mask => "mask",
            Self::Eci => "eci",
            Self::Gs1 => "gs1",
            Self::Shape => "shape",
            Self::Dmre => "dmre",
            Self::Compact => "compact",
            Self::Mode => "mode",
            Self::CheckDigits => "check_digits",
            Self::AddOn => "add_on",
            Self::ReaderInit => "reader_init",
            Self::StructuredAppend => "structured_append",
            Self::Primary => "primary",
            Self::Multibyte => "multibyte",
            Self::Composite => "composite",
            Self::CompositeType => "composite_type",
            Self::Bearer => "bearer",
            Self::Logo => "logo",
            Self::SwissCross => "swiss_cross",
        }
    }
}

impl Options {
    /// The fields that are set (not `None`, `false` or the default shape).
    fn set_fields(&self) -> impl Iterator<Item = Field> {
        [
            (Field::Ecc, self.ecc.is_some()),
            (Field::Version, self.version.is_some()),
            (Field::Layers, self.layers.is_some()),
            (Field::Rows, self.rows.is_some()),
            (Field::Columns, self.columns.is_some()),
            (Field::Mask, self.mask.is_some()),
            (Field::Eci, self.eci.is_some()),
            (Field::Gs1, self.gs1),
            (Field::Shape, self.shape != Shape::Auto),
            (Field::Dmre, self.dmre),
            (Field::Compact, self.compact.is_some()),
            (Field::Mode, self.mode.is_some()),
            (Field::CheckDigits, self.check_digits.is_some()),
            (Field::AddOn, self.add_on.is_some()),
            (Field::ReaderInit, self.reader_init),
            (Field::StructuredAppend, self.structured_append.is_some()),
            (Field::Primary, self.primary.is_some()),
            (Field::Multibyte, self.multibyte),
            (Field::Composite, self.composite.is_some()),
            (Field::CompositeType, self.composite_type.is_some()),
            (Field::Bearer, self.bearer.is_some()),
            (Field::Logo, self.logo),
            (Field::SwissCross, self.swiss_cross),
        ]
        .into_iter()
        .filter_map(|(field, set)| set.then_some(field))
    }

    /// The number of optional check characters, `default` when unset;
    /// more than `max` is an error.
    pub(crate) fn check_digits(&self, default: u8, max: u8, what: &str) -> Result<u8> {
        match self.check_digits.unwrap_or(default) {
            n if n <= max => Ok(n),
            _ => Err(Error::InvalidOption(format!(
                "{what} takes 0-{max} check digits"
            ))),
        }
    }
}

/// Whether `format` can carry an ECI (and takes the `eci` option).
pub(crate) fn takes_eci(format: Format) -> bool {
    accepted(format).contains(&Field::Eci)
}

/// The fields `format` uses.
fn accepted(format: Format) -> &'static [Field] {
    use Field::{
        AddOn, Bearer, CheckDigits, Columns, Compact, Composite, CompositeType, Dmre, Ecc, Eci,
        Gs1, Layers, Logo, Mask, Mode, Multibyte, Primary, ReaderInit, Rows, Shape,
        StructuredAppend, SwissCross, Version,
    };
    match format {
        Format::Ean13 | Format::Ean8 | Format::Upca | Format::Upce => {
            &[AddOn, Composite, CompositeType]
        }
        Format::Code128 => &[Gs1, ReaderInit, Composite, CompositeType],
        Format::Code39
        | Format::Codabar
        | Format::Industrial25
        | Format::Iata25
        | Format::Matrix25
        | Format::Datalogic25
        | Format::Code11 => &[CheckDigits],
        Format::Itf => &[CheckDigits, Bearer],
        Format::DataBar | Format::DataBarLimited => &[Composite, CompositeType],
        Format::DataBarExpanded => &[Columns, Composite, CompositeType],
        Format::QrCode => &[
            Ecc,
            Version,
            Mask,
            Eci,
            Gs1,
            Multibyte,
            StructuredAppend,
            Logo,
            SwissCross,
        ],
        Format::MicroQrCode => &[Ecc, Version, Mask, Multibyte],
        Format::RmQrCode => &[Ecc, Rows, Columns, Eci, Gs1, Multibyte],
        Format::DataMatrix => &[
            Rows,
            Columns,
            Eci,
            Gs1,
            Shape,
            Dmre,
            ReaderInit,
            StructuredAppend,
        ],
        Format::Pdf417 => &[Ecc, Rows, Columns, Eci, ReaderInit, StructuredAppend],
        Format::MicroPdf417 => &[Rows, Columns, Eci, StructuredAppend],
        Format::Aztec => &[Ecc, Layers, Compact, Eci, Gs1, ReaderInit, StructuredAppend],
        Format::MaxiCode => &[Mode, Primary, Eci, ReaderInit, StructuredAppend],
        Format::HanXin => &[Ecc, Version, Mask, Eci, Multibyte],
        Format::DotCode => &[Columns, Mask, Eci, Gs1, ReaderInit, StructuredAppend],
        Format::Code32
        | Format::Code39Extended
        | Format::Pzn
        | Format::Code93
        | Format::MsiPlessey
        | Format::Pharmacode
        | Format::Telepen
        | Format::TelepenNumeric
        | Format::Rm4scc
        | Format::Kix
        | Format::AustraliaPost
        | Format::JapanPost
        | Format::IntelligentMail
        | Format::KoreaPost
        | Format::Postnet
        | Format::Planet
        | Format::Mailmark
        | Format::DxFilmEdge => &[],
    }
}

/// The fields `variant` sets itself, which the caller must leave unset.
fn fixed_by(variant: Variant) -> &'static [Field] {
    use Field::{
        CheckDigits, Columns, Compact, Composite, CompositeType, Dmre, Ecc, Eci, Gs1, Layers, Logo,
        Multibyte, ReaderInit, Rows, StructuredAppend, Version,
    };
    match variant {
        Variant::Itf14 | Variant::Leitcode | Variant::Identcode | Variant::Vin => &[CheckDigits],
        Variant::Hibc => &[CheckDigits, Gs1],
        Variant::Logmars => &[],
        Variant::UpuS10 | Variant::Dpd | Variant::Sscc18 | Variant::Ean14 => &[Gs1],
        Variant::UpnQr => &[Ecc, Version, Eci, Gs1, Multibyte, StructuredAppend, Logo],
        Variant::SwissQr | Variant::EpcQr => {
            &[Ecc, Version, Eci, Gs1, Multibyte, StructuredAppend, Logo]
        }
        Variant::Mailmark2D => &[Eci, Gs1, Dmre, ReaderInit, StructuredAppend],
        Variant::Truncated => &[Composite, CompositeType],
        Variant::Stacked | Variant::StackedOmni => &[Columns, Rows],
        Variant::Rune => &[Ecc, Layers, Compact, Eci, Gs1, ReaderInit, StructuredAppend],
    }
}

/// Reject options that `format` (with the chosen variant) does not use.
pub(crate) fn check(format: Format, o: &Options) -> Result<()> {
    if let Some(variant) = o.variant
        && !variant.formats().contains(&format)
    {
        let names: Vec<_> = variant.formats().iter().map(|f| f.name()).collect();
        return Err(Error::InvalidOption(format!(
            "variant {variant} applies to {}, not {format}",
            names.join(", ")
        )));
    }
    let fixed = o.variant.map_or(&[][..], fixed_by);
    for field in o.set_fields() {
        let name = field.name();
        if let Some(variant) = o.variant
            && fixed.contains(&field)
        {
            return Err(Error::InvalidOption(if field == Field::Logo {
                // `logo` only picks the default `ecc`, which the variant fixes.
                format!(
                    "`logo` cannot be combined with {variant} (it fixes its own symbol \
                     parameters, error correction level included)"
                )
            } else {
                format!("{variant} sets `{name}` itself")
            }));
        }
        if !accepted(format).contains(&field) {
            return Err(Error::InvalidOption(format!(
                "{format} does not take `{name}`"
            )));
        }
    }
    if o.swiss_cross && o.variant != Some(Variant::SwissQr) {
        return Err(Error::InvalidOption(
            "`swiss_cross` is for codes made with variant SwissQR".into(),
        ));
    }
    if o.gs1_strict && !o.gs1 {
        return Err(Error::InvalidOption("`gs1_strict` needs `gs1`".into()));
    }
    if o.composite_type.is_some() && o.composite.is_none() {
        return Err(Error::InvalidOption(
            "`composite_type` needs `composite`".into(),
        ));
    }
    if format == Format::Code128 && o.composite.is_some() && !o.gs1 {
        return Err(Error::InvalidOption(
            "a Code 128 composite needs `gs1` (GS1-128)".into(),
        ));
    }
    if let Some(sa) = o.structured_append
        && sa.id != 0
        && matches!(format, Format::MaxiCode | Format::DotCode)
    {
        return Err(Error::InvalidOption(format!(
            "{format} structured append has no file ID"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_fields_a_format_does_not_use() {
        let sa = StructuredAppend {
            index: 1,
            count: 2,
            id: 0,
        };
        let err = check(
            Format::HanXin,
            &Options {
                structured_append: Some(sa),
                ..Options::default()
            },
        );
        assert_eq!(
            err,
            Err(Error::InvalidOption(
                "HanXin does not take `structured_append`".into()
            ))
        );
        assert!(
            check(
                Format::QrCode,
                &Options {
                    reader_init: true,
                    ..Options::default()
                }
            )
            .is_err()
        );
        assert!(
            check(
                Format::QrCode,
                &Options {
                    structured_append: Some(sa),
                    ..Options::default()
                }
            )
            .is_ok()
        );
    }

    #[test]
    fn rejects_fields_a_variant_fixes() {
        let err = check(
            Format::QrCode,
            &Options {
                variant: Some(Variant::UpnQr),
                version: Some(10),
                ..Options::default()
            },
        );
        assert_eq!(
            err,
            Err(Error::InvalidOption("UPNQR sets `version` itself".into()))
        );
    }

    #[test]
    fn every_field_is_used_by_some_format() {
        let used: Vec<Field> = Format::ALL
            .iter()
            .flat_map(|&f| accepted(f).to_vec())
            .collect();
        let all = Options {
            ecc: Some(0),
            version: Some(1),
            layers: Some(1),
            rows: Some(1),
            columns: Some(1),
            mask: Some(0),
            eci: Some(3),
            gs1: true,
            gs1_strict: false,
            shape: Shape::Square,
            dmre: true,
            compact: Some(true),
            mode: Some(4),
            check_digits: Some(1),
            add_on: Some(String::new()),
            reader_init: true,
            structured_append: Some(StructuredAppend::default()),
            primary: Some(String::new()),
            multibyte: true,
            composite: Some(String::new()),
            composite_type: Some(1),
            variant: None,
            bearer: Some(1),
            logo: true,
            swiss_cross: true,
        };
        for field in all.set_fields() {
            assert!(used.contains(&field), "{} is unused", field.name());
        }
        assert_eq!(all.set_fields().count(), 23);
    }
}
