/// Barcode formats, named as in the Tapirscan reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Format {
    /// EAN-13 (with optional EAN-2/EAN-5 add-on).
    Ean13,
    /// UPC-A.
    Upca,
    /// EAN-8.
    Ean8,
    /// UPC-E.
    Upce,
    /// Code 128, including GS1-128.
    Code128,
    /// Code 39.
    Code39,
    /// Interleaved 2 of 5.
    Itf,
    /// Codabar.
    Codabar,
    /// Code 93.
    Code93,
    /// QR Code.
    QrCode,
    /// Data Matrix ECC 200.
    DataMatrix,
    /// PDF417.
    Pdf417,
    /// Aztec Code and Aztec Rune.
    Aztec,
    /// GS1 `DataBar` Omnidirectional (and stacked variants).
    DataBar,
    /// GS1 `DataBar` Expanded (and Expanded Stacked).
    DataBarExpanded,
    /// `MaxiCode`.
    MaxiCode,
    /// Italian pharmacy code (Code 39 carrying a base-32 number).
    Code32,
    /// German pharmacy number (Code 39 with `-` prefix and mod-11 check).
    Pzn,
    /// MSI Plessey with a mod-10 check digit.
    MsiPlessey,
    /// Industrial (Standard) 2 of 5.
    Industrial25,
    /// Laetus Pharmacode (one-track).
    Pharmacode,
    /// GS1 `DataBar` Limited.
    DataBarLimited,
    /// Micro QR Code.
    MicroQrCode,
    /// Full-ASCII Code 39.
    Code39Extended,
    /// IATA 2 of 5.
    Iata25,
    /// Matrix 2 of 5.
    Matrix25,
    /// Telepen (ASCII).
    Telepen,
    /// Telepen numeric.
    TelepenNumeric,
    /// `MicroPDF417`.
    MicroPdf417,
    /// Rectangular Micro QR Code.
    RmQrCode,
    /// Royal Mail 4-State Customer Code.
    Rm4scc,
    /// Dutch KIX.
    Kix,
    /// Australia Post 4-State Customer Barcode.
    AustraliaPost,
    /// Japan Post 4-State Customer Code.
    JapanPost,
    /// USPS Intelligent Mail barcode.
    IntelligentMail,
    /// Han Xin Code.
    HanXin,
    /// `DotCode` (AIM ISS): dots on a checkerboard grid. Not read by Tapirscan yet.
    DotCode,
    /// Royal Mail Mailmark 4-state (barcode C, 22 characters, or L, 26).
    /// Not read by Tapirscan yet.
    Mailmark,
    /// Code 11 with one or two check digits. Not read by Tapirscan yet.
    Code11,
    /// DX film edge code (clock track over data track). Not read by Tapirscan yet.
    DxFilmEdge,
    /// Korea Post barcode (6 digits plus check). Not read by Tapirscan yet.
    KoreaPost,
    /// USPS POSTNET (tall and short bars). Not read by Tapirscan yet.
    Postnet,
    /// USPS PLANET (tall and short bars). Not read by Tapirscan yet.
    Planet,
}

impl Format {
    /// Every format: the reader's 36 in its bit order, then the formats the
    /// reader does not read yet.
    pub const ALL: [Self; 43] = [
        Self::Ean13,
        Self::Upca,
        Self::Ean8,
        Self::Upce,
        Self::Code128,
        Self::Code39,
        Self::Itf,
        Self::Codabar,
        Self::Code93,
        Self::QrCode,
        Self::DataMatrix,
        Self::Pdf417,
        Self::Aztec,
        Self::DataBar,
        Self::DataBarExpanded,
        Self::MaxiCode,
        Self::Code32,
        Self::Pzn,
        Self::MsiPlessey,
        Self::Industrial25,
        Self::Pharmacode,
        Self::DataBarLimited,
        Self::MicroQrCode,
        Self::Code39Extended,
        Self::Iata25,
        Self::Matrix25,
        Self::Telepen,
        Self::TelepenNumeric,
        Self::MicroPdf417,
        Self::RmQrCode,
        Self::Rm4scc,
        Self::Kix,
        Self::AustraliaPost,
        Self::JapanPost,
        Self::IntelligentMail,
        Self::HanXin,
        Self::DotCode,
        Self::Mailmark,
        Self::Code11,
        Self::DxFilmEdge,
        Self::KoreaPost,
        Self::Postnet,
        Self::Planet,
    ];

    /// The reader's canonical name, such as `"EAN13"` or `"QRCode"`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ean13 => "EAN13",
            Self::Upca => "UPCA",
            Self::Ean8 => "EAN8",
            Self::Upce => "UPCE",
            Self::Code128 => "Code128",
            Self::Code39 => "Code39",
            Self::Itf => "ITF",
            Self::Codabar => "Codabar",
            Self::Code93 => "Code93",
            Self::QrCode => "QRCode",
            Self::DataMatrix => "DataMatrix",
            Self::Pdf417 => "PDF417",
            Self::Aztec => "Aztec",
            Self::DataBar => "DataBar",
            Self::DataBarExpanded => "DataBarExpanded",
            Self::MaxiCode => "MaxiCode",
            Self::Code32 => "Code32",
            Self::Pzn => "PZN",
            Self::MsiPlessey => "MSIPlessey",
            Self::Industrial25 => "Industrial25",
            Self::Pharmacode => "Pharmacode",
            Self::DataBarLimited => "DataBarLimited",
            Self::MicroQrCode => "MicroQRCode",
            Self::Code39Extended => "Code39Extended",
            Self::Iata25 => "IATA25",
            Self::Matrix25 => "Matrix25",
            Self::Telepen => "Telepen",
            Self::TelepenNumeric => "TelepenNumeric",
            Self::MicroPdf417 => "MicroPDF417",
            Self::RmQrCode => "RMQRCode",
            Self::Rm4scc => "RM4SCC",
            Self::Kix => "KIX",
            Self::AustraliaPost => "AustraliaPost",
            Self::JapanPost => "JapanPost",
            Self::IntelligentMail => "IntelligentMail",
            Self::HanXin => "HanXin",
            Self::DotCode => "DotCode",
            Self::Mailmark => "Mailmark",
            Self::Code11 => "Code11",
            Self::DxFilmEdge => "DXFilmEdge",
            Self::KoreaPost => "KoreaPost",
            Self::Postnet => "POSTNET",
            Self::Planet => "PLANET",
        }
    }

    /// Parse a canonical name, ignoring ASCII case, spaces, `-` and `_`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let key: String = name
            .chars()
            .filter(|c| !matches!(c, '-' | '_' | ' '))
            .map(|c| c.to_ascii_lowercase())
            .collect();
        Self::ALL
            .into_iter()
            .find(|f| f.name().to_ascii_lowercase() == key)
    }

    /// Recommended quiet zone in modules as (left, right, top, bottom).
    #[must_use]
    pub(crate) const fn quiet_zone(self) -> (u16, u16, u16, u16) {
        match self {
            Self::Ean13 => (11, 7, 0, 0),
            Self::Upca => (9, 9, 0, 0),
            Self::Ean8 => (7, 7, 0, 0),
            Self::Upce => (9, 7, 0, 0),
            Self::QrCode | Self::HanXin => (4, 4, 4, 4),
            Self::DotCode => (3, 3, 3, 3),
            Self::MicroQrCode | Self::RmQrCode | Self::Pdf417 | Self::MicroPdf417 => (2, 2, 2, 2),
            Self::DataMatrix
            | Self::Aztec
            | Self::MaxiCode
            | Self::DataBar
            | Self::DataBarLimited
            | Self::DataBarExpanded => (1, 1, 1, 1),
            Self::Rm4scc
            | Self::Kix
            | Self::AustraliaPost
            | Self::JapanPost
            | Self::IntelligentMail
            | Self::Mailmark
            | Self::Postnet
            | Self::Planet => (6, 6, 2, 2),
            Self::DxFilmEdge => (3, 3, 1, 1),
            _ => (10, 10, 0, 0),
        }
    }
}

impl std::fmt::Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}
