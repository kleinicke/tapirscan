//! Localized candidates survive payload failure. Scores describe geometry/template
//! agreement and are not calibrated probabilities of a correct decode.
use crate::multiformat::{Detection, numeric::f64_f32, outline::overlap_quads};
use serde::Serialize;
type Quad = [[f32; 2]; 4];
pub fn area(p: &[[f32; 2]]) -> f32 {
    if p.len() < 3 {
        return 0.;
    }
    p.iter()
        .enumerate()
        .map(|(i, a)| {
            let b = p[(i + 1) % p.len()];
            a[0] * b[1] - a[1] * b[0]
        })
        .sum::<f32>()
        / 2.
}
/// The area common to two convex quadrilaterals as a share of the smaller one's.
pub fn overlap(first: &Quad, second: &Quad) -> f32 {
    shares(first, second).0
}

/// The share of `region` that lies on `decoded`.
fn region_coverage(region: &Quad, decoded: &Quad) -> f32 {
    shares(region, decoded).1
}

fn shares(first: &Quad, second: &Quad) -> (f32, f32) {
    let [first, second] = [first, second].map(|quad| quad.map(|p| p.map(f64::from)));
    let (smaller, first) = overlap_quads(&first, &second);
    (f64_f32(smaller), f64_f32(first))
}

/// The mean of the corners.
pub(crate) fn center(quad: &Quad) -> [f32; 2] {
    quad.iter()
        .fold([0., 0.], |sum, p| [sum[0] + p[0] / 4., sum[1] + p[1] / 4.])
}

/// The least and the greatest coordinates of the corners.
pub(crate) fn bounds(quad: &Quad) -> [[f32; 2]; 2] {
    let ends: [fn(f32, f32) -> f32; 2] = [f32::min, f32::max];
    ends.map(|end| {
        quad.iter()
            .fold(quad[0], |m, p| [end(m[0], p[0]), end(m[1], p[1])])
    })
}

/// Whether the upright box around `quad`, grown by `margin`, holds `point`.
pub(crate) fn box_holds(quad: &Quad, point: [f32; 2], margin: f32) -> bool {
    let [low, high] = bounds(quad);
    (0..2).all(|k| point[k] >= low[k] - margin && point[k] <= high[k] + margin)
}

/// Whether `point` lies in the convex `quad` or on its border.
pub(crate) fn inside(quad: &Quad, [x, y]: [f32; 2]) -> bool {
    let sides: [f32; 4] = std::array::from_fn(|i| {
        let (a, b) = (quad[i], quad[(i + 1) % 4]);
        (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
    });
    sides.iter().all(|&s| s >= 0.) || sides.iter().all(|&s| s <= 0.)
}
#[derive(Clone, Serialize)]
pub struct Region {
    pub format: String,
    pub text: String,
    pub polygon: Quad,
    #[serde(rename = "localizationScore")]
    pub localization_score: f32,
    pub support: usize,
}
/// Most candidate regions one scan retains.
pub const MAX_CANDIDATES: usize = 256;
/// Most QR finders a scan records for the QR frontend's window retry.
pub const MAX_QR_FINDERS: usize = 256;
#[derive(Default)]
pub struct Regions {
    pub candidates: Vec<Region>,
    pub limited: bool,
    /// Verified QR finder patterns of the standard threshold modes as
    /// `[x, y, module, support]`, strongest first per mode, when the detection policy
    /// records them. Not part of the output: the QR frontend pairs the unread ones
    /// into windows for a local retry.
    pub qr_finders: Vec<[f32; 4]>,
    /// Whether an unread QR grid came close to localization without reaching an
    /// undecoded region: its two format copies agree. Not part of the output: Low's
    /// evidence retry runs on it.
    pub near_qr: bool,
}
impl Regions {
    pub fn add(&mut self, format: &str, polygon: Quad, score: f32, support: usize) {
        if polygon.iter().flatten().any(|v| !v.is_finite()) || area(&polygon).abs() < 4. {
            return;
        }
        let region = Region {
            format: format.into(),
            text: String::new(),
            polygon,
            localization_score: score,
            support,
        };
        if let Some(old) = self
            .candidates
            .iter_mut()
            .find(|r| r.format == format && overlap(&r.polygon, &polygon) >= 0.7)
        {
            if score > old.localization_score {
                *old = region;
            }
        } else if self.candidates.len() < MAX_CANDIDATES {
            self.candidates.push(region);
        } else {
            self.limited = true;
        }
    }
    pub fn finish(mut self, decoded: &[Detection]) -> (Vec<Region>, bool) {
        self.candidates.retain(|r| {
            !decoded
                .iter()
                .any(|d| d.format == r.format && region_coverage(&r.polygon, &d.polygon) >= 0.7)
        });
        (self.candidates, self.limited)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detection(format: &str, polygon: Quad) -> Detection {
        Detection {
            format: format.into(),
            text: String::new(),
            polygon,
            support: 1,
            error: 0.,
            ..Detection::default()
        }
    }

    const REGION: Quad = [[0., 0.], [100., 0.], [100., 100.], [0., 100.]];

    #[test]
    fn quads_of_both_windings_hold_their_inner_and_border_points() {
        let tilted: Quad = [[10., 0.], [20., 10.], [10., 20.], [0., 10.]];
        let [a, b, c, d] = tilted;
        for quad in [tilted, [d, c, b, a]] {
            assert!(inside(&quad, center(&quad)) && inside(&quad, [15., 5.]));
            assert!(!inside(&quad, [1., 1.]) && box_holds(&quad, [1., 1.], 0.));
            assert!(!box_holds(&quad, [22., 1.], 1.) && box_holds(&quad, [22., 1.], 2.));
        }
    }

    #[test]
    fn small_decoded_result_inside_aggregate_keeps_region() {
        let small = [[0., 0.], [20., 0.], [20., 20.], [0., 20.]];
        let mut regions = Regions::default();
        regions.add("QRCode", REGION, 1., 1);
        let (remaining, limited) = regions.finish(&[detection("QRCode", small)]);
        assert_eq!(remaining.len(), 1);
        assert!(!limited);
        assert!(region_coverage(&REGION, &small) < 0.7);
    }

    #[test]
    fn fully_covered_region_is_removed() {
        let mut regions = Regions::default();
        regions.add("QRCode", REGION, 1., 1);
        let (remaining, _) = regions.finish(&[detection("QRCode", REGION)]);
        assert!(remaining.is_empty());
    }

    #[test]
    fn different_format_does_not_suppress_region() {
        let mut regions = Regions::default();
        regions.add("QRCode", REGION, 1., 1);
        let (remaining, _) = regions.finish(&[detection("DataMatrix", REGION)]);
        assert_eq!(remaining.len(), 1);
    }

    #[test]
    fn reversed_quad_with_same_geometry_suppresses_region() {
        let reversed = [[0., 100.], [100., 100.], [100., 0.], [0., 0.]];
        assert!(region_coverage(&REGION, &reversed) >= 0.99);
        let mut regions = Regions::default();
        regions.add("QRCode", REGION, 1., 1);
        let (remaining, _) = regions.finish(&[detection("QRCode", reversed)]);
        assert!(remaining.is_empty());
    }
}
