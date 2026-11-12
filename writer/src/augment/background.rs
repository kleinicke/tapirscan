//! Procedural and caller-supplied backgrounds.

// Pixel coordinates convert between `usize` and `f32`; canvases stay far
// below 2^24 pixels per side.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use super::filters::Planes;
use super::rng::{Rng, mix};
use crate::Image;

/// What the codes are placed on.
#[derive(Clone, Debug, PartialEq)]
pub enum Background {
    /// One colour (RGB).
    Solid([u8; 3]),
    /// Linear blend between two colours at a random angle.
    Gradient([u8; 3], [u8; 3]),
    /// Colour modulated by smooth multi-scale noise (paper, cardboard,
    /// fabric); `amount` 0-1 is the modulation depth.
    Texture {
        /// Base colour.
        colour: [u8; 3],
        /// Modulation depth, 0-1.
        amount: f32,
    },
    /// Random shapes and lines in random colours over a texture: a busy
    /// scene with distracting edges.
    Clutter,
    /// A caller-supplied gray, RGB or RGBA image, scaled to cover the canvas.
    Image(Image),
}

impl Default for Background {
    fn default() -> Self {
        Self::Solid([255, 255, 255])
    }
}

pub(crate) fn colour(c: [u8; 3], channels: usize) -> [f32; 3] {
    let f = c.map(f32::from);
    if channels == 1 {
        [0.299 * f[0] + 0.587 * f[1] + 0.114 * f[2], 0.0, 0.0]
    } else {
        f
    }
}

pub(crate) fn fill(img: &mut Planes, background: &Background, rng: &mut Rng) {
    let ch = img.planes.len();
    let (w, h) = (img.width, img.height);
    match background {
        Background::Solid(c) => {
            let c = colour(*c, ch);
            for (p, &v) in img.planes.iter_mut().zip(&c) {
                p.fill(v);
            }
        }
        Background::Gradient(a, b) => {
            let (a, b) = (colour(*a, ch), colour(*b, ch));
            let angle = rng.range(0.0, std::f32::consts::TAU);
            let (dx, dy) = (angle.cos(), angle.sin());
            let half = f32::midpoint(w as f32 * dx.abs(), h as f32 * dy.abs());
            for y in 0..h {
                for x in 0..w {
                    let d = (x as f32 - w as f32 / 2.0) * dx + (y as f32 - h as f32 / 2.0) * dy;
                    let t = (d / half.max(1.0) * 0.5 + 0.5).clamp(0.0, 1.0);
                    for (k, p) in img.planes.iter_mut().enumerate() {
                        p[y * w + x] = a[k] + (b[k] - a[k]) * t;
                    }
                }
            }
        }
        Background::Texture { colour: c, amount } => {
            let c = colour(*c, ch);
            texture(img, c, *amount, rng);
        }
        Background::Clutter => clutter(img, rng),
        Background::Image(src) => scaled(img, src),
    }
}

/// Smooth value noise in [0, 1] on a lattice of `cell` pixels.
fn value_noise(x: f32, y: f32, cell: f32, seed: u64) -> f32 {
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
    // Slight per-channel tint variation keeps colour textures from looking flat.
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
    let random_colour = |rng: &mut Rng| colour(std::array::from_fn(|_| rng.below(256) as u8), ch);
    let base = random_colour(rng);
    texture(img, base, 0.4, rng);
    let (w, h) = (img.width as f32, img.height as f32);
    let shapes = 12 + rng.below(30);
    for _ in 0..shapes {
        let c = random_colour(rng);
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
        let sy = ((y as f32 + 0.5) * s + oy - 0.5).clamp(0.0, (src.height - 1) as f32);
        let (y0, fy) = (sy as usize, sy.fract());
        let y1 = (y0 + 1).min(src.height - 1);
        for x in 0..w {
            let sx = ((x as f32 + 0.5) * s + ox - 0.5).clamp(0.0, (src.width - 1) as f32);
            let (x0, fx) = (sx as usize, sx.fract());
            let x1 = (x0 + 1).min(src.width - 1);
            let mut rgb = [0.0f32; 3];
            for (k, v) in rgb.iter_mut().enumerate() {
                let a = sample(x0, y0, k) + (sample(x1, y0, k) - sample(x0, y0, k)) * fx;
                let b = sample(x0, y1, k) + (sample(x1, y1, k) - sample(x0, y1, k)) * fx;
                *v = a + (b - a) * fy;
            }
            if ch == 1 {
                img.planes[0][y * w + x] = if src.channels >= 3 {
                    0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2]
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
