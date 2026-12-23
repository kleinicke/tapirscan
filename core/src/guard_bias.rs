//! Bar and space growth estimated from the guard widths of an EAN-13 symbol.
#![forbid(unsafe_code)]
#[cfg(test)]
use crate::run_ean::{Evidence, decode_evidence};

/// Diagnostic observed bar/space bias from guard widths only. Never selected by
/// expected digits or checksum. Missing transitions/guards are not synthesized.
#[cfg(test)]
#[must_use]
pub fn decode_guard_bias(widths: &[f32]) -> Option<Evidence> {
    decode_evidence(&guard_bias_widths(widths)?)
}
pub(crate) fn guard_bias_widths(widths: &[f32]) -> Option<[f32; 59]> {
    guard_bias_widths_global(widths).or_else(|| guard_bias_widths_spatial(widths))
}
fn guard_bias_widths_global(widths: &[f32]) -> Option<[f32; 59]> {
    if widths.len() != 59 || widths.iter().any(|v| !v.is_finite() || *v <= 0.) {
        return None;
    }
    let module = widths.iter().sum::<f32>() / 95.;
    let mut black = [
        widths[0], widths[2], widths[28], widths[30], widths[56], widths[58],
    ];
    let mut white = [widths[1], widths[27], widths[29], widths[31], widths[57]];
    black.sort_by(f32::total_cmp);
    white.sort_by(f32::total_cmp);
    let b = f32::midpoint(black[2], black[3]);
    let w = white[2];
    let bias = (b - w) * 0.5;
    let pitch = f32::midpoint(b, w);
    if !module.is_finite()
        || module < 0.8
        || bias.abs() < 0.04 * module
        || bias.abs() > 0.4 * module
    {
        return None;
    }
    if !(0.7 * module..=1.3 * module).contains(&pitch) {
        return None;
    }
    if black
        .iter()
        .any(|v| (v - bias - pitch).abs() > 0.35 * module)
        || white
            .iter()
            .any(|v| (v + bias - pitch).abs() > 0.35 * module)
    {
        return None;
    }
    let corrected: [f32; 59] =
        std::array::from_fn(|i| widths[i] - if i % 2 == 0 { bias } else { -bias });
    Some(corrected)
}

/// Estimate slowly varying bar/space growth from the three observed guard groups.
/// No payload hypotheses determine correction, positions, or interpolation.
fn guard_bias_widths_spatial(widths: &[f32]) -> Option<[f32; 59]> {
    if widths.len() != 59 || widths.iter().any(|v| !v.is_finite() || *v <= 0.) {
        return None;
    }
    let total = widths.iter().sum::<f32>();
    let module = total / 95.;
    if module < 0.8 {
        return None;
    }
    let groups: [&[usize]; 3] = [&[0, 1, 2], &[27, 28, 29, 30, 31], &[56, 57, 58]];
    let mut bias = [0.; 3];
    let mut pitch = [0.; 3];
    let mut anchors = [0.; 3];
    let mut centers = [0.; 59];
    let mut offset = 0.;
    for (i, &w) in widths.iter().enumerate() {
        centers[i] = offset + w * 0.5;
        offset += w;
    }
    for (k, ids) in groups.iter().enumerate() {
        let (mut black, mut white, mut nb, mut nw) = (0., 0., 0., 0.);
        for &i in *ids {
            if i % 2 == 0 {
                black += widths[i];
                nb += 1.;
            } else {
                white += widths[i];
                nw += 1.;
            }
        }
        black /= nb;
        white /= nw;
        bias[k] = (black - white) * 0.5;
        pitch[k] = f32::midpoint(black, white);
        if !(0.55 * module..=1.8 * module).contains(&pitch[k]) || bias[k].abs() > 0.4 * pitch[k] {
            return None;
        }
        for &i in *ids {
            let corrected = widths[i] - if i % 2 == 0 { bias[k] } else { -bias[k] };
            if (corrected - pitch[k]).abs() > 0.35 * pitch[k] {
                return None;
            }
        }
        anchors[k] =
            ids.iter().map(|&i| centers[i]).sum::<f32>() / crate::numeric::usize_f32(ids.len());
    }
    if bias.iter().zip(pitch).all(|(&b, p)| b.abs() < 0.04 * p) {
        return None;
    }
    let corrected = std::array::from_fn(|i| {
        let k = usize::from(centers[i] > anchors[1]);
        let t = ((centers[i] - anchors[k]) / (anchors[k + 1] - anchors[k])).clamp(0., 1.);
        let b = bias[k] + t * (bias[k + 1] - bias[k]);
        widths[i] - if i % 2 == 0 { b } else { -b }
    });
    Some(corrected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ean, run_ean::tests::runs};
    #[expect(
        clippy::float_cmp,
        reason = "Encoded samples are binary and equal decoder costs are exact ambiguity ties; epsilon matching would change accepted identities."
    )]
    fn observed(d: [u8; 13], v_shape: bool) -> Vec<f32> {
        let bits = ean::encode(&d);
        let mut widths = Vec::new();
        let mut previous = bits[0];
        let mut n = 0.;
        for b in bits {
            if b != previous {
                widths.push(n);
                n = 0.;
                previous = b;
            }
            n += 3.;
        }
        widths.push(n);
        let total = widths.iter().sum::<f32>();
        let mut offset = 0.;
        for (i, w) in widths.iter_mut().enumerate() {
            let t = (offset + *w * 0.5) / total;
            offset += *w;
            let edge_offset = if v_shape {
                1.05 * (4. * (t - 0.5).abs() - 1.)
            } else {
                1.05 * (1. - 2. * t)
            };
            *w += if i % 2 == 0 {
                edge_offset
            } else {
                -edge_offset
            };
        }
        widths
    }
    #[test]
    fn guard_bias_is_observed_bounded_and_never_repairs_checksum() {
        let d = [5, 9, 0, 1, 2, 3, 4, 1, 2, 3, 4, 5, 7];
        for bias in [-1., 1.] {
            let r: Vec<_> = runs(&d)
                .iter()
                .enumerate()
                .map(|(i, v)| v + if i % 2 == 0 { bias } else { -bias })
                .collect();
            assert_eq!(decode_guard_bias(&r).unwrap().digits, d);
            let mut bad = d;
            bad[12] = 8;
            let r: Vec<_> = runs(&bad)
                .iter()
                .enumerate()
                .map(|(i, v)| v + if i % 2 == 0 { bias } else { -bias })
                .collect();
            assert!(decode_guard_bias(&r).is_none());
        }
        assert!(decode_guard_bias(&[]).is_none());
        assert!(decode_guard_bias(&[f32::NAN; 59]).is_none());
        assert!(decode_guard_bias(&runs(&d)).is_none());
        let mut r = runs(&d);
        for (i, v) in r.iter_mut().enumerate() {
            *v += if i % 2 == 0 { 1. } else { -1. }
        }
        r[0] += 2.;
        assert!(decode_guard_bias(&r).is_none());
    }
    #[test]
    fn guard_observations_correct_varying_growth_without_checksum_repair() {
        let good = [5, 9, 0, 1, 2, 3, 4, 1, 2, 3, 4, 5, 7];
        let mut bad = good;
        bad[12] = 8;
        for v in [false, true] {
            let widths = observed(good, v);
            assert!(guard_bias_widths_spatial(&widths).is_some());
            assert_eq!(decode_guard_bias(&widths).unwrap().digits, good);
            assert!(decode_guard_bias(&observed(bad, v)).is_none());
        }
        assert!(guard_bias_widths_spatial(&[1.; 59]).is_none());
        assert!(guard_bias_widths_spatial(&[f32::NAN; 59]).is_none());
        let mut broken = observed(good, false);
        broken[1] *= 4.;
        assert!(guard_bias_widths_spatial(&broken).is_none());
    }
}
