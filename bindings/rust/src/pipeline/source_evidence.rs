//! Evidence of the original pixels against a weakly supported read.
use super::{Error, Image, Quad, checked_image};

/// Visit source interpretations before the checksum can prefer a weaker visual reading.
fn visit_row(
    im: super::ImageView<'_>,
    q: Quad,
    v: f64,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
    mut visit: impl FnMut(barcode_research_core::run_ean::Evidence),
) {
    let point = |u| {
        crate::geometry::lerp(
            crate::geometry::lerp(q[0], q[1], u),
            crate::geometry::lerp(q[3], q[2], u),
            v,
        )
    };
    sampler.sample_limited(im, point(-0.15), point(1.15), 3., 1536);
    for method in 0..3 {
        if method == 1 {
            sampler.adaptive_threshold();
        } else {
            sampler.threshold(method == 0);
        }
        for reverse in [false, true] {
            if reverse {
                sampler.runs.reverse();
            }
            let black = if reverse {
                sampler.first_black ^ sampler.runs.len().is_multiple_of(2)
            } else {
                sampler.first_black
            };
            let total = sampler.runs.iter().sum::<f32>();
            for start in (usize::from(!black)..sampler.runs.len().saturating_sub(59)).step_by(2) {
                if start == 0 {
                    continue;
                }
                let widths = &sampler.runs[start..start + 59];
                let left = sampler.runs[..start].iter().sum::<f32>() / total;
                let symbol_width = widths.iter().sum::<f32>();
                let right = left + symbol_width / total;
                if (left - 0.15 / 1.3).abs() > 0.12 || (right - 1.15 / 1.3).abs() > 0.12 {
                    continue;
                }
                let module = symbol_width / 95.;
                if sampler.runs[start - 1] < module * 4. || sampler.runs[start + 59] < module * 4. {
                    continue;
                }
                if let Some(e) = barcode_research_core::run_ean::decode_visual_evidence(widths) {
                    visit(e);
                }
            }
            if reverse {
                sampler.runs.reverse();
            }
        }
    }
}

/// Withhold a support-two long read only when separated original strips agree
/// strongly on an invalid rival and do not provide the same support for the claim.
pub(crate) fn strong_invalid_rival(
    image: Image<'_>,
    q: Quad,
    expected: [u8; 13],
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> std::result::Result<bool, Error> {
    let im = checked_image(image)?;
    let along = [0, 1].map(|i| (q[1][i] - q[0][i] + q[2][i] - q[3][i]) * 0.5);
    let across = [0, 1].map(|i| (q[3][i] - q[0][i] + q[2][i] - q[1][i]) * 0.5);
    let height = (along[0] * across[1] - along[1] * across[0]).abs() / along[0].hypot(along[1]);
    if !height.is_finite() || 0.6 * height < 2. {
        return Ok(false);
    }
    let mut claims: Vec<([u8; 13], u8)> = Vec::new();
    for (i, v) in [0.2, 0.5, 0.8].into_iter().enumerate() {
        visit_row(im, q, v, sampler, |e| {
            if e.cost > 0.06 || e.gap < 0.10 {
                return;
            }
            if let Some((_, rows)) = claims.iter_mut().find(|(d, _)| *d == e.digits) {
                *rows |= 1 << i;
            } else {
                claims.push((e.digits, 1 << i));
            }
        });
    }
    let mut rival = false;
    for (digits, rows) in claims {
        // Bits 0 and 2 are the outer strips (60% of the symbol height apart).
        let separated = rows & 0b101 == 0b101 || (rows.count_ones() >= 2 && 0.3 * height >= 2.);
        if separated {
            if digits == expected {
                return Ok(false);
            }
            rival |= !barcode_research_core::ean::checksum(&digits);
        }
    }
    Ok(rival)
}
