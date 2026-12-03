//! Mapping between a code's label (symbol plus quiet zone, in modules) and the
//! canvas (pixels). Forward: paper warp → cylinder → tilt (homography) →
//! similarity. Rendering uses the inverse at every sample; ground truth uses
//! the forward map.

use super::rng::Rng;

/// Low-frequency paper warp, defined in the inverse direction: the label point
/// seen at warped position `q` is `q + d(q)`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Wave {
    dir: (f32, f32),
    normal: (f32, f32),
    freq: f32,
    phase: f32,
    amp: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct Mapping {
    /// Label size in modules.
    pub(crate) size: (f32, f32),
    waves: Vec<Wave>,
    /// Cylinder radius in modules (`None` = flat).
    radius: Option<f32>,
    h: [f32; 9],
    h_inv: [f32; 9],
    /// Similarity: canvas = centre + scale * R(angle) * p.
    pub(crate) scale: f32,
    cos: f32,
    sin: f32,
    pub(crate) centre: (f32, f32),
}

/// Geometric parameters of one code.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shape {
    pub(crate) rotation: f32,
    pub(crate) tilt: (f32, f32),
    pub(crate) distance: f32,
    pub(crate) curvature: f32,
    pub(crate) warp: f32,
}

impl Mapping {
    /// Mapping with unit scale centred at the origin.
    pub(crate) fn new(size: (f32, f32), shape: &Shape, rng: &mut Rng) -> Self {
        let (w, h) = size;
        let mut waves = Vec::new();
        if shape.warp > 0.0 {
            for _ in 0..3 {
                let a = rng.range(0.0, std::f32::consts::TAU);
                let dir = (a.cos(), a.sin());
                let b = rng.range(0.0, std::f32::consts::TAU);
                // Wavelength of 0.7-2 label sizes; keep |gradient| < 0.25 so the
                // map stays invertible.
                let wavelength = rng.range(0.7, 2.0) * w.max(h);
                let freq = std::f32::consts::TAU / wavelength;
                let amp = (shape.warp * rng.range(0.4, 1.0)).min(0.25 / freq / 3.0);
                waves.push(Wave {
                    dir,
                    normal: (b.cos(), b.sin()),
                    freq,
                    phase: rng.range(0.0, std::f32::consts::TAU),
                    amp,
                });
            }
        }
        let radius = (shape.curvature > 1e-3)
            .then(|| (w / 2.0) / shape.curvature.min(std::f32::consts::FRAC_PI_2 * 0.95));
        // Rotate the label plane by yaw (about the vertical axis) then pitch
        // (horizontal axis) and project from `distance` label diagonals.
        let f = shape.distance.max(0.5) * w.hypot(h);
        let (sy, cy) = shape.tilt.0.sin_cos();
        let (sp, cp) = shape.tilt.1.sin_cos();
        // R = Rx(pitch) * Ry(yaw); only the first two columns matter (z = 0).
        let r = [cy, 0.0, sp * sy, cp, -cp * sy, sp];
        let hm = [
            f * r[0],
            f * r[1],
            0.0,
            f * r[2],
            f * r[3],
            0.0,
            r[4],
            r[5],
            f,
        ];
        let (sin, cos) = shape.rotation.sin_cos();
        Self {
            size,
            waves,
            radius,
            h: hm,
            h_inv: invert3(&hm),
            scale: 1.0,
            cos,
            sin,
            centre: (0.0, 0.0),
        }
    }

    fn displacement(&self, q: (f32, f32)) -> (f32, f32) {
        let mut d = (0.0, 0.0);
        for w in &self.waves {
            let s = w.amp * (w.freq * (q.0 * w.dir.0 + q.1 * w.dir.1) + w.phase).sin();
            d.0 += s * w.normal.0;
            d.1 += s * w.normal.1;
        }
        d
    }

    /// Smallest depth of the label's corners relative to the label centre's
    /// depth. Near 0 the label edge reaches the camera plane and the
    /// projection blows up.
    pub(crate) fn min_depth(&self) -> f32 {
        let (w, h) = (self.size.0 / 2.0, self.size.1 / 2.0);
        let hm = &self.h;
        1.0 - (hm[6].abs() * w + hm[7].abs() * h) / hm[8]
    }

    /// Angle of the surface normal from the viewing axis at label column `x`
    /// (radians, before tilt): the cylinder angle on a curved label, and a
    /// gentle pseudo angle up to ±0.5 across a flat one.
    pub(crate) fn surface_angle(&self, x: f32) -> f32 {
        let dx = x - self.size.0 / 2.0;
        match self.radius {
            Some(r) => dx / r,
            None => dx / self.size.0.max(1e-6),
        }
    }

    /// Whether the label is wrapped around a cylinder.
    pub(crate) fn curved(&self) -> bool {
        self.radius.is_some()
    }

    /// Label point (modules from the label's top-left) → canvas.
    pub(crate) fn forward(&self, p: (f32, f32)) -> (f32, f32) {
        let mut x = (p.0 - self.size.0 / 2.0, p.1 - self.size.1 / 2.0);
        if !self.waves.is_empty() {
            // Solve q + d(q) = x by fixed-point iteration (|∇d| < 1).
            let target = x;
            for _ in 0..12 {
                let d = self.displacement(x);
                x = (target.0 - d.0, target.1 - d.1);
            }
        }
        if let Some(r) = self.radius {
            x.0 = r * (x.0 / r).sin();
        }
        let hm = &self.h;
        let z = hm[6] * x.0 + hm[7] * x.1 + hm[8];
        let (px, py) = (
            (hm[0] * x.0 + hm[1] * x.1) / z,
            (hm[3] * x.0 + hm[4] * x.1) / z,
        );
        (
            self.centre.0 + self.scale * (self.cos * px - self.sin * py),
            self.centre.1 + self.scale * (self.sin * px + self.cos * py),
        )
    }

    /// Canvas → label point, or `None` where the surface is not visible.
    #[inline]
    pub(crate) fn inverse(&self, c: (f32, f32)) -> Option<(f32, f32)> {
        let (dx, dy) = (
            (c.0 - self.centre.0) / self.scale,
            (c.1 - self.centre.1) / self.scale,
        );
        let (px, py) = (
            self.cos * dx + self.sin * dy,
            -self.sin * dx + self.cos * dy,
        );
        let hi = &self.h_inv;
        let z = hi[6] * px + hi[7] * py + hi[8];
        if z <= 0.0 {
            return None;
        }
        let mut x = (
            (hi[0] * px + hi[1] * py + hi[2]) / z,
            (hi[3] * px + hi[4] * py + hi[5]) / z,
        );
        if let Some(r) = self.radius {
            let s = x.0 / r;
            if s.abs() >= 1.0 {
                return None;
            }
            x.0 = r * s.asin();
        }
        let d = self.displacement(x);
        Some((x.0 + d.0 + self.size.0 / 2.0, x.1 + d.1 + self.size.1 / 2.0))
    }

    /// Forward Jacobian columns (∂/∂u, ∂/∂v) at a label point.
    pub(crate) fn jacobian(&self, p: (f32, f32)) -> ((f32, f32), (f32, f32)) {
        let e = 0.01;
        let (a, b) = (self.forward((p.0 - e, p.1)), self.forward((p.0 + e, p.1)));
        let (c, d) = (self.forward((p.0, p.1 - e)), self.forward((p.0, p.1 + e)));
        (
            ((b.0 - a.0) / (2.0 * e), (b.1 - a.1) / (2.0 * e)),
            ((d.0 - c.0) / (2.0 * e), (d.1 - c.1) / (2.0 * e)),
        )
    }

    /// Smallest image thickness of a unit module over the rectangle `area`
    /// (label modules: x, y, width, height), across columns (`across_x`) and/or
    /// rows (`across_y`).
    pub(crate) fn min_module(
        &self,
        area: (f32, f32, f32, f32),
        across_x: bool,
        across_y: bool,
    ) -> f32 {
        let n = 24;
        let mut best = f32::MAX;
        for j in 0..=n {
            for i in 0..=n {
                #[allow(clippy::cast_precision_loss)] // n is tiny
                let p = (
                    area.0 + area.2 * i as f32 / n as f32,
                    area.1 + area.3 * j as f32 / n as f32,
                );
                let (a, b) = self.jacobian(p);
                let det = (a.0 * b.1 - a.1 * b.0).abs();
                if across_x {
                    best = best.min(det / b.0.hypot(b.1).max(1e-9));
                }
                if across_y {
                    best = best.min(det / a.0.hypot(a.1).max(1e-9));
                }
            }
        }
        best
    }

    /// Canvas points along the label outline (for bounds and overlap tests).
    pub(crate) fn outline(&self) -> Vec<(f32, f32)> {
        let (w, h) = self.size;
        let n = 16;
        let mut out = Vec::with_capacity(4 * n);
        for k in 0..n {
            // Point counts along an edge are tiny.
            #[allow(clippy::cast_precision_loss)]
            let t = k as f32 / n as f32;
            out.push(self.forward((w * t, 0.0)));
            out.push(self.forward((w, h * t)));
            out.push(self.forward((w * (1.0 - t), h)));
            out.push(self.forward((0.0, h * (1.0 - t))));
        }
        out
    }
}

fn invert3(m: &[f32; 9]) -> [f32; 9] {
    let [a, b, c, d, e, f, g, h, i] = *m;
    let (ca, cb, cc) = (e * i - f * h, f * g - d * i, d * h - e * g);
    let det = a * ca + b * cb + c * cc;
    let k = 1.0 / det;
    [
        ca * k,
        (c * h - b * i) * k,
        (b * f - c * e) * k,
        cb * k,
        (a * i - c * g) * k,
        (c * d - a * f) * k,
        cc * k,
        (b * g - a * h) * k,
        (a * e - b * d) * k,
    ]
}

/// Axis-aligned bounds of points: (min x, min y, max x, max y).
pub(crate) fn bounds(points: &[(f32, f32)]) -> (f32, f32, f32, f32) {
    points.iter().fold(
        (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
        |(a, b, c, d), &(x, y)| (a.min(x), b.min(y), c.max(x), d.max(y)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape() -> Shape {
        Shape {
            rotation: 0.4,
            tilt: (0.5, -0.3),
            distance: 2.0,
            curvature: 0.6,
            warp: 1.5,
        }
    }

    #[test]
    fn inverse_undoes_forward() {
        let mut m = Mapping::new((40.0, 30.0), &shape(), &mut Rng::new(3));
        m.scale = 3.0;
        m.centre = (200.0, 150.0);
        for &(u, v) in &[(0.5, 0.5), (20.0, 15.0), (39.0, 2.0), (10.0, 29.0)] {
            let c = m.forward((u, v));
            let back = m.inverse(c).expect("visible");
            assert!(
                (back.0 - u).abs() < 1e-2 && (back.1 - v).abs() < 1e-2,
                "{u},{v} -> {back:?}"
            );
        }
    }

    #[test]
    fn similarity_module_is_the_scale() {
        let flat = Shape {
            rotation: 0.7,
            tilt: (0.0, 0.0),
            distance: 2.0,
            curvature: 0.0,
            warp: 0.0,
        };
        let mut m = Mapping::new((40.0, 30.0), &flat, &mut Rng::new(1));
        m.scale = 2.5;
        let s = m.min_module((0.0, 0.0, 40.0, 30.0), true, true);
        assert!((s - 2.5).abs() < 1e-3, "{s}");
    }
}
