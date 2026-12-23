//! Working-raster preparation and Scharr tensors; storage belongs to the detector.
use super::{Bounds, Frame, Image, Quad, Tile, scharr};
use crate::multiformat::numeric::{f64_f32, f64_usize, usize_f32, usize_f64};

#[derive(Default)]
pub(super) struct Raster {
    pub width: usize,
    pub height: usize,
    /// The sides of the image.
    pub source: [usize; 2],
    pub scale: f64,
    pub gray: Vec<f32>,
    pub gx: Vec<f32>,
    pub gy: Vec<f32>,
    pub tiles: Vec<Tile>,
}
impl Raster {
    /// Fit the raster to an image, with empty tiles and `working_dimension` pixels on its
    /// long side at most.
    pub fn resize(&mut self, im: Image<'_>, working_dimension: f64) {
        self.source = [im.width, im.height];
        self.scale = (working_dimension / usize_f64(im.width.max(im.height))).min(1.);
        self.width = f64_usize((usize_f64(im.width) * self.scale).round()).max(3);
        self.height = f64_usize((usize_f64(im.height) * self.scale).round()).max(3);
        self.tiles.clear();
        let tiles = self.tiles_across() * self.height.div_ceil(8);
        self.tiles.resize(tiles, Tile::default());
    }
    pub fn tiles_across(&self) -> usize {
        self.width.div_ceil(8)
    }
    /// The corners of `bounds` in the image.
    pub fn outline(&self, frame: Frame, bounds: Bounds) -> Quad {
        let [width, height] = self.source.map(usize_f64);
        frame.corners(bounds).map(|[x, y]| {
            [
                x * width / usize_f64(self.width),
                y * height / usize_f64(self.height),
            ]
        })
    }
    pub fn prepare(&mut self, im: Image<'_>, working_dimension: f64) {
        self.resize(im, working_dimension);
        let length = self.width * self.height;
        self.gray.resize(length, 0.);
        self.gx.resize(length, 0.);
        self.gy.resize(length, 0.);
        // Image borders leave cells unwritten; clear old gradients.
        self.gx.fill(0.);
        self.gy.fill(0.);
        self.sample(im);
        self.gradients();
    }
    fn sample(&mut self, im: Image<'_>) {
        let mut histogram_lanes = [[0usize; 256]; 4];
        self.sample_nearest(im, &mut histogram_lanes);
        condition(&mut self.gray, &histogram_lanes);
    }
    fn sample_nearest(&mut self, im: Image<'_>, histogram_lanes: &mut [[usize; 256]; 4]) {
        let (working_width, working_height) = (self.width, self.height);
        let gray = &mut self.gray;

        // Source-column mapping is invariant across all output rows. The integer
        // 77/150/29 weights over 256 give exactly the f64 binary-fraction luminance.
        let columns: Vec<_> = (0..working_width)
            .map(|x| {
                f64_usize(
                    ((usize_f64(x) + 0.5) * usize_f64(im.width) / usize_f64(working_width)).floor(),
                )
                .min(im.width - 1)
                    * im.channels
            })
            .collect();
        for y in 0..working_height {
            let sy = f64_usize(
                ((usize_f64(y) + 0.5) * usize_f64(im.height) / usize_f64(working_height)).floor(),
            )
            .min(im.height - 1);
            let row = &im.data[sy * im.stride..];
            let dst = &mut gray[y * working_width..(y + 1) * working_width];
            if im.channels == 1 {
                for (x, &i) in columns.iter().enumerate() {
                    let value = row[i];
                    dst[x] = f32::from(value);
                    histogram_lanes[x & 3][usize::from(value)] += 1;
                }
            } else {
                for (x, &i) in columns.iter().enumerate() {
                    let weighted = 77 * u32::from(row[i])
                        + 150 * u32::from(row[i + 1])
                        + 29 * u32::from(row[i + 2]);
                    dst[x] = f64_f32(f64::from(weighted)) / 256.;
                    // The bounded 16-bit weighted sum's high byte equals floor(gray).
                    histogram_lanes[x & 3][usize::from(weighted.to_le_bytes()[1])] += 1;
                }
            }
        }
    }

    fn gradients(&mut self) {
        let (width, tw) = (self.width, self.tiles_across());
        for y in 1..self.height - 1 {
            let rows = [y - 1, y, y + 1].map(|y| &self.gray[y * width..][..width]);
            let tiles = &mut self.tiles[y / 8 * tw..][..tw];
            let gx = &mut self.gx[y * width..][..width];
            let gy = &mut self.gy[y * width..][..width];
            for x in 1..width - 1 {
                let gradient = scharr(rows.map(|row| [row[x - 1], row[x], row[x + 1]]));
                [gx[x], gy[x]] = gradient;
                tiles[x / 8].tensor.add(gradient.map(f64::from));
            }
        }
        for tile in &mut self.tiles {
            tile.classify(0.60);
        }
    }
}

fn condition(gray: &mut [f32], histogram_lanes: &[[usize; 256]; 4]) {
    // Only the <=768px working gray raster is conditioned. Source RGB stays
    // untouched; the decoder samples original pixels with its own contrast gates.
    let histogram: [usize; 256] =
        std::array::from_fn(|i| histogram_lanes.iter().map(|lane| lane[i]).sum());
    let quantile = |target: usize| {
        let mut sum = 0;
        for (i, &count) in histogram.iter().enumerate() {
            sum += count;
            if sum > target {
                return usize_f32(i);
            }
        }
        255.
    };
    let lo = quantile(gray.len() * 2 / 100);
    let hi = quantile(gray.len() * 98 / 100);
    let span = hi - lo;
    if (8.0..96.0).contains(&span) {
        let gain = (192. / span).min(8.);
        for v in gray.iter_mut() {
            *v = ((*v - lo) * gain).clamp(0., 255.);
        }
    }
}
