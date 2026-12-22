//! The boxes whose unread rows core tries again.
use super::{Image, Proposal, Quad};
use crate::geometry::lerp;
use barcode_research_core::numeric::{f64_f32, f64_usize, usize_f64};

/// Edges along one row that a box needs: most of a long retail symbol's 60.
const EDGES: usize = 48;
/// The least contrast of such a row, in gray levels, and the share of it by which an edge
/// passes the middle level.
const CONTRAST: f64 = 20.;
const HYSTERESIS: f64 = 0.06;

/// One bit per box of `proposals` that has the edges of bars; the bit after the last box
/// stands for the whole frame.
pub(super) fn retry_mask(image: Image<'_>, proposals: &[Proposal]) -> u64 {
    let mut mask = 0;
    for (i, proposal) in proposals.iter().enumerate() {
        if has_bars(image, proposal.polygon) {
            mask |= 1_u64 << i;
        }
    }
    if proposals.len() < 64 {
        mask |= 1_u64 << proposals.len();
    }
    mask
}

/// Whether one of four rows along either axis of box `q`, an eighth longer than it at both
/// ends, has [`EDGES`] edges.
fn has_bars(image: Image<'_>, q: Quad) -> bool {
    (0..2).any(|axis| {
        let corner = |k: usize| q[(axis + k) % 4];
        [0.2, 0.4, 0.6, 0.8].into_iter().any(|share| {
            let from = lerp(corner(0), corner(3), share);
            let to = lerp(corner(1), corner(2), share);
            let length = (to[0] - from[0]).hypot(to[1] - from[1]);
            let count = f64_usize((length * 1.25).ceil()).clamp(64, 2048);
            let row: Vec<f32> = (0..count)
                .map(|i| {
                    let [x, y] = lerp(
                        from,
                        to,
                        -0.125 + 1.25 * usize_f64(i) / usize_f64(count - 1),
                    );
                    f64_f32(image.bilinear_luminance(x, y))
                })
                .collect();
            edges(&row) >= EDGES
        })
    })
}

/// Crossings of the middle level of `row`, none in a row without contrast.
fn edges(row: &[f32]) -> usize {
    let (low, high) = row.iter().fold((f32::MAX, f32::MIN), |(low, high), v| {
        (low.min(*v), high.max(*v))
    });
    let (low, high) = (f64::from(low), f64::from(high));
    if high - low < CONTRAST {
        return 0;
    }
    let middle = f64::midpoint(low, high);
    let margin = (high - low) * HYSTERESIS;
    let mut light = f64::from(row[0]) > middle;
    let mut count = 0;
    for v in row {
        let v = f64::from(*v);
        if light && v < middle - margin || !light && v > middle + margin {
            light = !light;
            count += 1;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_with_many_edges_and_the_frame_are_retried() {
        let (width, height) = (300, 60);
        let bars = |dark: u8| -> Vec<u8> {
            (0..width * height)
                .map(|i| if i % width % 6 < 3 { dark } else { 200 })
                .collect()
        };
        let proposal = |x0: f64, x1: f64| Proposal {
            polygon: [[x0, 5.], [x1, 5.], [x1, 55.], [x0, 55.]],
            score: 1.,
        };
        let boxes = [proposal(20., 280.), proposal(20., 100.)];
        let mask = |data: &[u8]| {
            let image = Image {
                data,
                width,
                height,
                channels: 1,
                stride: width,
            };
            retry_mask(image, &boxes)
        };
        assert_eq!(mask(&bars(20)), 0b101);
        assert_eq!(mask(&bars(190)), 0b100);
    }
}
