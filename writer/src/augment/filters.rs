//! Whole-canvas photometric effects on `f32` planes (0-255 scale).

// Pixel indices and kernel radii convert between `usize`/`isize` and `f32`;
// canvas sizes stay far below 2^24, so the conversions are exact.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap
)]

use super::Effects;
use super::rng::Rng;
use crate::render::luma_f;

/// Planar image: `channels` color planes of `width * height` samples, plus an
/// alpha plane on a transparent canvas.
#[derive(Clone, Debug)]
#[allow(clippy::struct_field_names)] // `Planes::planes` is the plane list itself
pub(crate) struct Planes {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) planes: Vec<Vec<f32>>,
    /// Opacity (0-255) of a transparent canvas, `None` for an opaque one.
    /// While it is there, the color planes are premultiplied by it, up to
    /// [`Planes::unpremultiply`].
    pub(crate) alpha: Option<Vec<f32>>,
}

impl Planes {
    pub(crate) fn new(width: usize, height: usize, channels: usize) -> Self {
        Self {
            width,
            height,
            planes: vec![vec![0.0; width * height]; channels],
            alpha: None,
        }
    }

    /// Apply a spatial filter to every plane, alpha included: with
    /// premultiplied color that blurs and resamples transparency correctly.
    fn each(&mut self, mut f: impl FnMut(&mut [f32], usize, usize)) {
        let (w, h) = (self.width, self.height);
        for p in self.planes.iter_mut().chain(&mut self.alpha) {
            f(p, w, h);
        }
    }

    /// Turn premultiplied color into straight color. Fully transparent pixels
    /// become white, for viewers that ignore alpha.
    pub(crate) fn unpremultiply(&mut self) {
        let Some(alpha) = &self.alpha else { return };
        for p in &mut self.planes {
            for (v, &a) in p.iter_mut().zip(alpha) {
                *v = if a < 0.5 { 255.0 } else { *v * 255.0 / a };
            }
        }
    }
}

/// Share of the light that still reaches the darkest spot of a vignette or
/// shadow: scattered ambient light. The gradient is not limited by it.
const AMBIENT: f32 = 0.15;

/// Multiply by a smooth light field: linear gradient (mean-neutral: it
/// brightens one side by as much as it darkens the other), vignette and a soft
/// shadow edge over an ambient floor; then add a glare spot. Every position,
/// angle and size comes from `e`.
pub(crate) fn illuminate(img: &mut Planes, e: &Effects) {
    let (gradient, vignette, shadow) = (e.gradient, e.vignette, e.shadow);
    let glare = e.glare.strength;
    if gradient <= 0.0 && vignette <= 0.0 && shadow <= 0.0 && glare <= 0.0 {
        return;
    }
    let (w, h) = (img.width as f32, img.height as f32);
    let shorter = w.min(h);
    let (gy, gx) = e.gradient_angle.to_radians().sin_cos();
    let (sy, sx) = e.shadow_angle.to_radians().sin_cos();
    let s_off = e.shadow_offset * shorter;
    let soft = e.shadow_softness * shorter;
    let (glx, gly) = (e.glare.x * w, e.glare.y * h);
    let gls = e.glare.radius * shorter;
    let diag = w.hypot(h) / 2.0;
    let mut field = vec![0.0f32; img.width * img.height];
    let mut add = vec![0.0f32; if glare > 0.0 { field.len() } else { 0 }];
    for y in 0..img.height {
        let fy = y as f32 + 0.5 - h / 2.0;
        for x in 0..img.width {
            let fx = x as f32 + 0.5 - w / 2.0;
            let lit = 1.0 + gradient * (fx * gx + fy * gy) / diag;
            let mut m = 1.0 - vignette * (fx * fx + fy * fy) / (diag * diag);
            if shadow > 0.0 {
                let t = ((fx * sx + fy * sy - s_off) / soft).clamp(-1.0, 1.0);
                m *= 1.0 - shadow * 0.5 * (1.0 + t);
            }
            field[y * img.width + x] = lit.max(0.0) * (AMBIENT + (1.0 - AMBIENT) * m.max(0.0));
            if glare > 0.0 {
                let d2 = ((x as f32 - glx).powi(2) + (y as f32 - gly).powi(2)) / (2.0 * gls * gls);
                add[y * img.width + x] = glare * (-d2).exp();
            }
        }
    }
    for p in &mut img.planes {
        for (i, v) in p.iter_mut().enumerate() {
            *v *= field[i];
            if let Some(&g) = add.get(i) {
                // Premultiplied white on a transparent canvas.
                let white = img.alpha.as_ref().map_or(255.0, |a| a[i]);
                *v += (white - *v) * g;
            }
        }
    }
}

/// Separable Gaussian blur.
pub(crate) fn gaussian(img: &mut Planes, sigma: f32) {
    if sigma < 0.15 {
        return;
    }
    let r = (sigma * 3.0).ceil() as usize;
    let mut k: Vec<f32> = (0..=2 * r)
        .map(|i| {
            let d = i as f32 - r as f32;
            (-d * d / (2.0 * sigma * sigma)).exp()
        })
        .collect();
    let sum: f32 = k.iter().sum();
    for v in &mut k {
        *v /= sum;
    }
    img.each(|p, w, h| {
        convolve_rows(p, w, h, &k);
        let mut t = transpose(p, w, h);
        convolve_rows(&mut t, h, w, &k);
        p.copy_from_slice(&transpose(&t, h, w));
    });
}

fn convolve_rows(p: &mut [f32], w: usize, h: usize, k: &[f32]) {
    let r = k.len() / 2;
    let mut row = vec![0.0; w + 2 * r];
    for y in 0..h {
        let src = &mut p[y * w..(y + 1) * w];
        // Clamp-to-edge padding.
        for (i, v) in row.iter_mut().enumerate() {
            *v = src[i.saturating_sub(r).min(w - 1)];
        }
        for (x, out) in src.iter_mut().enumerate() {
            *out = k.iter().zip(&row[x..x + k.len()]).map(|(a, b)| a * b).sum();
        }
    }
}

fn transpose(p: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![0.0; w * h];
    for y in 0..h {
        for x in 0..w {
            out[x * h + y] = p[y * w + x];
        }
    }
    out
}

fn bilinear(p: &[f32], w: usize, h: usize, x: f32, y: f32) -> f32 {
    bilinear_by(w, h, x, y, |i, j| p[j * w + i])
}

/// Bilinear sample of `px(column, row)` at `(x, y)` in pixel-index
/// coordinates, clamped to the `w` x `h` image.
pub(crate) fn bilinear_by(
    w: usize,
    h: usize,
    x: f32,
    y: f32,
    px: impl Fn(usize, usize) -> f32,
) -> f32 {
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let a = px(x0, y0) + (px(x1, y0) - px(x0, y0)) * fx;
    let b = px(x0, y1) + (px(x1, y1) - px(x0, y1)) * fx;
    a + (b - a) * fy
}

/// Linear motion blur of `length` pixels at `angle` radians.
pub(crate) fn motion(img: &mut Planes, length: f32, angle: f32) {
    if length < 1.0 {
        return;
    }
    let n = length.ceil() as usize + 1;
    let (dx, dy) = (angle.cos(), angle.sin());
    img.each(|p, w, h| {
        let src = p.to_vec();
        for y in 0..h {
            for x in 0..w {
                let mut acc = 0.0;
                for i in 0..n {
                    let t = (i as f32 / (n - 1) as f32 - 0.5) * length;
                    acc += bilinear(&src, w, h, x as f32 + t * dx, y as f32 + t * dy);
                }
                p[y * w + x] = acc / n as f32;
            }
        }
    });
}

/// Defocus: uniform disk of `radius` pixels, via per-row prefix sums.
pub(crate) fn defocus(img: &mut Planes, radius: f32) {
    if radius < 0.5 {
        return;
    }
    let r = radius.round() as isize;
    let spans: Vec<isize> = (-r..=r)
        .map(|dy| {
            ((radius * radius - (dy * dy) as f32).max(0.0))
                .sqrt()
                .round() as isize
        })
        .collect();
    img.each(|p, w, h| {
        let (wi, hi) = (w as isize, h as isize);
        let mut prefix = vec![0.0f32; (w + 1) * h];
        for y in 0..h {
            for x in 0..w {
                prefix[y * (w + 1) + x + 1] = prefix[y * (w + 1) + x] + p[y * w + x];
            }
        }
        for y in 0..hi {
            for x in 0..wi {
                let (mut acc, mut count) = (0.0, 0.0);
                for (k, &s) in spans.iter().enumerate() {
                    let yy = (y + k as isize - r).clamp(0, hi - 1) as usize;
                    let (a, b) = ((x - s).max(0) as usize, (x + s + 1).min(wi) as usize);
                    acc += prefix[yy * (w + 1) + b] - prefix[yy * (w + 1) + a];
                    count += (b - a) as f32;
                }
                p[y as usize * w + x as usize] = acc / count;
            }
        }
    });
}

/// Average down by `factor`, then upscale bilinearly to the original size.
pub(crate) fn resample(img: &mut Planes, factor: f32) {
    if factor <= 1.01 {
        return;
    }
    img.each(|p, w, h| {
        let (sw, sh) = (
            ((w as f32 / factor).ceil() as usize).max(1),
            ((h as f32 / factor).ceil() as usize).max(1),
        );
        let mut small = vec![0.0f32; sw * sh];
        for sy in 0..sh {
            let (y0, y1) = (
                (sy as f32 * factor) as usize,
                (((sy + 1) as f32 * factor) as usize).clamp(1, h),
            );
            for sx in 0..sw {
                let (x0, x1) = (
                    (sx as f32 * factor) as usize,
                    (((sx + 1) as f32 * factor) as usize).clamp(1, w),
                );
                let (x0, y0) = (x0.min(x1 - 1), y0.min(y1 - 1));
                let mut acc = 0.0;
                for y in y0..y1 {
                    acc += p[y * w + x0..y * w + x1].iter().sum::<f32>();
                }
                small[sy * sw + sx] = acc / ((x1 - x0) * (y1 - y0)) as f32;
            }
        }
        for y in 0..h {
            for x in 0..w {
                p[y * w + x] = bilinear(
                    &small,
                    sw,
                    sh,
                    (x as f32 + 0.5) / factor - 0.5,
                    (y as f32 + 0.5) / factor - 0.5,
                );
            }
        }
    });
}

/// Gaussian and signal-dependent (shot) noise.
pub(crate) fn noise(img: &mut Planes, sigma: f32, shot: f32, rng: &mut Rng) {
    if sigma <= 0.0 && shot <= 0.0 {
        return;
    }
    let n = img.width * img.height;
    for i in 0..n {
        // The same noise sample for every channel keeps color noise modest.
        let g = rng.normal();
        for p in &mut img.planes {
            let v = p[i];
            let sd = (sigma * sigma + shot * v.max(0.0)).sqrt();
            p[i] = v + sd * g;
        }
    }
}

/// Impulse noise on about `share` of the pixels, like hot, stuck and dead
/// sensor pixels: each pulls one color channel (every channel of a gray
/// image) part or all of the way to black or white, and demosaicing smears a
/// quarter of that into the four neighbours.
pub(crate) fn salt_pepper(img: &mut Planes, share: f32, rng: &mut Rng) {
    if share <= 0.0 {
        return;
    }
    let (w, h) = (img.width, img.height);
    let count = (share.min(1.0) * (w * h) as f32).round() as usize;
    let ch = img.planes.len();
    for _ in 0..count {
        let i = rng.below(w * h);
        let target = if rng.chance(0.5) { 255.0 } else { 0.0 };
        let strength = rng.range(0.5, 1.0);
        let k = if ch == 1 { 0 } else { rng.below(ch) };
        let (x, y) = (i % w, i / w);
        let p = &mut img.planes[k];
        p[i] += (target - p[i]) * strength;
        let around = [
            (x > 0).then(|| i - 1),
            (x + 1 < w).then(|| i + 1),
            (y > 0).then(|| i - w),
            (y + 1 < h).then(|| i + w),
        ];
        for j in around.into_iter().flatten() {
            p[j] += (target - p[j]) * strength * 0.25;
        }
    }
}

/// Lateral chromatic aberration: red magnified and blue shrunk about the
/// image centre so that they sit `shift` pixels off green in the corners.
/// Gray images are left as they are.
pub(crate) fn chromatic(img: &mut Planes, shift: f32) {
    if shift <= 0.0 || img.planes.len() != 3 {
        return;
    }
    let (w, h) = (img.width, img.height);
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let k = shift / cx.hypot(cy).max(1.0);
    for (plane, s) in [(0, 1.0 + k), (2, 1.0 - k)] {
        let src = img.planes[plane].clone();
        let p = &mut img.planes[plane];
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                // Sample where this color came from.
                p[y * w + x] = bilinear(&src, w, h, cx + fx / s - 0.5, cy + fy / s - 0.5);
            }
        }
    }
}

/// White balance error: red gains and blue loses `0.3 * warmth` (negative
/// `warmth`: a cool cast), green gains `0.1 * tint` (negative: magenta), as
/// from a wrong color temperature. Gray images are left as they are.
pub(crate) fn white_balance(img: &mut Planes, warmth: f32, tint: f32) {
    if (warmth == 0.0 && tint == 0.0) || img.planes.len() != 3 {
        return;
    }
    let gains = [1.0 + 0.3 * warmth, 1.0 + 0.1 * tint, 1.0 - 0.3 * warmth];
    for (p, g) in img.planes.iter_mut().zip(gains) {
        for v in p.iter_mut() {
            *v *= g;
        }
    }
}

/// Gamma curve on 0-255 values.
pub(crate) fn gamma(img: &mut Planes, gamma: f32) {
    if (gamma - 1.0).abs() < 1e-3 {
        return;
    }
    for v in img.planes.iter_mut().flatten() {
        *v = 255.0 * (v.clamp(0.0, 255.0) / 255.0).powf(gamma);
    }
}

const JPEG_LUMA: [u8; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];
const JPEG_CHROMA: [u8; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

/// JPEG-like compression: 8×8 DCT, quantisation with the standard tables at
/// `quality` (1-100, 0 = off), inverse DCT. Color images are processed in `YCbCr`
/// with 4:2:0 chroma subsampling (chroma averaged over 2×2 pixels).
pub(crate) fn jpeg(img: &mut Planes, quality: u8) {
    if quality == 0 {
        return;
    }
    let q = u32::from(quality);
    let scale = if q < 50 { 5000 / q } else { 200 - 2 * q };
    let table = |base: &[u8; 64]| -> [f32; 64] {
        std::array::from_fn(|i| ((u32::from(base[i]) * scale + 50) / 100).clamp(1, 255) as f32)
    };
    let (ql, qc) = (table(&JPEG_LUMA), table(&JPEG_CHROMA));
    let c: [f32; 64] = std::array::from_fn(|i| {
        let (k, n) = ((i / 8) as f32, (i % 8) as f32);
        let a = if k == 0.0 {
            (1.0f32 / 8.0).sqrt()
        } else {
            (2.0f32 / 8.0).sqrt()
        };
        a * ((2.0 * n + 1.0) * k * std::f32::consts::PI / 16.0).cos()
    });
    let color = img.planes.len() == 3;
    let (w, h) = (img.width, img.height);
    if color {
        to_ycbcr(img, true);
        for p in &mut img.planes[1..] {
            for by in (0..h).step_by(2) {
                for bx in (0..w).step_by(2) {
                    let idx: Vec<usize> = [(0, 0), (1, 0), (0, 1), (1, 1)]
                        .iter()
                        .filter(|&&(dx, dy)| bx + dx < w && by + dy < h)
                        .map(|&(dx, dy)| (by + dy) * w + bx + dx)
                        .collect();
                    let mean = idx.iter().map(|&i| p[i]).sum::<f32>() / idx.len() as f32;
                    for i in idx {
                        p[i] = mean;
                    }
                }
            }
        }
    }
    for (pi, p) in img.planes.iter_mut().enumerate() {
        let qt = if pi == 0 { &ql } else { &qc };
        let mut block = [0.0f32; 64];
        for by in (0..h).step_by(8) {
            for bx in (0..w).step_by(8) {
                for (i, v) in block.iter_mut().enumerate() {
                    let (y, x) = ((by + i / 8).min(h - 1), (bx + i % 8).min(w - 1));
                    *v = p[y * w + x] - 128.0;
                }
                let mut coef = dct2(&block, &c, false);
                for (v, &qv) in coef.iter_mut().zip(qt) {
                    *v = (*v / qv).round() * qv;
                }
                let out = dct2(&coef, &c, true);
                for (i, v) in out.iter().enumerate() {
                    let (y, x) = (by + i / 8, bx + i % 8);
                    if y < h && x < w {
                        p[y * w + x] = v + 128.0;
                    }
                }
            }
        }
    }
    if color {
        to_ycbcr(img, false);
    }
}

fn dct2(input: &[f32; 64], c: &[f32; 64], inverse: bool) -> [f32; 64] {
    // Rows then columns: out = C·X·Cᵀ (forward) or Cᵀ·X·C (inverse).
    let mut tmp = [0.0f32; 64];
    let mut out = [0.0f32; 64];
    for r in 0..8 {
        for k in 0..8 {
            tmp[r * 8 + k] = (0..8)
                .map(|n| input[r * 8 + n] * if inverse { c[n * 8 + k] } else { c[k * 8 + n] })
                .sum();
        }
    }
    for k in 0..8 {
        for col in 0..8 {
            out[k * 8 + col] = (0..8)
                .map(|n| tmp[n * 8 + col] * if inverse { c[n * 8 + k] } else { c[k * 8 + n] })
                .sum();
        }
    }
    out
}

fn to_ycbcr(img: &mut Planes, forward: bool) {
    let n = img.width * img.height;
    let [r, g, b] = &mut img.planes[..] else {
        return;
    };
    for i in 0..n {
        let (x, y, z) = (r[i], g[i], b[i]);
        if forward {
            r[i] = luma_f([x, y, z]);
            g[i] = 128.0 - 0.168_736 * x - 0.331_264 * y + 0.5 * z;
            b[i] = 128.0 + 0.5 * x - 0.418_688 * y - 0.081_312 * z;
        } else {
            r[i] = x + 1.402 * (z - 128.0);
            g[i] = x - 0.344_136 * (y - 128.0) - 0.714_136 * (z - 128.0);
            b[i] = x + 1.772 * (y - 128.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dct_round_trips() {
        let c: [f32; 64] = std::array::from_fn(|i| {
            let (k, n) = ((i / 8) as f32, (i % 8) as f32);
            let a = if k == 0.0 { (1.0f32 / 8.0).sqrt() } else { 0.5 };
            a * ((2.0 * n + 1.0) * k * std::f32::consts::PI / 16.0).cos()
        });
        let x: [f32; 64] = std::array::from_fn(|i| (i * 37 % 255) as f32);
        let back = dct2(&dct2(&x, &c, false), &c, true);
        for (a, b) in x.iter().zip(&back) {
            assert!((a - b).abs() < 1e-2);
        }
    }

    #[test]
    fn blur_preserves_mean() {
        let mut img = Planes::new(20, 10, 1);
        img.planes[0][105] = 255.0;
        gaussian(&mut img, 1.5);
        let sum: f32 = img.planes[0].iter().sum();
        assert!((sum - 255.0).abs() < 1.0, "{sum}");
    }
}
