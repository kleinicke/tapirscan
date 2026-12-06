//! Procedural and caller-supplied backgrounds.

// Pixel coordinates convert between `usize` and `f32`; canvases stay far
// below 2^24 pixels per side.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use super::filters::{Planes, bilinear_by};
use super::rng::{Rng, mix};
use crate::Image;
use crate::render::luma_f;

/// What the codes are placed on.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Background {
    /// One color (RGBA). An alpha below 255 leaves the canvas partly
    /// transparent, which needs `channels` 4.
    Solid([u8; 4]),
    /// Linear blend from one color to another.
    Gradient {
        /// Color (RGBA) at the start.
        from: [u8; 4],
        /// Color (RGBA) at the end; the blend of the two alphas is
        /// premultiplied, so a fully transparent end fades out.
        to: [u8; 4],
        /// Direction of the blend in degrees (any finite angle): 0 runs from
        /// `from` at the left edge to `to` at the right, 90 from the top
        /// edge to the bottom edge.
        angle: f32,
    },
    /// Color modulated by smooth multi-scale noise (paper, cardboard,
    /// fabric); `amount` 0-1 is the modulation depth.
    Texture {
        /// Base color (RGBA); the alpha is the same everywhere.
        color: [u8; 4],
        /// Modulation depth, 0-1.
        amount: f32,
    },
    /// Random shapes and lines in random colors over a texture: a busy
    /// scene with distracting edges.
    Clutter,
    /// A caller-supplied gray, RGB or RGBA image, scaled to cover the canvas.
    Image(Image),
    /// No background: the image gets a real alpha channel (always 4 channels,
    /// also for gray scenes) and only codes and decoys are opaque. Pair it
    /// with [`Code::transparent`](super::Code::transparent) for ink without a
    /// label.
    Transparent,
}

impl Default for Background {
    fn default() -> Self {
        Self::Solid([255, 255, 255, 255])
    }
}

impl Background {
    /// Whether every pixel is opaque. Anything else gives a transparent
    /// image, which has 4 channels.
    pub(crate) fn is_opaque(&self) -> bool {
        match self {
            Self::Solid(c) | Self::Texture { color: c, .. } => c[3] == 255,
            Self::Gradient { from, to, .. } => from[3] == 255 && to[3] == 255,
            Self::Transparent => false,
            Self::Clutter | Self::Image(_) => true,
        }
    }
}

/// The color part of an RGBA color.
pub(crate) fn rgb(c: [u8; 4]) -> [u8; 3] {
    [c[0], c[1], c[2]]
}

pub(crate) fn color(c: [u8; 3], channels: usize) -> [f32; 3] {
    let f = c.map(f32::from);
    if channels == 1 {
        [luma_f(f), 0.0, 0.0]
    } else {
        f
    }
}

pub(crate) fn fill(img: &mut Planes, background: &Background, rng: &mut Rng) {
    let ch = img.planes.len();
    let (w, h) = (img.width, img.height);
    match background {
        Background::Solid(c) => {
            let alpha = f32::from(c[3]);
            for (p, &v) in img.planes.iter_mut().zip(&color(rgb(*c), ch)) {
                p.fill(v * alpha / 255.0);
            }
            if c[3] != 255 {
                img.alpha = Some(vec![alpha; w * h]);
            }
        }
        Background::Gradient { from, to, angle } => {
            // Blended premultiplied, so that a transparent end fades out
            // instead of passing through its (unrelated) color.
            let pre = |c: [u8; 4]| color(rgb(c), ch).map(|v| v * f32::from(c[3]) / 255.0);
            let (a, b) = (pre(*from), pre(*to));
            let (alpha_a, alpha_b) = (f32::from(from[3]), f32::from(to[3]));
            let mut alpha = (from[3] != 255 || to[3] != 255).then(|| vec![0.0; w * h]);
            let (dy, dx) = angle.to_radians().sin_cos();
            let half = f32::midpoint(w as f32 * dx.abs(), h as f32 * dy.abs());
            for y in 0..h {
                for x in 0..w {
                    let d = (x as f32 - w as f32 / 2.0) * dx + (y as f32 - h as f32 / 2.0) * dy;
                    let t = (d / half.max(1.0) * 0.5 + 0.5).clamp(0.0, 1.0);
                    for (k, p) in img.planes.iter_mut().enumerate() {
                        p[y * w + x] = a[k] + (b[k] - a[k]) * t;
                    }
                    if let Some(alpha) = &mut alpha {
                        alpha[y * w + x] = alpha_a + (alpha_b - alpha_a) * t;
                    }
                }
            }
            img.alpha = alpha;
        }
        Background::Texture { color: c, amount } => {
            texture(img, color(rgb(*c), ch), *amount, rng);
            if c[3] != 255 {
                let alpha = f32::from(c[3]);
                for v in img.planes.iter_mut().flatten() {
                    *v *= alpha / 255.0;
                }
                img.alpha = Some(vec![alpha; w * h]);
            }
        }
        Background::Clutter => clutter(img, rng),
        Background::Image(src) => scaled(img, src),
        // Color planes are premultiplied, so empty means all zero.
        Background::Transparent => img.alpha = Some(vec![0.0; w * h]),
    }
}

/// Smooth value noise in [0, 1] on a lattice of `cell` pixels.
pub(crate) fn value_noise(x: f32, y: f32, cell: f32, seed: u64) -> f32 {
    let (gx, gy) = (x / cell, y / cell);
    let (ix, iy) = (gx.floor(), gy.floor());
    let (fx, fy) = (gx - ix, gy - iy);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let lattice = |dx: f32, dy: f32| {
        let key = ((ix + dx) as i64 as u64).wrapping_mul(0x9E37_79B9)
            ^ ((iy + dy) as i64 as u64).wrapping_mul(0x85EB_CA6B_0000_0001)
            ^ seed;
        (mix(key) >> 40) as f32 / 16_777_216.0
    };
    let a = lattice(0.0, 0.0) + (lattice(1.0, 0.0) - lattice(0.0, 0.0)) * sx;
    let b = lattice(0.0, 1.0) + (lattice(1.0, 1.0) - lattice(0.0, 1.0)) * sx;
    a + (b - a) * sy
}

fn texture(img: &mut Planes, c: [f32; 3], amount: f32, rng: &mut Rng) {
    let (w, h) = (img.width, img.height);
    let seed = rng.next_u64();
    let base = rng.range(40.0, 160.0);
    // Slight per-channel tint variation keeps color textures from looking flat.
    let tint: [f32; 3] = std::array::from_fn(|_| rng.range(-0.1, 0.1) * amount);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32, y as f32);
            let mut n = 0.0;
            let mut weight = 0.5;
            let mut cell = base;
            for octave in 0..4u64 {
                n += weight * (value_noise(fx, fy, cell, seed ^ octave) - 0.5);
                weight *= 0.5;
                cell *= 0.5;
            }
            let m = 1.0 + amount * n * 1.6;
            for (k, p) in img.planes.iter_mut().enumerate() {
                p[y * w + x] = c[k] * (m + tint[k] * n);
            }
        }
    }
}

fn clutter(img: &mut Planes, rng: &mut Rng) {
    let ch = img.planes.len();
    let random_color = |rng: &mut Rng| color(std::array::from_fn(|_| rng.below(256) as u8), ch);
    let base = random_color(rng);
    texture(img, base, 0.4, rng);
    let (w, h) = (img.width as f32, img.height as f32);
    let shapes = 12 + rng.below(30);
    for _ in 0..shapes {
        let c = random_color(rng);
        let (cx, cy) = (rng.range(0.0, w), rng.range(0.0, h));
        let size = rng.range(0.03, 0.3) * w.min(h);
        let kind = rng.below(3);
        let (rw, rh) = (size * rng.range(0.3, 1.5), size * rng.range(0.3, 1.5));
        let angle = rng.range(0.0, std::f32::consts::PI);
        let (sa, ca) = angle.sin_cos();
        let thick = rng.range(1.0, 6.0);
        let (x0, x1) = (
            (cx - size * 1.6).max(0.0) as usize,
            ((cx + size * 1.6).min(w)) as usize,
        );
        let (y0, y1) = (
            (cy - size * 1.6).max(0.0) as usize,
            ((cy + size * 1.6).min(h)) as usize,
        );
        for y in y0..y1 {
            for x in x0..x1 {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let (u, v) = (dx * ca + dy * sa, -dx * sa + dy * ca);
                let inside = match kind {
                    0 => u.abs() < rw / 2.0 && v.abs() < rh / 2.0,
                    1 => (u / rw).powi(2) + (v / rh).powi(2) < 0.25,
                    _ => v.abs() < thick / 2.0 && u.abs() < rw,
                };
                if inside {
                    for (k, p) in img.planes.iter_mut().enumerate() {
                        p[y * img.width + x] = c[k];
                    }
                }
            }
        }
    }
    // Printed text: lines of letter-like glyphs, mostly dark on the clutter.
    for _ in 0..rng.below(7) {
        let c = color(std::array::from_fn(|_| rng.below(90) as u8), ch);
        let unit = rng.range(0.5, 2.0);
        let (cols, rows) = (6 + rng.below(30), 1 + rng.below(6));
        let (x0, y0) = (rng.range(0.0, w), rng.range(0.0, h));
        let (sa, ca) = rng.range(-0.3, 0.3).sin_cos();
        let seeds: Vec<u64> = (0..cols * rows).map(|_| rng.next_u64()).collect();
        let (tw, th) = (cols as f32 * 6.0 * unit, rows as f32 * 10.0 * unit);
        let reach = tw + th;
        for y in (y0 - reach).max(0.0) as usize..((y0 + reach).min(h)) as usize {
            for x in (x0 - reach).max(0.0) as usize..((x0 + reach).min(w)) as usize {
                // Two by two samples per pixel.
                let mut hits = 0u8;
                for (sx, sy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    let (dx, dy) = (x as f32 + sx - x0, y as f32 + sy - y0);
                    let (u, v) = ((dx * ca + dy * sa) / unit, (-dx * sa + dy * ca) / unit);
                    if u < 0.0 || v < 0.0 || u >= tw / unit || v >= th / unit {
                        continue;
                    }
                    let (col, row) = (u as usize / 6, v as usize / 10);
                    let (gx, gy) = (u as usize % 6, v as usize % 10);
                    if gx < 5
                        && gy < 7
                        && crate::augment::decoy::glyph(seeds[row * cols + col] | 1, gx, gy)
                    {
                        hits += 1;
                    }
                }
                if hits > 0 {
                    let t = f32::from(hits) / 4.0;
                    for (k, p) in img.planes.iter_mut().enumerate() {
                        let v = &mut p[y * img.width + x];
                        *v += (c[k] - *v) * t;
                    }
                }
            }
        }
    }
}

/// Scale `src` to cover the canvas (bilinear, centre crop).
fn scaled(img: &mut Planes, src: &Image) {
    let (w, h) = (img.width, img.height);
    if src.width == 0 || src.height == 0 {
        return;
    }
    let s = (src.width as f32 / w as f32).min(src.height as f32 / h as f32);
    let (ox, oy) = (
        (src.width as f32 - w as f32 * s) / 2.0,
        (src.height as f32 - h as f32 * s) / 2.0,
    );
    let sample = |x: usize, y: usize, k: usize| -> f32 {
        let i = (y * src.width + x) * src.channels;
        if src.channels >= 3 {
            f32::from(src.data[i + k])
        } else {
            f32::from(src.data[i])
        }
    };
    let ch = img.planes.len();
    for y in 0..h {
        let sy = (y as f32 + 0.5) * s + oy - 0.5;
        for x in 0..w {
            let sx = (x as f32 + 0.5) * s + ox - 0.5;
            let rgb: [f32; 3] = std::array::from_fn(|k| {
                bilinear_by(src.width, src.height, sx, sy, |i, j| sample(i, j, k))
            });
            if ch == 1 {
                img.planes[0][y * w + x] = if src.channels >= 3 {
                    luma_f(rgb)
                } else {
                    rgb[0]
                };
            } else {
                for (k, p) in img.planes.iter_mut().enumerate() {
                    p[y * w + x] = rgb[k];
                }
            }
        }
    }
}
