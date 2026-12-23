//! The typed evidence of a read that all readers share.
use crate::Format;
use crate::multiformat::{Detection, StructuredAppend};
use crate::scanner::Quad;
use serde::Serialize;

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct Read {
    /// The retained outline combines rows and cannot seed a single-profile ownership proof.
    #[serde(skip)]
    pub assembled_rows: bool,
    pub text: String,
    pub format: String,
    pub polygon: Quad,
    pub support: u64,
    #[serde(skip_serializing_if = "Option::is_none", rename = "bytes")]
    pub payload_bytes: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "codabarStartStop")]
    pub codabar_start_stop: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gs1: Option<bool>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "readerInitialization"
    )]
    pub reader_initialization: Option<bool>,
    /// The GS1 Composite linkage flag of a linear read.
    #[serde(skip)]
    pub linked: bool,
    #[serde(skip_serializing_if = "Option::is_none", rename = "structuredAppend")]
    pub structured_append: Option<StructuredAppend>,
    /// Reader-specific diagnostics do not participate in acceptance or ranking.
    #[serde(flatten)]
    pub payload: ReaderPayload,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rank: Option<usize>,
    /// Outlines of the detections merged into this read (see
    /// [`crate::linear_duplicates`]), which the texture filter may judge instead.
    #[serde(skip)]
    pub sources: Vec<Quad>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct ReaderPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<f64>,
}

/// A short run of agreeing rows can still be a fragment of a stronger neighboring read.
/// Defer the early return until a checked long linear symbol has three supporting rows.
pub(crate) const FIRST_LINEAR_SUPPORT: u64 = 3;

/// Code 39 has no required checksum, so ending a scan on it takes more agreeing rows.
const FIRST_CODE39_SUPPORT: u64 = 6;

pub(crate) fn matrix_first(format: &str) -> bool {
    matches!(
        format,
        "QRCode"
            | "MicroQRCode"
            | "RMQRCode"
            | "DataMatrix"
            | "Aztec"
            | "MaxiCode"
            | "PDF417"
            | "MicroPDF417"
            | "DotCode"
    )
}

/// Whether `format` is one of the EAN and UPC formats.
pub(crate) fn is_retail(format: &str) -> bool {
    matches!(format, "EAN13" | "UPCA" | "EAN8" | "UPCE")
}

impl Read {
    pub(crate) fn can_stop_early(&self) -> bool {
        matrix_first(&self.format)
            || (matches!(
                self.format.as_str(),
                "EAN13" | "UPCA" | "EAN8" | "Code128" | "Code93" | "DataBar" | "DataBarExpanded"
            ) && self.support >= FIRST_LINEAR_SUPPORT)
            || (matches!(self.format.as_str(), "Code39" | "ITF" | "Codabar")
                && self.support >= FIRST_CODE39_SUPPORT)
    }

    #[cfg(test)]
    pub fn ean13(digits: [u8; 13], polygon: Quad, support: u64) -> Self {
        Self {
            text: digits.iter().map(|d| char::from(b'0' + d)).collect(),
            format: "EAN13".into(),
            polygon,
            support,
            ..Self::default()
        }
    }

    pub fn additional(value: Detection) -> Self {
        // These readers determine the flag; for the others false only means "not reported".
        let reader_initialization = match value.format.as_str() {
            "DataMatrix" | "PDF417" | "MicroPDF417" | "Aztec" | "MaxiCode" => {
                Some(value.reader_initialization)
            }
            _ => value.reader_initialization.then_some(true),
        };
        Self {
            assembled_rows: value.assembled_rows,
            text: value.text,
            format: value.format,
            polygon: value.polygon.map(|point| point.map(f64::from)),
            support: value.support as u64,
            payload_bytes: value.bytes,
            codabar_start_stop: value.codabar_start_stop,
            gs1: Some(value.gs1),
            reader_initialization,
            linked: value.linked,
            structured_append: value.structured_append,
            payload: ReaderPayload {
                error: Some(f64::from(value.error)),
            },
            ..Self::default()
        }
    }

    pub fn into_public(self) -> crate::types::Barcode {
        crate::types::Barcode {
            text: self.text,
            format: format(&self.format).expect("readers name known formats"),
            polygon: self.polygon,
            support: self.support,
            payload_bytes: self.payload_bytes,
            ean_add_on: None,
            codabar_start_stop: self.codabar_start_stop.map(str::to_owned),
            gs1: self.gs1,
            reader_initialization: self.reader_initialization,
            linked: self.linked,
            structured_append: self
                .structured_append
                .map(|value| crate::types::StructuredAppend {
                    index: value.index,
                    count: value.count,
                    id: value.id,
                    parity: value.parity,
                }),
            composite: None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Region {
    pub format: String,
    pub text: String,
    pub polygon: Quad,
    pub support: u64,
    #[serde(rename = "localizationScore", skip_serializing_if = "Option::is_none")]
    pub localization_score: Option<f64>,
}
impl Region {
    pub fn unknown(polygon: Quad) -> Self {
        Self {
            format: "Unknown".into(),
            text: String::new(),
            polygon,
            support: 0,
            localization_score: None,
        }
    }
    pub fn into_public(self) -> crate::types::UndecodedRegion {
        crate::types::UndecodedRegion {
            format: format(&self.format),
            polygon: self.polygon,
        }
    }
}

/// The format of a schema name.
fn format(name: &str) -> Option<Format> {
    let mut formats = Format::ALL.iter().copied();
    formats.find(|format| format.as_str() == name)
}

#[cfg(test)]
mod tests {
    use super::{FIRST_CODE39_SUPPORT, Read};

    #[test]
    fn code39_needs_more_rows_than_checked_formats_to_end_a_scan() {
        let mut read = Read::ean13([0; 13], [[0.0; 2]; 4], 0);
        read.format = "Code39".into();
        read.support = FIRST_CODE39_SUPPORT - 1;
        assert!(!read.can_stop_early());
        read.support = FIRST_CODE39_SUPPORT;
        assert!(read.can_stop_early());
    }
}
