//! Samples between the pixels of an image.
#![forbid(unsafe_code)]
use crate::multiformat::numeric::{f32_usize, f64_f32, f64_usize, usize_f32, usize_f64};
use crate::multiformat::qr_detect::map;

/// A gray image in packed rows, as every reader gets it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Gray<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) width: usize,
    pub(crate) height: usize,
}

impl<'a> Gray<'a> {
    pub(crate) const fn new(data: &'a [u8], width: usize, height: usize) -> Self {
        Self {
            data,
            width,
            height,
        }
    }

    /// The gray level of the pixel (`x`, `y`).
    #[inline]
    pub(crate) fn at(self, x: usize, y: usize) -> f64 {
        f64::from(self.data[y * self.width + x])
    }

    /// Edge-clamped bilinear gray level at the position (`x`, `y`).
    #[inline]
    pub(crate) fn bilinear_level(self, x: f64, y: f64) -> f64 {
        let [right, bottom] = [self.width, self.height].map(|side| usize_f64(side - 1));
        self.level_within(x.clamp(0., right), y.clamp(0., bottom))
    }

    /// [`Self::bilinear_level`] at a position in the image; none outside.
    #[inline]
    pub(crate) fn level_inside(self, x: f64, y: f64) -> Option<f64> {
        let [right, bottom] = [self.width, self.height].map(|side| usize_f64(side - 1));
        (x >= 0. && y >= 0. && x <= right && y <= bottom).then(|| self.level_within(x, y))
    }

    /// [`Self::bilinear_level`] at a position within the outer pixel centers.
    #[inline]
    pub(crate) fn level_within(self, x: f64, y: f64) -> f64 {
        let (x0, y0) = (f64_usize(x), f64_usize(y));
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (fx, fy) = (x - usize_f64(x0), y - usize_f64(y0));
        (self.at(x0, y0) * (1. - fx) + self.at(x1, y0) * fx) * (1. - fy)
            + (self.at(x0, y1) * (1. - fx) + self.at(x1, y1) * fx) * fy
    }

    /// The gray level at a place counted from the center of the first pixel; the last row
    /// and column extend beyond their centers.
    #[inline]
    pub(crate) fn between(self, [x, y]: [f32; 2]) -> f32 {
        let (left, top) = (f32_usize(x), f32_usize(y));
        let right = (left + 1).min(self.width - 1);
        let bottom = (top + 1).min(self.height - 1);
        let (fx, fy) = (x - usize_f32(left), y - usize_f32(top));
        let value = |column: usize, row: usize| f32::from(self.data[row * self.width + column]);
        let upper = value(left, top) * (1. - fx) + value(right, top) * fx;
        let lower = value(left, bottom) * (1. - fx) + value(right, bottom) * fx;
        upper * (1. - fy) + lower * fy
    }

    /// Whether a place, counted from the center of the first pixel, lies between four pixels.
    #[inline]
    pub(crate) fn surrounds(self, [x, y]: [f32; 2]) -> bool {
        let [right, bottom] = [self.width, self.height].map(|side| usize_f32(side - 1));
        x >= 0. && y >= 0. && x < right && y < bottom
    }

    /// [`Self::between`] four pixels; none elsewhere.
    #[inline]
    pub(crate) fn inside(self, place: [f32; 2]) -> Option<f32> {
        self.surrounds(place).then(|| self.between(place))
    }

    /// [`Self::between`] four pixels, blended by differences, which rounds differently.
    #[inline]
    pub(crate) fn blended(self, [x, y]: [f32; 2]) -> f32 {
        let (column, row) = (f32_usize(x), f32_usize(y));
        let (fx, fy) = (x - usize_f32(column), y - usize_f32(row));
        let pairs = &self.data[row * self.width + column..];
        let blend = |a: u8, b: u8| f32::from(a) + fx * (f32::from(b) - f32::from(a));
        let upper = blend(pairs[0], pairs[1]);
        let lower = blend(pairs[self.width], pairs[self.width + 1]);
        upper + fy * (lower - upper)
    }

    /// The gray level at the grid position (`x`, `y`) under the projective `transform`, or
    /// `None` off the image. Pixels are areas centered at half-integer source coordinates;
    /// the last row and column extend to the edge of the image.
    pub(crate) fn projected(self, transform: &[f32; 8], x: f32, y: f32) -> Option<f32> {
        let [x, y] = map(transform, x, y).map(|v| v - 0.5);
        let [right, bottom] = [self.width, self.height].map(|side| usize_f32(side - 1));
        (x >= 0. && y >= 0. && x <= right && y <= bottom).then(|| self.between([x, y]))
    }

    /// The reference of [`BilinearCursor::sample`].
    #[cfg(test)]
    pub(crate) fn bilinear(self, x: f64, y: f64) -> f32 {
        let gray = |x: f64, y: f64| {
            let x = f64_usize(x.clamp(0., usize_f64(self.width - 1)));
            let y = f64_usize(y.clamp(0., usize_f64(self.height - 1)));
            self.at(x, y)
        };
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        f64_f32(
            (gray(x0, y0) * (1. - fx) + gray(x0 + 1., y0) * fx) * (1. - fy)
                + (gray(x0, y0 + 1.) * (1. - fx) + gray(x0 + 1., y0 + 1.) * fx) * fy,
        )
    }
}

/// Bilinear samples of one image that keep the gray levels of the last footprint for the next.
/// Rows are blended horizontally before vertically: the other order changes rounding and can
/// flip borderline decisions.
pub(crate) struct BilinearCursor<'a> {
    image: Gray<'a>,
    key: [usize; 4],
    values: [f64; 4],
}
impl<'a> BilinearCursor<'a> {
    pub(crate) fn new(image: Gray<'a>) -> Self {
        Self {
            image,
            key: [usize::MAX; 4],
            values: [0.; 4],
        }
    }

    #[expect(
        clippy::inline_always,
        reason = "Keep the same inlining policy as the source sampler; paired benchmarks decide whether cross-sample reuse is worthwhile."
    )]
    #[inline(always)]
    pub(crate) fn sample(&mut self, x: f64, y: f64) -> f32 {
        let image = self.image;
        let x0 = x.floor();
        let y0 = y.floor();
        let fx = x - x0;
        let fy = y - y0;
        let (left, right, top, bottom) = if x0 >= 0.
            && y0 >= 0.
            && x0 < usize_f64(image.width - 1)
            && y0 < usize_f64(image.height - 1)
        {
            let left = f64_usize(x0);
            let top = f64_usize(y0) * image.width;
            (left, left + 1, top, top + image.width)
        } else {
            (
                f64_usize(x0.clamp(0., usize_f64(image.width - 1))),
                f64_usize((x0 + 1.).clamp(0., usize_f64(image.width - 1))),
                f64_usize(y0.clamp(0., usize_f64(image.height - 1))) * image.width,
                f64_usize((y0 + 1.).clamp(0., usize_f64(image.height - 1))) * image.width,
            )
        };
        let key = [left, right, top, bottom];
        if key != self.key {
            let gray = |i: usize| f64::from(image.data[i]);
            let [old_left, old_right, old_top, old_bottom] = self.key;
            let [tl, tr, bl, br] = self.values;
            self.values = if top == old_top && bottom == old_bottom && left == old_right {
                [tr, gray(top + right), br, gray(bottom + right)]
            } else if top == old_top && bottom == old_bottom && right == old_left {
                [gray(top + left), tl, gray(bottom + left), bl]
            } else if left == old_left && right == old_right && top == old_bottom {
                [bl, br, gray(bottom + left), gray(bottom + right)]
            } else if left == old_left && right == old_right && bottom == old_top {
                [gray(top + left), gray(top + right), tl, tr]
            } else {
                [
                    gray(top + left),
                    gray(top + right),
                    gray(bottom + left),
                    gray(bottom + right),
                ]
            };
            self.key = key;
        }
        let [top_left, top_right, bottom_left, bottom_right] = self.values;
        f64_f32(
            (top_left * (1. - fx) + top_right * fx) * (1. - fy)
                + (bottom_left * (1. - fx) + bottom_right * fx) * fy,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_matches_uncached_bits_at_boundaries_and_in_both_directions() {
        for (width, height) in [(1, 1), (1, 7), (9, 1), (9, 7)] {
            let data: Vec<u8> = (0..width * height)
                .map(|i| u8::try_from((i * 71 + i / 3) % 256).unwrap())
                .collect();
            let image = Gray::new(&data, width, height);
            let mut cursor = BilinearCursor::new(image);
            for direction in [1., -1.] {
                for i in 0..400 {
                    let x = direction * (f64::from(i) / 23. - 2.);
                    let y = (f64::from(i) / 31.).sin() * 8.;
                    assert_eq!(
                        cursor.sample(x, y).to_bits(),
                        image.bilinear(x, y).to_bits()
                    );
                }
            }
        }
    }
    #[test]
    fn bilinear_source_samples_preserve_pixel_centers_and_reject_outside_points() {
        let image = Gray::new(&[0, 10, 20, 30], 2, 2);
        let identity = [1., 0., 0., 0., 1., 0., 0., 0.];
        for (x, y, expected) in [(0.5, 0.5, 0.), (1., 1., 15.), (1.5, 1.5, 30.)] {
            let actual = image.projected(&identity, x, y).unwrap();
            assert!((actual - expected).abs() < f32::EPSILON);
        }
        for (x, y) in [
            (0.49, 0.5),
            (1.51, 1.5),
            (f32::NAN, 1.),
            (1., f32::INFINITY),
        ] {
            assert!(image.projected(&identity, x, y).is_none());
        }
    }
}
