//! Bounded component-preserving Scharr localizer.
#![forbid(unsafe_code)]
use crate::Image;
use crate::multiformat::numeric::usize_f64;
use crate::multiformat::outline::{Proposal, Quad};
/// Sums of the products of gradients.
#[derive(Clone, Copy, Default)]
struct Tensor {
    xx: f64,
    xy: f64,
    yy: f64,
}
impl Tensor {
    #[inline]
    fn add(&mut self, [dx, dy]: [f64; 2]) {
        self.xx += dx * dx;
        self.xy += dx * dy;
        self.yy += dy * dy;
    }
    /// The main direction of the gradients, across the stripes.
    fn angle(self) -> f64 {
        0.5 * (2. * self.xy).atan2(self.xx - self.yy)
    }
    /// How well the gradients keep to that direction: about one for clean stripes.
    fn coherence(self) -> f64 {
        (self.xx - self.yy).hypot(2. * self.xy) / (self.xx + self.yy + 1.)
    }
}

#[derive(Clone, Default)]
struct Tile {
    tensor: Tensor,
    angle: f64,
    active: bool,
}
impl Tile {
    fn classify(&mut self, threshold: f64) {
        self.angle = self.tensor.angle();
        self.active = self.coherence() > threshold;
    }
    fn can_grow(&self) -> bool {
        self.coherence() >= 0.4
    }
    /// The coherence of the tensor, zero for tiles with little gradient energy.
    fn coherence(&self) -> f64 {
        if self.tensor.xx + self.tensor.yy > 64. * 80. {
            self.tensor.coherence()
        } else {
            0.
        }
    }
}

/// A frame turned by `angle`: `u` runs across the stripes and `v` along them.
#[derive(Clone, Copy)]
struct Frame {
    angle: f64,
    cos: f64,
    sin: f64,
}
impl Frame {
    fn new(angle: f64) -> Self {
        let (sin, cos) = (angle.sin(), angle.cos());
        Self { angle, cos, sin }
    }
    /// The coordinates `[u, v]` of a point.
    #[inline]
    fn place(self, [x, y]: [f64; 2]) -> [f64; 2] {
        [x * self.cos + y * self.sin, -x * self.sin + y * self.cos]
    }
    /// The point with the coordinates `[u, v]`.
    fn point(self, [u, v]: [f64; 2]) -> [f64; 2] {
        [u * self.cos - v * self.sin, u * self.sin + v * self.cos]
    }
    fn bounds(self, points: impl IntoIterator<Item = [f64; 2]>) -> Bounds {
        let mut bounds = Bounds {
            u0: f64::INFINITY,
            u1: f64::NEG_INFINITY,
            v0: f64::INFINITY,
            v1: f64::NEG_INFINITY,
        };
        for [u, v] in points.into_iter().map(|point| self.place(point)) {
            bounds.u0 = bounds.u0.min(u);
            bounds.u1 = bounds.u1.max(u);
            bounds.v0 = bounds.v0.min(v);
            bounds.v1 = bounds.v1.max(v);
        }
        bounds
    }
    /// The bounds of the tiles `ids` of a raster that is `tw` tiles wide.
    fn tile_bounds(self, ids: &[usize], tw: usize) -> Bounds {
        self.bounds(ids.iter().flat_map(|k| {
            let (x, y) = (usize_f64(k % tw * 8), usize_f64(k / tw * 8));
            [[x, y], [x + 8., y], [x, y + 8.], [x + 8., y + 8.]]
        }))
    }
    fn corners(self, Bounds { u0, u1, v0, v1 }: Bounds) -> Quad {
        [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(|place| self.point(place))
    }
}
#[derive(Clone, Copy)]
struct Bounds {
    u0: f64,
    u1: f64,
    v0: f64,
    v1: f64,
}

#[derive(Clone, Copy)]
struct Edge {
    at: [f64; 2],
    weight: f64,
}

/// The weight of a gradient as an edge across `frame`, if it is one.
fn edge_weight(dx: f64, dy: f64, frame: Frame) -> Option<f64> {
    // max(|dx|, |dy|) <= hypot <= |dx| + |dy|: these bounds only reject edges that the exact
    // test below rejects.
    let (x, y) = (dx.abs(), dy.abs());
    if x + y <= 18. {
        return None;
    }
    let projection = (dx * frame.cos + dy * frame.sin).abs();
    if projection <= 0.85 * x.max(y) {
        return None;
    }
    let weight = dx.hypot(dy);
    (weight > 18. && projection > 0.85 * weight).then_some(weight)
}

/// The angle between two undirected axes, which repeat every half turn.
fn distance(a: f64, b: f64) -> f64 {
    let d = (a - b).abs() % std::f64::consts::PI;
    d.min(std::f64::consts::PI - d)
}

/// The gradient in the middle of three rows of three gray levels. Levels that are multiples of
/// 1/256 give the exact one: no intermediate needs more than 20 bits.
#[inline]
fn scharr([top, middle, bottom]: [[f32; 3]; 3]) -> [f32; 2] {
    let dx = 3. * (top[2] - top[0]) + 10. * (middle[2] - middle[0]) + 3. * (bottom[2] - bottom[0]);
    let dy = 3. * (bottom[0] - top[0]) + 10. * (bottom[1] - top[1]) + 3. * (bottom[2] - top[2]);
    [dx / 16., dy / 16.]
}

mod groups;
mod proposals;
mod quick;
mod raster;
mod refinement;

/// Reusable working-raster storage. Owned by one scanner, never shared globally.
#[derive(Default)]
pub struct Detector {
    raster: raster::Raster,
}
impl Detector {
    /// Detect the primary grid while retaining scratch storage for the next frame.
    #[cfg(test)]
    pub fn detect(&mut self, im: Image<'_>) -> Vec<Proposal> {
        self.detect_at(im, 768.)
    }
    /// Sparse source-gradient hypotheses.
    pub fn detect_sparse(&mut self, im: Image<'_>) -> Vec<Proposal> {
        quick::detect(&mut self.raster, im)
    }
    /// Detect on a working raster of `working_dimension` pixels on the long side.
    pub fn detect_at(&mut self, im: Image<'_>, working_dimension: f64) -> Vec<Proposal> {
        self.raster.prepare(im, working_dimension);
        let groups = groups::collect(&self.raster, true);
        let fitted = proposals::fit(&self.raster, &groups);
        refinement::finish(im, self.raster.scale, fitted)
    }
}
#[cfg(test)]
pub fn detect(im: Image<'_>) -> Vec<Proposal> {
    Detector::default().detect(im)
}

#[cfg(test)]
mod reuse_tests {
    use super::{Detector, Image, Proposal};
    fn same(a: &[Proposal], b: &[Proposal]) {
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(b) {
            assert_eq!(
                a.polygon.map(|p| p.map(f64::to_bits)),
                b.polygon.map(|p| p.map(f64::to_bits))
            );
            assert_eq!(a.score.to_bits(), b.score.to_bits());
        }
    }
    #[test]
    fn reused_rasters_match_fresh_after_size_layout_and_grid_changes() {
        let mut detector = Detector::default();
        for (width, height, channels, dark) in [
            (801, 177, 4, false),
            (75, 91, 1, true),
            (127, 701, 3, false),
            (801, 177, 4, false),
        ] {
            let stride = width * channels + 7;
            let pixels: Vec<u8> = (0..stride * height)
                .map(|i| {
                    let value = u8::try_from((i * 37 + i / 17) % 256).unwrap();
                    if dark { 10 + value % 20 } else { value }
                })
                .collect();
            let image = Image {
                data: &pixels,
                width,
                height,
                channels,
                stride,
            };
            same(
                &detector.detect_sparse(image),
                &Detector::default().detect_sparse(image),
            );
            same(&detector.detect(image), &Detector::default().detect(image));
            same(
                &detector.detect_at(image, 640.),
                &Detector::default().detect_at(image, 640.),
            );
        }
    }
    #[test]
    fn repeated_frames_retain_the_four_large_allocations() {
        let mut detector = Detector::default();
        let pixels = vec![127; 801 * 151];
        let image = Image::gray(&pixels, 801, 151);
        detector.detect(image);
        let pointers = (
            detector.raster.gray.as_ptr(),
            detector.raster.gx.as_ptr(),
            detector.raster.gy.as_ptr(),
            detector.raster.tiles.as_ptr(),
        );
        detector.detect(image);
        assert_eq!(
            pointers,
            (
                detector.raster.gray.as_ptr(),
                detector.raster.gx.as_ptr(),
                detector.raster.gy.as_ptr(),
                detector.raster.tiles.as_ptr()
            )
        );
    }
}
