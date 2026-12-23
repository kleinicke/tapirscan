//! How far the rows of an upright crop sink from its left to its right edge.
//!
//! A crop is laid out along a start guard that is only a few rows high, so its rows can
//! drift by more than their height over the length of the symbol. Borders between rows
//! change many modules at once: with the right drift they line up across the crop.
use crate::multiformat::numeric::{f32_isize, isize_f32, usize_f32};

/// Columns of blocks whose row borders are compared.
const BLOCKS: usize = 12;
/// Largest drift as a share of the crop's width: 19 of 20 crops of test photos drift less.
const MOST: f32 = 0.08;
/// Least gain in how well the row borders line up over rows without a drift: below it,
/// the test photos read as well from crops that are not laid out anew.
const LEAST_GAIN: f32 = 1.3;

/// How many pixels lower the rows end at the right edge of a crop than they begin at the
/// left one, unless they are level.
pub(super) fn measure(pixels: &[u8], w: usize, h: usize) -> Option<f32> {
    let block = w / BLOCKS;
    if block == 0 || h < 8 {
        return None;
    }
    // The change from each line to the next in every block, around its mean.
    let changes: Vec<Vec<f32>> = (0..BLOCKS)
        .map(|b| {
            let part = |y: usize| &pixels[y * w + b * block..][..block];
            let mut changes: Vec<f32> = (0..h - 1)
                .map(|y| {
                    let pairs = part(y).iter().zip(part(y + 1));
                    pairs.map(|(a, b)| f32::from(a.abs_diff(*b))).sum()
                })
                .collect();
            let mean = changes.iter().sum::<f32>() / usize_f32(h - 1);
            for change in &mut changes {
                *change -= mean;
            }
            changes
        })
        .collect();
    let mut sums = vec![0f32; h - 1];
    let mut aligned = |drift: isize| -> f32 {
        sums.fill(0.);
        for (b, changes) in changes.iter().enumerate() {
            let at = (usize_f32(b) + 0.5) / usize_f32(BLOCKS);
            let shift = f32_isize((isize_f32(drift) * at).round());
            let (from, to) = (shift.max(0).unsigned_abs(), (-shift).max(0).unsigned_abs());
            for (sum, change) in sums.iter_mut().skip(to).zip(changes.iter().skip(from)) {
                *sum += change;
            }
        }
        sums.iter().map(|v| v * v).sum()
    };
    let level = aligned(0);
    let most = f32_isize(MOST * usize_f32(w));
    (-most..=most)
        .map(|drift| (aligned(drift), drift))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|&(best, _)| best > level * LEAST_GAIN)
        .map(|(_, drift)| isize_f32(drift))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_borders_of_sloping_rows_tell_their_drift() {
        // Rows of eight lines with their own bars, sinking by 20 pixels over the crop.
        let (w, h) = (480, 72);
        let slope = |drift: usize| -> Vec<u8> {
            (0..w * h)
                .map(|i| {
                    let row = (i / w + 40 - i % w * drift / w) / 8;
                    let bar = (i % w / 4 * 7919 + row * 104_729) % 1009;
                    if bar < 505 { 30 } else { 220 }
                })
                .collect()
        };
        assert_eq!(measure(&slope(0), w, h), None);
        let drift = measure(&slope(20), w, h).expect("the rows sink");
        assert!((drift - 20.).abs() <= 2., "{drift}");
    }
}
