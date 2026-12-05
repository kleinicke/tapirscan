//! Mapping between a code's label (symbol plus quiet zone, in modules) and the
//! canvas (pixels). Forward: paper warp and crumple → surface (a plane, or a
//! cylinder whose sides turn away and recede) → 3D rotation by yaw and pitch
//! about the label centre → perspective projection → similarity. Rendering
//! uses the inverse (a ray cast onto the surface) at every sample; ground
//! truth uses the forward map.

use super::rng::Rng;

/// Low-frequency paper warp, defined in the inverse direction: the label point
/// seen at warped position `q` is `q + d(q)`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Wave {
    dir: (f32, f32),
    normal: (f32, f32),
    freq: f32,
    phase: f32,
    amp: f32,
}

/// One crease family of crumpled paper: a height field `amp * |sin(k·q + φ)|`
/// whose sharp valleys are the folds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Crease {
    dir: (f32, f32),
    freq: f32,
    phase: f32,
    amp: f32,
}

/// Largest slope of the warp displacement (all waves together): keeps the
/// paper free of folds and the inverse iteration converging.
const MAX_SLOPE: f32 = 0.45;

#[derive(Clone, Debug)]
pub(crate) struct Mapping {
    /// Label size in modules.
    pub(crate) size: (f32, f32),
    pub(crate) waves: Vec<Wave>,
    pub(crate) creases: Vec<Crease>,
    /// Cylinder radius in modules (`None` = flat).
    radius: Option<f32>,
    /// Camera distance in modules.
    focal: f32,
    /// Rotation of the surface, row-major (object → camera).
    rot: [f32; 9],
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
    pub(crate) crumple: f32,
}

impl Mapping {
    /// Mapping with unit scale centred at the origin. `warp` and `crumple`
    /// draw from their own streams, so either leaves the other as it was.
    pub(crate) fn new(size: (f32, f32), shape: &Shape, warp: &mut Rng, crumple: &mut Rng) -> Self {
        let (w, h) = size;
        let longer = w.max(h);
        let mut waves = Vec::new();
        if shape.warp > 0.0 {
            for _ in 0..3 {
                let a = warp.range(0.0, std::f32::consts::TAU);
                let b = warp.range(0.0, std::f32::consts::TAU);
                let amp = shape.warp * warp.range(0.4, 1.0);
                // A wavelength of 0.7-2 label sizes, longer where the amplitude
                // needs it: each wave's slope stays below a third of the limit,
                // so the requested amplitude is what you get.
                let slope = MAX_SLOPE / 3.0;
                let wavelength =
                    (warp.range(0.7, 2.0) * longer).max(std::f32::consts::TAU * amp / slope);
                waves.push(Wave {
                    dir: (a.cos(), a.sin()),
                    normal: (b.cos(), b.sin()),
                    freq: std::f32::consts::TAU / wavelength,
                    phase: warp.range(0.0, std::f32::consts::TAU),
                    amp,
                });
            }
        }
        let mut creases = Vec::new();
        if shape.crumple > 0.0 {
            let n = 3 + crumple.below(4);
            for _ in 0..n {
                let a = crumple.range(0.0, std::f32::consts::TAU);
                // Folds every 0.3-1 label sizes, a few tenths of a module high.
                let wavelength = crumple.range(0.3, 1.0) * longer;
                let freq = std::f32::consts::TAU / wavelength;
                let amp = (shape.crumple * crumple.range(0.15, 0.4))
                    .min(MAX_SLOPE / 2.0 / n as f32 / freq);
                creases.push(Crease {
                    dir: (a.cos(), a.sin()),
                    freq,
                    phase: crumple.range(0.0, std::f32::consts::TAU),
                    amp,
                });
            }
        }
        let radius = (shape.curvature > 1e-3)
            .then(|| (w / 2.0) / shape.curvature.min(std::f32::consts::FRAC_PI_2 * 0.95));
        // Rotate the surface by yaw (about the vertical axis) then pitch
        // (horizontal axis) and project from `distance` label diagonals. On a
        // cylinder, yaw turns the label around the bottle.
        let f = shape.distance.max(0.5) * w.hypot(h);
        let (sy, cy) = shape.tilt.0.sin_cos();
        let (sp, cp) = shape.tilt.1.sin_cos();
        // R = Rx(pitch) * Ry(yaw).
        let rot = [cy, 0.0, sy, sp * sy, cp, -sp * cy, -cp * sy, sp, cp * cy];
        let (sin, cos) = shape.rotation.sin_cos();
        Self {
            size,
            waves,
            creases,
            radius,
            focal: f,
            rot,
            scale: 1.0,
            cos,
            sin,
            centre: (0.0, 0.0),
        }
    }

    /// Set the in-plane rotation (radians, clockwise).
    pub(crate) fn set_rotation(&mut self, angle: f32) {
        (self.sin, self.cos) = angle.sin_cos();
    }

    fn displacement(&self, q: (f32, f32)) -> (f32, f32) {
        let mut d = (0.0, 0.0);
        for w in &self.waves {
            let s = w.amp * (w.freq * (q.0 * w.dir.0 + q.1 * w.dir.1) + w.phase).sin();
            d.0 += s * w.normal.0;
            d.1 += s * w.normal.1;
        }
        // Crumpled paper: the folds pull the print towards the valleys a
        // little, like a surface seen slightly from the side.
        for c in &self.creases {
            let t = c.freq * (q.0 * c.dir.0 + q.1 * c.dir.1) + c.phase;
            let s = c.amp * t.sin().abs();
            d.0 += s * c.dir.0;
            d.1 += s * c.dir.1;
        }
        d
    }

    /// Light factor of crumpled paper at a label point: facets facing a light
    /// from the top left are brighter, the others darker.
    pub(crate) fn crumple_light(&self, p: (f32, f32)) -> f32 {
        if self.creases.is_empty() {
            return 1.0;
        }
        let q = (p.0 - self.size.0 / 2.0, p.1 - self.size.1 / 2.0);
        let mut g = (0.0, 0.0);
        for c in &self.creases {
            let t = c.freq * (q.0 * c.dir.0 + q.1 * c.dir.1) + c.phase;
            // d/dq of amp * |sin t|.
            let s = c.amp * c.freq * t.cos() * t.sin().signum();
            g.0 += s * c.dir.0;
            g.1 += s * c.dir.1;
        }
        // Slope towards the light, which shines from the top left.
        (1.0 + 1.6 * (g.0 * 0.6 + g.1 * 0.8)).clamp(0.55, 1.25)
    }

    /// Surface point (label coordinates centred on the label, after warp) in
    /// object space: z points away from the camera.
    fn surface(&self, x: (f32, f32)) -> [f32; 3] {
        match self.radius {
            Some(r) => {
                let a = x.0 / r;
                [r * a.sin(), x.1, r * (1.0 - a.cos())]
            }
            None => [x.0, x.1, 0.0],
        }
    }

    fn rotate(&self, p: [f32; 3]) -> [f32; 3] {
        let m = &self.rot;
        [
            m[0] * p[0] + m[1] * p[1] + m[2] * p[2],
            m[3] * p[0] + m[4] * p[1] + m[5] * p[2],
            m[6] * p[0] + m[7] * p[1] + m[8] * p[2],
        ]
    }

    fn rotate_back(&self, p: [f32; 3]) -> [f32; 3] {
        let m = &self.rot;
        [
            m[0] * p[0] + m[3] * p[1] + m[6] * p[2],
            m[1] * p[0] + m[4] * p[1] + m[7] * p[2],
            m[2] * p[0] + m[5] * p[1] + m[8] * p[2],
        ]
    }

    /// Smallest depth of the label relative to the label centre's depth. Near
    /// 0 part of the label reaches the camera plane and the projection blows
    /// up.
    pub(crate) fn min_depth(&self) -> f32 {
        let (w, h) = self.size;
        let mut best = f32::MAX;
        for j in 0..=8 {
            for i in 0..=8 {
                #[allow(clippy::cast_precision_loss)] // tiny counts
                let x = (w * (i as f32 / 8.0 - 0.5), h * (j as f32 / 8.0 - 0.5));
                let q = self.rotate(self.surface(x));
                best = best.min((self.focal + q[2]) / self.focal);
            }
        }
        best
    }

    /// Signed angle (radians) between the surface normal at label column `x`
    /// and the viewing axis, about the vertical: the angle around a curved
    /// label (yaw included), and a gentle pseudo angle up to ±0.5 across a
    /// flat one. Columns past the label on a bottle continue around it.
    pub(crate) fn surface_angle(&self, x: f32) -> f32 {
        let dx = x - self.size.0 / 2.0;
        match self.radius {
            Some(r) => {
                let a = dx / r;
                let n = self.rotate([a.sin(), 0.0, -a.cos()]);
                n[0].atan2(-n[2])
            }
            None => dx / self.size.0.max(1e-6),
        }
    }

    /// Whether the label is wrapped around a cylinder.
    pub(crate) fn curved(&self) -> bool {
        self.radius.is_some()
    }

    /// Cylinder radius in modules, on a curved label.
    pub(crate) fn radius(&self) -> Option<f32> {
        self.radius
    }

    /// Label point (modules from the label's top-left) → canvas. Points past
    /// the label follow the same surface.
    pub(crate) fn forward(&self, p: (f32, f32)) -> (f32, f32) {
        let mut x = (p.0 - self.size.0 / 2.0, p.1 - self.size.1 / 2.0);
        if !self.waves.is_empty() || !self.creases.is_empty() {
            // Solve q + d(q) = x by fixed-point iteration (|∇d| < 1).
            let target = x;
            for _ in 0..16 {
                let d = self.displacement(x);
                x = (target.0 - d.0, target.1 - d.1);
            }
        }
        let q = self.rotate(self.surface(x));
        let z = self.focal + q[2];
        let (px, py) = (self.focal * q[0] / z, self.focal * q[1] / z);
        (
            self.centre.0 + self.scale * (self.cos * px - self.sin * py),
            self.centre.1 + self.scale * (self.sin * px + self.cos * py),
        )
    }

    /// Canvas → label point where the camera ray first meets the surface, or
    /// `None` where it misses (beside a cylinder, or behind the camera). The
    /// point can lie outside the label.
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
        // Ray from the camera at (0, 0, -f) through (px, py, 0), in object space.
        let o = self.rotate_back([0.0, 0.0, -self.focal]);
        let d = self.rotate_back([px, py, self.focal]);
        let x = match self.radius {
            None => {
                if d[2].abs() < 1e-9 {
                    return None;
                }
                let t = -o[2] / d[2];
                if t <= 0.0 {
                    return None;
                }
                (o[0] + t * d[0], o[1] + t * d[1])
            }
            Some(r) => {
                // x² + (z - r)² = r², the nearer hit.
                let (oz, a) = (o[2] - r, d[0] * d[0] + d[2] * d[2]);
                let b = 2.0 * (o[0] * d[0] + oz * d[2]);
                let cc = o[0] * o[0] + oz * oz - r * r;
                let disc = b * b - 4.0 * a * cc;
                if disc < 0.0 || a < 1e-12 {
                    return None;
                }
                let t = (-b - disc.sqrt()) / (2.0 * a);
                if t <= 0.0 {
                    return None;
                }
                let (hx, hy, hz) = (o[0] + t * d[0], o[1] + t * d[1], o[2] + t * d[2]);
                (r * hx.atan2(r - hz), hy)
            }
        };
        let dd = self.displacement(x);
        Some((
            x.0 + dd.0 + self.size.0 / 2.0,
            x.1 + dd.1 + self.size.1 / 2.0,
        ))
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

    /// Whether a label point faces the camera (not turned away on a cylinder).
    pub(crate) fn faces_camera(&self, p: (f32, f32)) -> bool {
        self.surface_angle(p.0).abs() < std::f32::consts::FRAC_PI_2 - 0.05
    }

    /// Smallest image thickness of a unit module over the rectangle `area`
    /// (label modules: x, y, width, height), across columns (`across_x`) and/or
    /// rows (`across_y`). Parts turned away from the camera are left out.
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
                if !self.faces_camera(p) {
                    continue;
                }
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
        if best < f32::MAX { best } else { 0.0 }
    }

    /// In-plane direction (radians, clockwise) of the label's middle row at
    /// the label centre, before the similarity's own rotation.
    pub(crate) fn roll(&self) -> f32 {
        let mut m = self.clone();
        (m.cos, m.sin, m.scale, m.centre) = (1.0, 0.0, 1.0, (0.0, 0.0));
        let (cx, cy) = (self.size.0 / 2.0, self.size.1 / 2.0);
        let (a, b) = (m.forward((cx - 0.5, cy)), m.forward((cx + 0.5, cy)));
        (b.1 - a.1).atan2(b.0 - a.0)
    }

    /// Canvas points along the outline of the label rectangle `(x0, y0, x1,
    /// y1)` (label modules; for bounds and overlap tests).
    pub(crate) fn outline_of(&self, (x0, y0, x1, y1): (f32, f32, f32, f32)) -> Vec<(f32, f32)> {
        let n = 16;
        let (w, h) = (x1 - x0, y1 - y0);
        let mut out = Vec::with_capacity(4 * n);
        for k in 0..n {
            // Point counts along an edge are tiny.
            #[allow(clippy::cast_precision_loss)]
            let t = k as f32 / n as f32;
            out.push(self.forward((x0 + w * t, y0)));
            out.push(self.forward((x1, y0 + h * t)));
            out.push(self.forward((x1 - w * t, y1)));
            out.push(self.forward((x0, y1 - h * t)));
        }
        out
    }

    /// Canvas points along the label outline.
    pub(crate) fn outline(&self) -> Vec<(f32, f32)> {
        self.outline_of((0.0, 0.0, self.size.0, self.size.1))
    }

    /// Canvas bounds of a cylinder segment from label row `y0` to `y1` all
    /// the way around the visible side (the bottle body), or `None` on a flat
    /// label.
    pub(crate) fn body_bounds(&self, y0: f32, y1: f32) -> Option<(f32, f32, f32, f32)> {
        let r = self.radius?;
        let mid = self.size.0 / 2.0;
        let mut pts = Vec::new();
        for k in 0..=48 {
            #[allow(clippy::cast_precision_loss)] // tiny count
            let a = -std::f32::consts::PI + std::f32::consts::TAU * k as f32 / 48.0;
            let x = mid + r * a;
            pts.push(self.forward((x, y0)));
            pts.push(self.forward((x, y1)));
        }
        Some(bounds(&pts))
    }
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
            crumple: 0.5,
        }
    }

    fn mapping(size: (f32, f32), shape: &Shape) -> Mapping {
        Mapping::new(size, shape, &mut Rng::new(3), &mut Rng::new(4))
    }

    #[test]
    fn inverse_undoes_forward() {
        for curvature in [0.0, 0.6] {
            let mut m = mapping(
                (40.0, 30.0),
                &Shape {
                    curvature,
                    ..shape()
                },
            );
            m.scale = 3.0;
            m.centre = (200.0, 150.0);
            for &(u, v) in &[(0.5, 0.5), (20.0, 15.0), (39.0, 2.0), (10.0, 29.0)] {
                let c = m.forward((u, v));
                let back = m.inverse(c).expect("visible");
                assert!(
                    (back.0 - u).abs() < 2e-2 && (back.1 - v).abs() < 2e-2,
                    "{u},{v} -> {back:?}"
                );
            }
        }
    }

    #[test]
    fn warp_keeps_its_amplitude() {
        // A 20-module label with 2 modules of warp: the wavelength grows to
        // fit instead of the amplitude being cut.
        let flat = Shape {
            rotation: 0.0,
            tilt: (0.0, 0.0),
            distance: 2.5,
            curvature: 0.0,
            warp: 2.0,
            crumple: 0.0,
        };
        let m = mapping((20.0, 20.0), &flat);
        let largest = m.waves.iter().map(|w| w.amp).fold(0.0, f32::max);
        assert!(largest > 0.8 * 2.0 * 0.4, "{largest}");
        let slope: f32 = m.waves.iter().map(|w| w.amp * w.freq).sum();
        assert!(slope <= MAX_SLOPE + 1e-4, "{slope}");
    }

    #[test]
    fn bottle_keeps_the_middle_and_curves_towards_the_sides() {
        let bottle = Shape {
            rotation: 0.0,
            tilt: (0.0, 0.0),
            distance: 2.5,
            curvature: 1.0,
            warp: 0.0,
            crumple: 0.0,
        };
        let m = mapping((40.0, 30.0), &bottle);
        let height = |u: f32| m.forward((u, 30.0)).1 - m.forward((u, 0.0)).1;
        // The middle column keeps its height and place, and a module there its size.
        assert!((height(20.0) - 30.0).abs() < 1e-3, "{}", height(20.0));
        let (a, b) = m.jacobian((20.0, 15.0));
        assert!((a.0 - 1.0).abs() < 1e-3 && (b.1 - 1.0).abs() < 1e-3);
        // Columns narrow and shorten more and more towards both sides.
        let narrow = m.jacobian((1.0, 15.0)).0.0;
        assert!(narrow < 0.65, "{narrow}");
        for side in [-1.0f32, 1.0] {
            let h = [0.0, 10.0, 20.0].map(|d| height(20.0 + side * d));
            assert!(h[0] > h[1] && h[1] > h[2] && h[2] < 28.5, "{h:?}");
            // The top edge curves down and the bottom edge up, symmetrically.
            let edge = 20.0 + side * 20.0;
            let (top, bottom) = (m.forward((edge, 0.0)).1, m.forward((edge, 30.0)).1);
            assert!(top > -14.5 && (top + bottom).abs() < 1e-3, "{top} {bottom}");
        }
        // The smallest module is at the sides, in both directions.
        let area = (0.0, 0.0, 40.0, 30.0);
        assert!(m.min_module(area, true, false) < 0.6);
        assert!(m.min_module(area, false, true) < 0.96);
    }

    #[test]
    fn yaw_turns_a_bottle_label_around_its_axis() {
        let turned = Shape {
            rotation: 0.0,
            tilt: (0.6, 0.0),
            distance: 4.0,
            curvature: 1.2,
            warp: 0.0,
            crumple: 0.0,
        };
        let m = mapping((40.0, 30.0), &turned);
        // One side turns past the silhouette and hides; its probes find the
        // near surface instead.
        let hidden = m.forward((0.5, 15.0));
        let seen = m.inverse(hidden).expect("on the bottle");
        assert!((seen.0 - 0.5).abs() > 1.0, "{seen:?}");
        let near = m.forward((39.5, 15.0));
        let back = m.inverse(near).expect("visible");
        assert!((back.0 - 39.5).abs() < 0.05, "{back:?}");
        // Surface angles shift by the yaw.
        assert!((m.surface_angle(20.0) + 0.6).abs() < 1e-3);
    }

    #[test]
    fn similarity_module_is_the_scale() {
        let flat = Shape {
            rotation: 0.7,
            tilt: (0.0, 0.0),
            distance: 2.0,
            curvature: 0.0,
            warp: 0.0,
            crumple: 0.0,
        };
        let mut m = mapping((40.0, 30.0), &flat);
        m.scale = 2.5;
        let s = m.min_module((0.0, 0.0, 40.0, 30.0), true, true);
        assert!((s - 2.5).abs() < 1e-3, "{s}");
    }
}
