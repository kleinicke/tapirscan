//! Typed reader evidence shared by primary, retail, and additional readers.
use crate::{Error, Quad};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Read {
    /// The retained outline combines rows and cannot seed a single-profile ownership proof.
    #[serde(skip)]
    pub assembled_rows: bool,
    pub text: String,
    pub format: String,
    pub polygon: Quad,
    pub support: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axis: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidate_indices: Option<Vec<usize>>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "bytes")]
    pub payload_bytes: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "eanAddOn")]
    pub addon: Option<String>,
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
    pub structured_append: Option<barcode_multiformat::StructuredAppend>,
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
pub(crate) const FIRST_LINEAR_SUPPORT: usize = 3;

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

impl Read {
    pub(crate) fn can_stop_early(&self) -> bool {
        matrix_first(&self.format)
            || (matches!(
                self.format.as_str(),
                "EAN13" | "UPCA" | "EAN8" | "Code128" | "Code93" | "DataBar" | "DataBarExpanded"
            ) && self.support >= FIRST_LINEAR_SUPPORT as u64)
            || (matches!(self.format.as_str(), "Code39" | "ITF" | "Codabar")
                && self.support >= FIRST_CODE39_SUPPORT)
    }

    pub fn primary(
        digits: [u8; 13],
        polygon: Quad,
        support: usize,
        axis: usize,
        candidates: Vec<usize>,
    ) -> Self {
        Self {
            assembled_rows: false,
            text: digits.iter().map(|d| char::from(b'0' + d)).collect(),
            format: "EAN13".into(),
            polygon,
            support: support as u64,
            axis: Some(axis),
            candidate_indices: Some(candidates),
            payload_bytes: None,
            addon: None,
            codabar_start_stop: None,
            gs1: None,
            reader_initialization: None,
            linked: false,
            structured_append: None,
            payload: ReaderPayload::default(),
            rank: None,
            sources: Vec::new(),
        }
    }

    #[cfg(not(feature = "low"))]
    pub fn retail(digits: [u8; 13], polygon: Quad, support: usize) -> Self {
        let mut read = Self::primary(digits, polygon, support, 0, Vec::new());
        read.text = digits[5..].iter().map(|d| char::from(b'0' + d)).collect();
        read.format = if digits[0] == 14 { "EAN8" } else { "UPCE" }.into();
        read.axis = None;
        read.candidate_indices = None;
        read
    }

    pub fn additional(value: barcode_multiformat::Detection) -> Self {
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
            axis: Some(0),
            candidate_indices: Some(Vec::new()),
            payload_bytes: value.bytes,
            addon: value.addon,
            codabar_start_stop: value.codabar_start_stop,
            gs1: Some(value.gs1),
            reader_initialization,
            linked: value.linked,
            structured_append: value.structured_append,
            payload: ReaderPayload {
                error: Some(f64::from(value.error)),
            },
            rank: None,
            sources: Vec::new(),
        }
    }

    pub fn into_public(self) -> Result<scanner_types::Barcode, Error> {
        validate_polygon(self.polygon)?;
        Ok(scanner_types::Barcode {
            text: self.text,
            format: Deserialize::deserialize(serde::de::value::StrDeserializer::<
                serde::de::value::Error,
            >::new(&self.format))
            .map_err(|_| Error::OutputShape)?,
            polygon: self.polygon,
            support: self.support,
            payload_bytes: self.payload_bytes,
            ean_add_on: self.addon,
            codabar_start_stop: self.codabar_start_stop.map(str::to_owned),
            gs1: self.gs1,
            reader_initialization: self.reader_initialization,
            linked: self.linked,
            structured_append: self.structured_append.map(|value| {
                scanner_types::StructuredAppend {
                    index: value.index,
                    count: value.count,
                    id: value.id,
                    parity: value.parity,
                }
            }),
            composite: None,
        })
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
    pub fn into_public(self) -> Result<scanner_types::UndecodedRegion, Error> {
        validate_polygon(self.polygon)?;
        Ok(scanner_types::UndecodedRegion {
            format: if self.format == "Unknown" {
                None
            } else {
                Some(
                    Deserialize::deserialize(serde::de::value::StrDeserializer::<
                        serde::de::value::Error,
                    >::new(&self.format))
                    .map_err(|_| Error::OutputShape)?,
                )
            },
            polygon: self.polygon,
        })
    }
}

pub(crate) struct Recovery {
    pub unread: Vec<Region>,
    pub retail: Vec<Read>,
    pub diagnostics: Option<serde_json::Value>,
}

// A reader that reports non-finite coordinates is malformed; reject its output.
fn validate_polygon(polygon: Quad) -> Result<(), Error> {
    if polygon
        .iter()
        .flatten()
        .all(|coordinate| coordinate.is_finite())
    {
        Ok(())
    } else {
        Err(Error::OutputShape)
    }
}

#[cfg(test)]
mod tests {
    use super::{FIRST_CODE39_SUPPORT, Read, Region};

    #[test]
    fn code39_needs_more_rows_than_checked_formats_to_end_a_scan() {
        let mut read = Read::primary([0; 13], [[0.0; 2]; 4], 0, 0, Vec::new());
        read.format = "Code39".into();
        read.support = FIRST_CODE39_SUPPORT - 1;
        assert!(!read.can_stop_early());
        read.support = FIRST_CODE39_SUPPORT;
        assert!(read.can_stop_early());
    }

    #[test]
    fn malformed_geometry_retains_the_legacy_error_contract() {
        for coordinate in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let polygon = [[coordinate, 0.0]; 4];
            let read = Read::primary([0; 13], polygon, 1, 0, Vec::new());
            let legacy = serde_json::to_value(&read).unwrap();
            assert!(serde_json::from_value::<scanner_types::Barcode>(legacy).is_err());
            assert!(matches!(read.into_public(), Err(crate::Error::OutputShape)));
            assert!(matches!(
                Region::unknown(polygon).into_public(),
                Err(crate::Error::OutputShape)
            ));
        }
    }
}
