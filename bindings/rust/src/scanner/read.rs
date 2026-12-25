//! The typed evidence of a read that all readers share.
use crate::Format;
use crate::multiformat::formats::{
    AZTEC, CODABAR, CODE39, CODE93, CODE128, DATA_BAR, DATA_BAR_EXPANDED, DATA_MATRIX, EAN8, EAN13,
    ITF, MAXI_CODE, MICRO_PDF417, PDF417, RETAIL_MASK, UPCA,
};
use crate::multiformat::syntax::Syntax;
use crate::multiformat::{Detection, StructuredAppend, linear, regions};
use crate::scanner::Quad;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Read {
    /// The retained outline combines rows and cannot seed a single-profile ownership proof.
    #[serde(skip)]
    pub assembled_rows: bool,
    pub text: String,
    pub format: Format,
    pub polygon: Quad,
    pub support: u64,
    #[serde(skip_serializing_if = "Option::is_none", rename = "bytes")]
    pub payload_bytes: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "codabarStartStop")]
    pub codabar_start_stop: Option<&'static str>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "symbologyIdentifier"
    )]
    pub symbology_identifier: Option<&'static str>,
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
    /// How badly the bars fit the read. Some readers accept a read only below a limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rank: Option<usize>,
    /// Outlines of the detections merged into this read (see
    /// [`crate::linear_duplicates`]), which the texture filter may judge instead.
    #[serde(skip)]
    pub sources: Vec<Quad>,
}

/// A short run of agreeing rows can still be a fragment of a stronger neighboring read.
/// Defer the early return until a checked long linear symbol has three supporting rows.
pub(crate) const FIRST_LINEAR_SUPPORT: u64 = 3;

/// Code 39 and others have no required check digit: ending a scan on them takes more rows.
pub(crate) const FIRST_WEAK_SUPPORT: u64 = 6;

/// Whether `format` is one of the EAN and UPC formats.
pub(crate) fn is_retail(format: Format) -> bool {
    format as u64 & RETAIL_MASK != 0
}

impl Read {
    /// A read of the symbol `polygon` that states nothing beyond its `text`.
    pub fn new(format: Format, text: String, polygon: Quad, support: u64) -> Self {
        Self {
            assembled_rows: false,
            symbology_identifier: Syntax::Plain.identifier(format, &text),
            text,
            format,
            polygon,
            support,
            payload_bytes: None,
            codabar_start_stop: None,
            gs1: None,
            reader_initialization: None,
            linked: false,
            structured_append: None,
            error: None,
            rank: None,
            sources: Vec::new(),
        }
    }

    /// Whether enough rows agree on this linear read to end a first-hit scan.
    pub(crate) fn can_stop_early(&self) -> bool {
        const CHECKED: u64 = EAN13 | UPCA | EAN8 | CODE128 | CODE93 | DATA_BAR | DATA_BAR_EXPANDED;
        let is_in = |mask| self.format as u64 & mask != 0;
        is_in(CHECKED) && self.support >= FIRST_LINEAR_SUPPORT
            || is_in(CODE39 | ITF | CODABAR) && self.support >= FIRST_WEAK_SUPPORT
    }

    #[cfg(test)]
    pub fn ean13(digits: [u8; 13], polygon: Quad, support: u64) -> Self {
        let text = digits.iter().map(|d| char::from(b'0' + d)).collect();
        Self::new(Format::Ean13, text, polygon, support)
    }

    /// The symbol `polygon` whose bars hold `value`.
    pub fn from_linear(value: linear::Read, polygon: Quad, support: u64) -> Self {
        let read = Self::additional(Detection::from_linear(value, [[0.; 2]; 4], 0));
        Self {
            polygon,
            support,
            ..read
        }
    }

    pub fn additional(value: Detection) -> Self {
        // These readers determine the flag; for the others false only means "not reported".
        const DETERMINED: u64 = DATA_MATRIX | PDF417 | MICRO_PDF417 | AZTEC | MAXI_CODE;
        let flag = value.reader_initialization;
        let reported = flag || value.format as u64 & DETERMINED != 0;
        let mut polygon = value.polygon.map(|point| point.map(f64::from));
        if regions::area(&value.polygon) < 0. {
            // Corners run clockwise: the rows of a stacked symbol were found from the last one up,
            // or the symbol is mirrored.
            if value.format as u64 & (PDF417 | MICRO_PDF417) != 0 {
                polygon.reverse();
            } else {
                polygon.swap(1, 3);
            }
        }
        Self {
            assembled_rows: value.assembled_rows,
            payload_bytes: value.bytes,
            codabar_start_stop: value.codabar_start_stop,
            symbology_identifier: value.syntax.identifier(value.format, &value.text),
            gs1: Some(value.syntax == Syntax::Gs1),
            reader_initialization: reported.then_some(flag),
            linked: value.linked,
            structured_append: value.structured_append,
            error: Some(f64::from(value.error)),
            ..Self::new(value.format, value.text, polygon, value.support as u64)
        }
    }

    pub fn into_public(self) -> crate::types::Barcode {
        crate::types::Barcode {
            text: self.text,
            format: self.format,
            polygon: self.polygon,
            support: self.support,
            payload_bytes: self.payload_bytes,
            ean_add_on: None,
            codabar_start_stop: self.codabar_start_stop.map(str::to_owned),
            symbology_identifier: self.symbology_identifier.map(str::to_owned),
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

#[derive(Clone, Debug)]
pub(crate) struct Region {
    /// Suspected symbology, or `None` when unknown.
    pub format: Option<Format>,
    pub polygon: Quad,
    pub support: u64,
    pub localization_score: Option<f64>,
}
impl Region {
    pub fn unknown(polygon: Quad) -> Self {
        Self {
            format: None,
            polygon,
            support: 0,
            localization_score: None,
        }
    }
    /// The region as diagnostics list it.
    pub fn diagnostics(&self) -> serde_json::Value {
        let mut value = serde_json::json!({
            "format": self.format.map_or("Unknown", Format::as_str), "text": "",
            "polygon": self.polygon, "support": self.support,
        });
        if let Some(score) = self.localization_score {
            value["localizationScore"] = score.into();
        }
        value
    }
    pub fn into_public(self) -> crate::types::UndecodedRegion {
        crate::types::UndecodedRegion {
            format: self.format,
            polygon: self.polygon,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FIRST_WEAK_SUPPORT, Read};
    use crate::Format;
    use crate::multiformat::Detection;

    #[test]
    fn corners_run_clockwise() {
        const CLOCKWISE: [[f32; 2]; 4] = [[1., 1.], [9., 1.], [9., 5.], [1., 5.]];
        let corners = |format, polygon| {
            let read = Detection::new(format, String::new(), polygon, 1, 0.);
            Read::additional(read).polygon
        };
        let [a, b, c, d] = CLOCKWISE;
        let expected = CLOCKWISE.map(|corner| corner.map(f64::from));
        for format in [Format::QrCode, Format::Pdf417] {
            assert_eq!(corners(format, CLOCKWISE), expected);
        }
        assert_eq!(corners(Format::QrCode, [a, d, c, b]), expected);
        assert_eq!(corners(Format::Pdf417, [d, c, b, a]), expected);
    }

    #[test]
    fn code39_needs_more_rows_than_checked_formats_to_end_a_scan() {
        let mut read = Read::ean13([0; 13], [[0.0; 2]; 4], 0);
        read.format = Format::Code39;
        read.support = FIRST_WEAK_SUPPORT - 1;
        assert!(!read.can_stop_early());
        read.support = FIRST_WEAK_SUPPORT;
        assert!(read.can_stop_early());
    }
}
