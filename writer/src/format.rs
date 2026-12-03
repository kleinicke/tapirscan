//! Format lookup and quiet zones. The enum itself is generated from
//! `config/writer.json` into `format_registry.rs`.

use crate::Format;

impl Format {
    /// Parse a canonical name, ignoring ASCII case, spaces, `-` and `_`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let key: String = name
            .chars()
            .filter(|c| !matches!(c, '-' | '_' | ' '))
            .map(|c| c.to_ascii_lowercase())
            .collect();
        Self::ALL
            .iter()
            .copied()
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
