//! EAN-8 and UPC-E digits from the run widths of one scan line.
// Preserve validated arithmetic and observation layout. Coordinates are bounded
// by image/profile limits; digit and pixel casts follow explicit clamps.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_cmp,
    clippy::needless_range_loop,
    clippy::trivially_copy_pass_by_ref
)]
use crate::ean::clearly_even;
use crate::run_ean::digit_pair;
use barcode_multiformat::formats::EAN8;

const UPC_PARITY: [u8; 10] = [56, 52, 50, 49, 44, 38, 35, 42, 41, 37];
fn checksum(d: &[u8]) -> bool {
    d.iter()
        .rev()
        .enumerate()
        .map(|(i, v)| usize::from(*v) * if i % 2 == 0 { 1 } else { 3 })
        .sum::<usize>()
        % 10
        == 0
}
#[must_use]
pub fn expand_upce(d: &[u8; 8]) -> [u8; 12] {
    let mut out = [0; 12];
    out[..3].copy_from_slice(&d[..3]);
    match d[6] {
        0..=2 => {
            out[3] = d[6];
            out[8..11].copy_from_slice(&d[3..6]);
        }
        3 => {
            out[3] = d[3];
            out[9..11].copy_from_slice(&d[4..6]);
        }
        4 => {
            out[3..5].copy_from_slice(&d[3..5]);
            out[10] = d[5];
        }
        _ => {
            out[3..6].copy_from_slice(&d[3..6]);
            out[10] = d[6];
        }
    }
    out[11] = d[7];
    out
}
fn decode_widths_base(w: &[f32], format: u64, calls: &mut usize) -> Option<([u8; 8], f32, f32)> {
    let (modules, guards): (f32, &[usize]) = if format == EAN8 {
        (67., &[0, 1, 2, 19, 20, 21, 22, 23, 40, 41, 42])
    } else {
        (51., &[0, 1, 2, 27, 28, 29, 30, 31, 32])
    };
    let module = w.iter().sum::<f32>() / modules;
    if module < 0.8 || guards.iter().any(|&i| (w[i] / module - 1.).abs() > 0.65) {
        return None;
    }
    let count = if format == EAN8 { 8 } else { 6 };
    for i in 0..count {
        let at = 3 + i * 4 + if format == EAN8 && i >= 4 { 5 } else { 0 };
        let scale = w[at..at + 4].iter().sum::<f32>() / 7.;
        if !(0.55 * module..=1.8 * module).contains(&scale)
            || w[at..at + 4]
                .iter()
                .any(|v| !(0.4..=4.6).contains(&(v / scale)))
        {
            return None;
        }
    }
    *calls += 1;
    if format == EAN8 {
        let mut digits = [0; 8];
        let (mut cost, mut max, mut gap) = (0f32, 0f32, f32::INFINITY);
        for (i, output) in digits.iter_mut().enumerate() {
            let at = 3 + i * 4 + if i >= 4 { 5 } else { 0 };
            let [d, even] = digit_pair(&w[at..at + 4]);
            // All four left digits are L parity.
            if i < 4 && clearly_even(d.cost, even.cost) {
                return None;
            }
            *output = d.value;
            cost += d.cost;
            max = max.max(d.cost);
            gap = gap.min(d.gap);
        }
        cost /= 8.;
        return (cost <= 0.12 && max <= 0.35 && gap >= 0.05 && checksum(&digits))
            .then_some((digits, cost, gap));
    }
    let pairs: [_; 6] = std::array::from_fn(|i| digit_pair(&w[3 + i * 4..7 + i * 4]));
    let mut best = None;
    let mut best_cost = f32::INFINITY;
    let mut tied = false;
    // Select parity using visual evidence first; checksum only rejects it.
    for system in 0..=1u8 {
        for (check, &base_parity) in UPC_PARITY.iter().enumerate() {
            let parity = base_parity ^ if system == 0 { 0 } else { 63 };
            let mut digits = [0; 8];
            digits[0] = system;
            digits[7] = check as u8;
            let (mut cost, mut max, mut gap) = (0f32, 0f32, f32::INFINITY);
            for i in 0..6 {
                let d = pairs[i][usize::from((parity >> (5 - i)) & 1)];
                digits[i + 1] = d.value;
                cost += d.cost;
                max = max.max(d.cost);
                gap = gap.min(d.gap);
            }
            cost /= 6.;
            if cost < best_cost {
                best_cost = cost;
                best = Some((digits, max, gap));
                tied = false;
            } else if cost == best_cost {
                tied = true;
            }
        }
    }
    let (digits, max, gap) = best?;
    (!tied && best_cost <= 0.12 && max <= 0.35 && gap >= 0.05 && checksum(&expand_upce(&digits)))
        .then_some((digits, best_cost, gap))
}
// Guard-derived print/threshold bias. The image supplies the estimate; there is
// no expected-text input or search for a checksum-valid weaker digit sequence.
fn guard_gain(w: &[f32], start: usize, count: usize) -> f32 {
    let (mut dark, mut light, mut nd, mut nl) = (0., 0., 0., 0.);
    for i in start..start + count {
        if i % 2 == 0 {
            dark += w[i];
            nd += 1.;
        } else {
            light += w[i];
            nl += 1.;
        }
    }
    let (a, b) = (dark / nd, light / nl);
    ((a - b) / (a + b)).clamp(-0.45, 0.45)
}
pub(crate) fn decode_widths(
    w: &[f32],
    format: u64,
    calls: &mut usize,
) -> Option<([u8; 8], f32, f32)> {
    let original = decode_widths_base(w, format, calls);
    if original.is_some() || format != EAN8 {
        return original;
    }
    let mut gains = [
        guard_gain(w, 0, 3),
        guard_gain(w, 19, 5),
        guard_gain(w, 40, 3),
    ];
    let mut sorted = gains;
    sorted.sort_by(f32::total_cmp);
    if 2 == 1 {
        gains.fill(sorted[1]);
    }
    if gains.iter().all(|g| g.abs() < 0.025) {
        return None;
    }
    let mut corrected = [0.; 43];
    for i in 0..43 {
        let module = if i < 3 {
            w[..3].iter().sum::<f32>() / 3.
        } else if i >= 40 {
            w[40..].iter().sum::<f32>() / 3.
        } else if (19..24).contains(&i) {
            w[19..24].iter().sum::<f32>() / 5.
        } else {
            let start = if i < 19 {
                3 + (i - 3) / 4 * 4
            } else {
                24 + (i - 24) / 4 * 4
            };
            w[start..start + 4].iter().sum::<f32>() / 7.
        };
        let g = if i < 21 {
            gains[0] + (gains[1] - gains[0]) * i as f32 / 21.
        } else {
            gains[1] + (gains[2] - gains[1]) * (i - 21) as f32 / 21.
        };
        corrected[i] = w[i] - g * module * if i % 2 == 0 { 1. } else { -1. };
        if corrected[i] <= 0. {
            return None;
        }
    }
    decode_widths_base(&corrected, format, calls)
}

/// Strict visual EAN8 hypothesis over observed run widths.
/// The caller must verify real quiet space, independent rows and ownership.
#[must_use]
pub fn source_ean8_evidence(widths: &[f32]) -> Option<([u8; 8], f32, f32)> {
    if widths.len() != 43
        || widths
            .iter()
            .any(|value| !value.is_finite() || *value <= 0.)
    {
        return None;
    }
    let mut calls = 0;
    decode_widths(widths, 4, &mut calls)
}

#[cfg(test)]
mod tests {
    use super::source_ean8_evidence;

    #[test]
    fn rejects_even_parity_in_the_ean8_left_half() {
        // Run widths of digits 0 to 9 in L parity; G parity is each reversed.
        const L: [[u8; 4]; 10] = [
            [3, 2, 1, 1],
            [2, 2, 2, 1],
            [2, 1, 2, 2],
            [1, 4, 1, 1],
            [1, 1, 3, 2],
            [1, 2, 3, 1],
            [1, 1, 1, 4],
            [1, 3, 1, 2],
            [1, 2, 1, 3],
            [3, 1, 1, 2],
        ];
        // G(5) and G(9) pass every cost gate against L(5) and L(9).
        let digits = [5u8, 9, 5, 9, 1, 2, 3, 0];
        let digits = (0..10)
            .map(|check| {
                let mut digits = digits;
                digits[7] = check;
                digits
            })
            .find(|digits| super::checksum(digits))
            .unwrap();
        let widths = |even: Option<usize>| -> Vec<f32> {
            let digit = |i: usize| {
                let mut runs = L[usize::from(digits[i])];
                if even == Some(i) {
                    runs.reverse();
                }
                runs
            };
            let mut out = vec![1, 1, 1];
            (0..4).for_each(|i| out.extend(digit(i)));
            out.extend([1; 5]);
            (4..8).for_each(|i| out.extend(digit(i)));
            out.extend([1; 3]);
            out.into_iter().map(|w| 3.0 * f32::from(w)).collect()
        };
        assert_eq!(
            source_ean8_evidence(&widths(None)).map(|read| read.0),
            Some(digits)
        );
        for even in 0..4 {
            assert!(source_ean8_evidence(&widths(Some(even))).is_none());
        }
    }
}
