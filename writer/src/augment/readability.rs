//! Readability margin: how far the final pixels at each module centre sit from
//! the threshold between the local light and dark levels.
//!
//! A reader that binarizes the image and samples module centres decodes a
//! module correctly when its centre lands on the right side of the threshold.
//! For every module centre of the undamaged symbol we therefore sample the
//! finished image (after geometry, blur, resampling, noise and JPEG) and
//! measure
//!
//! ```text
//! margin = 2 (v - T) / (L - D)   for a light module
//! margin = 2 (T - v) / (L - D)   for a dark module
//! ```
//!
//! where `L` and `D` are the mean light and dark levels of the module centres
//! within a few modules and `T = (L + D) / 2`. A margin of 1 is a module as
//! clean as the local average, 0 sits on the threshold and a negative margin is
//! on the wrong side. Discretization of rotated or tilted codes, blur and noise
//! all show up here, because they all move the centre value towards the
//! threshold.

// Pixel indices and measures convert between integers and `f32`; images stay far below 2^24.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use super::filters::bilinear_by;
use crate::Image;
use crate::render::luma_f;

/// Module centres closer than this (in modules) to an edge of their module
/// are skipped: their expected color is ambiguous.
const EDGE: f32 = 0.25;
/// Scan lines checked across a linear code.
pub(super) const LINES: u8 = 5;
/// Side of the bins (in modules) that set the local light and dark levels;
/// each module uses its own bin and the eight around it.
const BIN: f32 = 4.0;

/// One module centre to check.
#[derive(Clone, Copy, Debug)]
pub(super) struct Probe {
    /// Position in symbol modules.
    pub cell: (f32, f32),
    /// Canvas position in pixels; `None` when it is off the canvas or on the
    /// hidden side of a curved label.
    pub pos: Option<(f32, f32)>,
    /// Dark in the undamaged symbol.
    pub dark: bool,
    /// Neither damaged nor occluded.
    pub intact: bool,
    /// Scan line of a linear code, 0 otherwise.
    pub line: u8,
}

/// Readability summary of one code.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Score {
    pub margin: f32,
    pub margin_p5: f32,
    pub errors: f32,
    pub contrast: f32,
    pub visible: f32,
}

/// Module centres of an undamaged symbol: `points` yields (u, v, line) in
/// symbol modules, `dark` is the symbol's color lookup. Centres whose color
/// changes within [`EDGE`] are dropped; `x_only` checks that along x only
/// (linear codes, whose bars span the full height).
pub(super) fn probes(
    points: impl Iterator<Item = (f32, f32, u8)>,
    dark: impl Fn(f32, f32) -> bool,
    x_only: bool,
) -> Vec<Probe> {
    let d = EDGE * std::f32::consts::FRAC_1_SQRT_2;
    let around: &[(f32, f32)] = if x_only {
        &[(-EDGE, 0.0), (EDGE, 0.0)]
    } else {
        &[
            (-EDGE, 0.0),
            (EDGE, 0.0),
            (0.0, -EDGE),
            (0.0, EDGE),
            (-d, -d),
            (d, -d),
            (-d, d),
            (d, d),
        ]
    };
    points
        .filter_map(|(u, v, line)| {
            let c = dark(u, v);
            around
                .iter()
                .all(|&(du, dv)| dark(u + du, v + dv) == c)
                .then_some(Probe {
                    cell: (u, v),
                    pos: None,
                    dark: c,
                    intact: true,
                    line,
                })
        })
        .collect()
}

/// Luminance of the final image at a canvas point, bilinear between pixel
/// centres. Transparent pixels count as seen over white.
fn luminance(img: &Image, (x, y): (f32, f32)) -> f32 {
    let (w, h) = (img.width, img.height);
    let px = |i: usize, j: usize| -> f32 {
        let k = (j * w + i) * img.channels;
        if img.channels == 1 {
            f32::from(img.data[k])
        } else {
            let v = luma_f([k, k + 1, k + 2].map(|i| f32::from(img.data[i])));
            255.0 + (v - 255.0) * f32::from(img.data[k + 3]) / 255.0
        }
    };
    bilinear_by(w, h, x - 0.5, y - 0.5, px)
}

/// Score a code on the final image. Linear codes report their best scan line.
pub(super) fn score(probes: &[Probe], img: &Image) -> Score {
    let values: Vec<Option<f32>> = probes
        .iter()
        .map(|p| p.pos.map(|q| luminance(img, q)))
        .collect();
    let lines = probes.iter().map(|p| p.line).max().map_or(1, |m| m + 1);
    let mut best: Option<Score> = None;
    for line in 0..lines {
        let idx: Vec<usize> = (0..probes.len())
            .filter(|&i| probes[i].line == line)
            .collect();
        let s = score_line(probes, &values, &idx);
        if best.is_none_or(|b| (s.margin, -s.errors) > (b.margin, -b.errors)) {
            best = Some(s);
        }
    }
    best.unwrap_or(Score {
        margin: -1.0,
        margin_p5: -1.0,
        errors: 1.0,
        contrast: 0.0,
        visible: 0.0,
    })
}

fn score_line(probes: &[Probe], values: &[Option<f32>], idx: &[usize]) -> Score {
    // Light and dark sums per bin, from intact visible probes only.
    let (mut nbx, mut nby) = (1usize, 1usize);
    for &i in idx {
        let (u, v) = probes[i].cell;
        nbx = nbx.max((u.max(0.0) / BIN) as usize + 1);
        nby = nby.max((v.max(0.0) / BIN) as usize + 1);
    }
    let bin = |i: usize| {
        let (u, v) = probes[i].cell;
        (
            ((u.max(0.0) / BIN) as usize).min(nbx - 1),
            ((v.max(0.0) / BIN) as usize).min(nby - 1),
        )
    };
    // [light sum, light count, dark sum, dark count]
    let mut bins = vec![[0.0f32; 4]; nbx * nby];
    let mut global = [0.0f32; 4];
    for &i in idx {
        if let (true, Some(v)) = (probes[i].intact, values[i]) {
            let (bx, by) = bin(i);
            let k = if probes[i].dark { 2 } else { 0 };
            for s in [&mut bins[by * nbx + bx], &mut global] {
                s[k] += v;
                s[k + 1] += 1.0;
            }
        }
    }
    let mean = |s: &[f32; 4], k: usize| (s[k + 1] > 0.0).then(|| s[k] / s[k + 1]);
    let (gl, gd) = (mean(&global, 0), mean(&global, 2));
    let contrast = match (gl, gd) {
        (Some(l), Some(d)) => (l - d).abs(),
        _ => 0.0,
    };
    let mut margins = Vec::with_capacity(idx.len());
    let mut wrong = 0usize;
    let mut seen = 0usize;
    for &i in idx {
        let Some(v) = values[i] else {
            // Off the canvas or turned away: as bad as a module can be.
            wrong += 1;
            if probes[i].intact {
                margins.push(-1.0);
            }
            continue;
        };
        seen += 1;
        let (bx, by) = bin(i);
        let mut local = [0.0f32; 4];
        for y in by.saturating_sub(1)..(by + 2).min(nby) {
            for x in bx.saturating_sub(1)..(bx + 2).min(nbx) {
                for (a, b) in local.iter_mut().zip(&bins[y * nbx + x]) {
                    *a += b;
                }
            }
        }
        let m = match (mean(&local, 0).or(gl), mean(&local, 2).or(gd)) {
            (Some(l), Some(d)) if (l - d).abs() >= 1.0 => {
                let t = f32::midpoint(l, d);
                let m = 2.0 * (v - t) / (l - d);
                if probes[i].dark { -m } else { m }
            }
            _ => -1.0,
        };
        if m <= 0.0 {
            wrong += 1;
        }
        if probes[i].intact {
            margins.push(m);
        }
    }
    margins.sort_unstable_by(f32::total_cmp);
    let pick = |q: f32| {
        margins
            .get(((margins.len() as f32 - 1.0) * q).round() as usize)
            .copied()
            .unwrap_or(-1.0)
    };
    Score {
        margin: pick(0.0),
        margin_p5: pick(0.05),
        errors: if idx.is_empty() {
            1.0
        } else {
            wrong as f32 / idx.len() as f32
        },
        contrast,
        visible: if idx.is_empty() {
            0.0
        } else {
            seen as f32 / idx.len() as f32
        },
    }
}
