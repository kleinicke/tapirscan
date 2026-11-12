//! Barcode-like patches that are not codes: bar runs of random widths, even
//! zebra stripes, random cell grids and nested squares. They test that a
//! reader finds nothing there.

use super::filters::Planes;
use super::rng::{Rng, mix};

#[derive(Clone, Copy)]
enum Pattern {
    /// Bars and gaps of random width (like a 1D code without its structure).
    Bars,
    /// Even stripes.
    Zebra,
    /// Random dark and light cells (like a 2D matrix without finders).
    Cells,
    /// Concentric square rings (like a bullseye or finder pattern alone).
    Rings,
}

struct Patch {
    centre: (f32, f32),
    size: (f32, f32),
    cos: f32,
    sin: f32,
    unit: f32,
    pattern: Pattern,
    /// Bar edges in units from the left, for `Bars`.
    edges: Vec<f32>,
    seed: u64,
    dark: [f32; 3],
    light: [f32; 3],
}

impl Patch {
    /// Canvas corners: top-left, top-right, bottom-right, bottom-left.
    fn corners(&self) -> [(f32, f32); 4] {
        let (hw, hh) = (self.size.0 / 2.0, self.size.1 / 2.0);
        [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)].map(|(x, y)| {
            (
                self.centre.0 + x * self.cos - y * self.sin,
                self.centre.1 + x * self.sin + y * self.cos,
            )
        })
    }

    /// Colour at a canvas point, or `None` outside the patch.
    fn at(&self, p: (f32, f32)) -> Option<[f32; 3]> {
        let (dx, dy) = (p.0 - self.centre.0, p.1 - self.centre.1);
        let u = dx * self.cos + dy * self.sin + self.size.0 / 2.0;
        let v = -dx * self.sin + dy * self.cos + self.size.1 / 2.0;
        if u < 0.0 || v < 0.0 || u >= self.size.0 || v >= self.size.1 {
            return None;
        }
        let (a, b) = (u / self.unit, v / self.unit);
        let dark = match self.pattern {
            Pattern::Bars => self.edges.partition_point(|&e| e <= a) % 2 == 1,
            Pattern::Zebra => (a as usize).is_multiple_of(2),
            Pattern::Cells => mix(self.seed ^ ((a as u64) << 32 | b as u64)) & 1 == 1,
            Pattern::Rings => {
                let (cx, cy) = (self.size.0 / 2.0 / self.unit, self.size.1 / 2.0 / self.unit);
                ((a - cx).abs().max((b - cy).abs()) as usize).is_multiple_of(2)
            }
        };
        Some(if dark { self.dark } else { self.light })
    }
}

/// Draw up to `count` patches in free places (away from `placed` boxes and
/// each other) and return their corners; patches that find no room are
/// skipped.
pub(crate) fn draw(
    img: &mut Planes,
    placed: &[(f32, f32, f32, f32)],
    count: usize,
    rng: &mut Rng,
) -> Vec<[(f32, f32); 4]> {
    let (cw, ch) = (img.width as f32, img.height as f32);
    let mut taken = placed.to_vec();
    let mut out = Vec::new();
    for _ in 0..count {
        let pattern = [
            Pattern::Bars,
            Pattern::Zebra,
            Pattern::Cells,
            Pattern::Rings,
        ][rng.below(4)];
        let unit = rng.range(1.5, 5.0);
        let extent = cw.min(ch) * rng.range(0.08, 0.25);
        let size = match pattern {
            Pattern::Bars | Pattern::Zebra => (extent, extent * rng.range(0.3, 1.0)),
            Pattern::Cells | Pattern::Rings => (extent, extent),
        };
        let mut edges = Vec::new();
        if let Pattern::Bars = pattern {
            let mut x = 0.0;
            while x < size.0 / unit {
                x += rng.range(0.7, 4.0);
                edges.push(x);
            }
        }
        let (sin, cos) = rng.range(0.0, std::f32::consts::TAU).sin_cos();
        let l = rng.range(170.0, 255.0);
        let d = rng.range(0.0, 90.0);
        let tint = |rng: &mut Rng, v: f32| -> [f32; 3] {
            std::array::from_fn(|_| (v + rng.range(-15.0, 15.0)).clamp(0.0, 255.0))
        };
        let (dark, light) = (tint(rng, d), tint(rng, l));
        let mut patch = Patch {
            centre: (0.0, 0.0),
            size,
            cos,
            sin,
            unit,
            pattern,
            edges,
            seed: rng.next_u64(),
            dark,
            light,
        };
        let (bw, bh) = (
            size.0 * cos.abs() + size.1 * sin.abs(),
            size.0 * sin.abs() + size.1 * cos.abs(),
        );
        if bw >= cw || bh >= ch {
            continue;
        }
        // A little air around codes and other patches.
        let pad = 2.0 * unit;
        let spot = (0..200).find_map(|_| {
            let (x, y) = (rng.range(0.0, cw - bw), rng.range(0.0, ch - bh));
            let r = (x - pad, y - pad, x + bw + pad, y + bh + pad);
            taken
                .iter()
                .all(|p| r.2 <= p.0 || r.0 >= p.2 || r.3 <= p.1 || r.1 >= p.3)
                .then_some((x, y))
        });
        let Some((x, y)) = spot else { continue };
        patch.centre = (x + bw / 2.0, y + bh / 2.0);
        taken.push((x, y, x + bw, y + bh));
        paint(img, &patch, (x, y, x + bw, y + bh));
        out.push(patch.corners());
    }
    out
}

/// Supersample the patch (3 x 3 per pixel) over its bounding box.
fn paint(img: &mut Planes, patch: &Patch, (x0, y0, x1, y1): (f32, f32, f32, f32)) {
    const N: usize = 3;
    let w = img.width;
    let ch = img.planes.len();
    let step = 1.0 / N as f32;
    for y in (y0.floor() as usize)..(y1.ceil() as usize).min(img.height) {
        for x in (x0.floor() as usize)..(x1.ceil() as usize).min(w) {
            let i = y * w + x;
            let canvas: [f32; 3] = std::array::from_fn(|k| img.planes[k.min(ch - 1)][i]);
            let mut acc = [0.0f32; 3];
            let mut touched = false;
            for sy in 0..N {
                for sx in 0..N {
                    let p = (
                        x as f32 + (sx as f32 + 0.5) * step,
                        y as f32 + (sy as f32 + 0.5) * step,
                    );
                    let c = patch.at(p).inspect(|_| touched = true).unwrap_or(canvas);
                    for k in 0..3 {
                        acc[k] += c[k];
                    }
                }
            }
            if touched {
                let inv = 1.0 / (N * N) as f32;
                if ch == 1 {
                    // Gray canvas: luma of the patch colour.
                    img.planes[0][i] = (0.299 * acc[0] + 0.587 * acc[1] + 0.114 * acc[2]) * inv;
                } else {
                    for (plane, a) in img.planes.iter_mut().zip(&acc) {
                        plane[i] = a * inv;
                    }
                }
            }
        }
    }
}
