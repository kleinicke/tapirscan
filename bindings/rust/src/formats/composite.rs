//! GS1 Composite: pair each 2D component with the linear GS1 symbol below it.
//!
//! The readers report a CC-A, CC-B or CC-C component on its own, as format
//! `GS1Composite` with the component's element string. A component is only
//! half of the data, so this stage joins it with the linear read it sits on
//! into one result with the combined element string and both outlines, and
//! drops the components it cannot pair. A selection with `GS1Composite` scans
//! the linear GS1 formats too; the linear reads that were not asked for and
//! not consumed are dropped afterwards.

use barcode_multiformat::composite::{combine, linear_element_string};
use barcode_multiformat::formats::{
    CODE128, DATA_BAR, DATA_BAR_EXPANDED, DATA_BAR_LIMITED, EAN8, EAN13, GS1COMPOSITE, UPCA, UPCE,
};
use scanner_types::Format;
use scanner_types::{Barcode, EngineScan, UndecodedRegion};

/// Linear formats that carry a composite component.
pub(super) const LINEAR: u64 =
    EAN13 | EAN8 | UPCA | UPCE | DATA_BAR | DATA_BAR_LIMITED | DATA_BAR_EXPANDED | CODE128;

/// The mask to scan for the selection `mask`: a composite needs its linear part.
pub(super) const fn scan_mask(mask: u64) -> u64 {
    if mask & GS1COMPOSITE == 0 {
        mask
    } else {
        mask | LINEAR
    }
}

/// A component's outline in the frame of a linear read: `u` along its bars'
/// scan axis from corner 0 to corner 1, `v` across from corner 0 to corner 3.
struct Frame {
    origin: [f64; 2],
    u: [f64; 2],
    v: [f64; 2],
    length: f64,
    height: f64,
}

impl Frame {
    fn new(polygon: &[[f64; 2]; 4]) -> Option<Self> {
        let along = [polygon[1][0] - polygon[0][0], polygon[1][1] - polygon[0][1]];
        let across = [polygon[3][0] - polygon[0][0], polygon[3][1] - polygon[0][1]];
        let length = along[0].hypot(along[1]);
        let height = across[0].hypot(across[1]);
        if length < 1. {
            return None;
        }
        let u = [along[0] / length, along[1] / length];
        // Across is perpendicular to the scan axis, on the side of corner 3.
        let side = (u[0] * across[1] - u[1] * across[0]).signum();
        let v = [-u[1] * side, u[0] * side];
        Some(Self {
            origin: polygon[0],
            u,
            v,
            length,
            height: height.max(1.),
        })
    }

    fn project(&self, point: [f64; 2]) -> [f64; 2] {
        let d = [point[0] - self.origin[0], point[1] - self.origin[1]];
        [
            d[0] * self.u[0] + d[1] * self.u[1],
            d[0] * self.v[0] + d[1] * self.v[1],
        ]
    }

    fn point(&self, [a, b]: [f64; 2]) -> [f64; 2] {
        [
            self.origin[0] + a * self.u[0] + b * self.v[0],
            self.origin[1] + a * self.u[1] + b * self.v[1],
        ]
    }

    /// Ranges of `polygon` along and across the frame.
    fn extent(&self, polygon: &[[f64; 2]; 4]) -> [[f64; 2]; 2] {
        let mut out = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
        for &point in polygon {
            let p = self.project(point);
            for k in 0..2 {
                out[k][0] = out[k][0].min(p[k]);
                out[k][1] = out[k][1].max(p[k]);
            }
        }
        out
    }

    /// The gap between a component and the linear symbol across the bars, in
    /// pixels, or `None` unless the component lies over the symbol's length
    /// and beside one of its long edges.
    fn gap(&self, component: &[[f64; 2]; 4]) -> Option<f64> {
        let [[u0, u1], [v0, v1]] = self.extent(component);
        let overlap = u1.min(self.length) - u0.max(0.);
        if overlap < (u1 - u0).min(self.length) * 0.6 {
            return None;
        }
        // The component sits above corner 0's edge or, upside down, below
        // corner 3's; the gap holds the separator pattern and some slack.
        let gap = if v1 <= self.height * 0.5 {
            -v1
        } else if v0 >= self.height * 0.5 {
            v0 - self.height
        } else {
            return None;
        };
        let slack = (v1 - v0).max(self.height).max(self.length * 0.1);
        (-slack * 0.5..=slack * 0.5).contains(&gap).then_some(gap)
    }
}

/// The element string of a linear read that can carry a component.
fn linear_text(barcode: &Barcode) -> Option<String> {
    if barcode.format == Format::Code128 && barcode.gs1 != Some(true) {
        return None;
    }
    linear_element_string(barcode.format.as_str(), &barcode.text)
}

/// Join every component of `scan` with the linear read it sits on, then keep
/// the reads of the selection `mask`. Unpaired components become undecoded
/// regions when `include_regions` asks for them.
pub(super) fn pair(scan: &mut EngineScan, mask: u64, include_regions: bool) {
    if mask & GS1COMPOSITE == 0 {
        return;
    }
    let barcodes = std::mem::take(&mut scan.barcodes);
    let mut linear: Vec<(usize, String, Frame)> = barcodes
        .iter()
        .enumerate()
        .filter_map(|(i, b)| Some((i, linear_text(b)?, Frame::new(&b.polygon)?)))
        .collect();
    // The closest linear read below each component, each used once.
    let mut joined: Vec<Option<usize>> = vec![None; barcodes.len()];
    let mut consumed = vec![false; barcodes.len()];
    let mut unpaired = Vec::new();
    for (c, component) in barcodes.iter().enumerate() {
        if component.format != Format::Gs1Composite {
            continue;
        }
        let best = linear
            .iter()
            .enumerate()
            .filter(|(_, (i, _, _))| !consumed[*i])
            .filter_map(|(k, (_, _, frame))| Some((k, frame.gap(&component.polygon)?.abs())))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((k, _)) => {
                let i = linear[k].0;
                consumed[i] = true;
                joined[i] = Some(c);
            }
            None => unpaired.push(c),
        }
    }
    let mut out = Vec::with_capacity(barcodes.len());
    for (i, barcode) in barcodes.iter().enumerate() {
        if let Some(c) = joined[i] {
            let k = linear.iter().position(|(j, _, _)| *j == i).unwrap_or(0);
            let (_, element_string, frame) = linear.swap_remove(k);
            let component = &barcodes[c];
            let [[u0, u1], [v0, v1]] = {
                let [cu, cv] = frame.extent(&component.polygon);
                let [lu, lv] = frame.extent(&barcode.polygon);
                [
                    [cu[0].min(lu[0]), cu[1].max(lu[1])],
                    [cv[0].min(lv[0]), cv[1].max(lv[1])],
                ]
            };
            out.push(Barcode {
                text: combine(&element_string, &component.text),
                format: Format::Gs1Composite,
                polygon: [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(|p| frame.point(p)),
                support: barcode.support + component.support,
                payload_bytes: None,
                gs1: Some(true),
                ..barcode.clone()
            });
        } else if barcode.format != Format::Gs1Composite && (barcode.format as u64) & mask != 0 {
            out.push(barcode.clone());
        }
    }
    if include_regions {
        scan.undecoded
            .extend(unpaired.into_iter().map(|c| UndecodedRegion {
                format: Some(Format::Gs1Composite),
                polygon: barcodes[c].polygon,
            }));
    }
    scan.barcodes = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(format: Format, text: &str, polygon: [[f64; 2]; 4]) -> Barcode {
        Barcode {
            text: text.into(),
            format,
            polygon,
            support: 1,
            payload_bytes: None,
            ean_add_on: None,
            codabar_start_stop: None,
            gs1: Some(format == Format::Gs1Composite),
            reader_initialization: None,
            structured_append: None,
        }
    }

    fn scan(barcodes: Vec<Barcode>) -> EngineScan {
        EngineScan {
            barcodes,
            undecoded: Vec::new(),
            diagnostics: None,
        }
    }

    const EAN: [[f64; 2]; 4] = [[100., 200.], [290., 200.], [290., 300.], [100., 300.]];
    const CC: [[f64; 2]; 4] = [[110., 150.], [250., 150.], [250., 195.], [110., 195.]];

    #[test]
    fn joins_a_component_with_the_symbol_below() {
        let mut result = scan(vec![
            read(Format::Ean13, "3312345678903", EAN),
            read(Format::Gs1Composite, "10ABC", CC),
        ]);
        pair(&mut result, GS1COMPOSITE, false);
        assert_eq!(result.barcodes.len(), 1);
        let joined = &result.barcodes[0];
        assert_eq!(joined.format, Format::Gs1Composite);
        assert_eq!(joined.text, "010331234567890310ABC");
        assert_eq!(
            joined.polygon,
            [[100., 150.], [290., 150.], [290., 300.], [100., 300.]]
        );
    }

    #[test]
    fn upside_down_and_unpaired() {
        // Rotated 180°: corner 0 is bottom right, the component lies below.
        let ean = [[290., 300.], [100., 300.], [100., 200.], [290., 200.]];
        let below = [[110., 305.], [250., 305.], [250., 350.], [110., 350.]];
        let far = [[600., 150.], [700., 150.], [700., 195.], [600., 195.]];
        let mut result = scan(vec![
            read(Format::Ean13, "3312345678903", ean),
            read(Format::Gs1Composite, "10ABC", below),
            read(Format::Gs1Composite, "21X", far),
            read(Format::QrCode, "x", far),
        ]);
        pair(&mut result, GS1COMPOSITE | Format::QrCode as u64, true);
        let texts: Vec<_> = result.barcodes.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(texts, ["010331234567890310ABC", "x"]);
        assert_eq!(result.undecoded.len(), 1);
    }

    #[test]
    fn keeps_selected_linear_reads_and_needs_gs1_128() {
        let mut result = scan(vec![
            read(Format::Code128, "10ABC", EAN),
            read(Format::Gs1Composite, "21X", CC),
            read(
                Format::Ean8,
                "12345670",
                [[0., 0.], [60., 0.], [60., 40.], [0., 40.]],
            ),
        ]);
        pair(&mut result, GS1COMPOSITE | Format::Code128 as u64, false);
        let formats: Vec<_> = result.barcodes.iter().map(|b| b.format).collect();
        assert_eq!(formats, [Format::Code128]);
    }
}
