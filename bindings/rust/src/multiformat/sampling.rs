//! Samples between the pixels of an image.
#![forbid(unsafe_code)]
use crate::multiformat::numeric::{f32_usize, f64_usize, usize_f32, usize_f64};
use crate::multiformat::qr_detect::map;
use std::array::from_fn;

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

    /// [`Self::bilinear_level`] at `N` places taken together, which vectorizes; white outside
    /// the image.
    #[inline]
    pub(crate) fn levels<const N: usize>(self, places: [[f32; N]; 2]) -> [f32; N] {
        let [columns, rows] = [self.width, self.height];
        let ([xs, ys], right, down) = (places, usize::from(columns > 1), usize::from(rows > 1));
        // The only column or row is its own neighbor.
        let (x, fx, x_off) = cells(xs, columns - 1, right);
        let (y, fy, y_off) = cells(ys, rows - 1, down);
        let below = down * columns;
        let mut pixels = [[0.; N]; 4];
        for k in 0..N {
            let first = y[k] * columns + x[k];
            let pair = |at: usize| {
                let pair = &self.data[at..=at + right];
                [pair[0], pair[right]].map(f32::from)
            };
            [pixels[0][k], pixels[1][k]] = pair(first);
            [pixels[2][k], pixels[3][k]] = pair(first + below);
        }
        let blend = |a: &[f32; N], b: &[f32; N], share: &[f32; N]| -> [f32; N] {
            from_fn(|k| a[k] * (1. - share[k]) + b[k] * share[k])
        };
        let upper = blend(&pixels[0], &pixels[1], &fx);
        let lower = blend(&pixels[2], &pixels[3], &fx);
        let levels = blend(&upper, &lower, &fy);
        from_fn(|k| {
            if x_off[k] + y_off[k] > 0.01 {
                255.
            } else {
                levels[k]
            }
        })
    }
}

/// The cell from which each place along an axis is blended with the `next`, its share of that
/// one, and how far the place lies outside `0..=last`.
#[inline]
fn cells<const N: usize>(
    places: [f32; N],
    last: usize,
    next: usize,
) -> ([usize; N], [f32; N], [f32; N]) {
    let end = usize_f32(last);
    let inside = places.map(|at| at.max(0.).min(end));
    let cells = inside.map(|at| f32_usize(at).min(last - next));
    (
        cells,
        from_fn(|k| inside[k] - usize_f32(cells[k])),
        from_fn(|k| (places[k] - inside[k]).abs()),
    )
}

/// Pictures for the tests of the readers.
#[cfg(test)]
pub(crate) mod pictures {
    use crate::multiformat::numeric::{f32_u8, usize_f32};

    /// An image of `[width, height]` in which every pixel has the mean `level` of 16 places in it.
    pub(crate) fn drawn([width, height]: [usize; 2], level: impl Fn(f32, f32) -> f32) -> Vec<u8> {
        let part = |k: usize| usize_f32(k) / 4. + 0.125;
        let pixel = |i: usize| {
            let [x, y] = [i % width, i / width].map(usize_f32);
            let levels = (0..16).map(|k| level(x + part(k % 4), y + part(k / 4)));
            f32_u8(levels.sum::<f32>() / 16.)
        };
        (0..width * height).map(pixel).collect()
    }

    /// `gray` blurred by a standard deviation of the root of half of `passes` pixels.
    pub(crate) fn blurred(mut gray: Vec<u8>, width: usize, passes: usize) -> Vec<u8> {
        for _ in 0..passes {
            for step in [1, width] {
                let level = |at: usize| u16::from(gray.get(at).copied().unwrap_or(220));
                let soft = |at: usize| {
                    let sum = level(at.wrapping_sub(step)) + 2 * level(at) + level(at + step);
                    u8::try_from((sum + 2) / 4).unwrap()
                };
                gray = (0..gray.len()).map(soft).collect();
            }
        }
        gray
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn levels_taken_together_are_those_of_single_places() {
        for (width, height) in [(1, 1), (1, 7), (9, 1), (9, 7)] {
            let data: Vec<u8> = (0..width * height)
                .map(|i| u8::try_from((i * 71 + i / 3) % 256).unwrap())
                .collect();
            let image = Gray::new(&data, width, height);
            for i in 0..100_u8 {
                let xs: [f32; 4] = from_fn(|k| f32::from(i) / 8. - 2. + usize_f32(k) * 2.5);
                let ys = xs.map(|x| 7. - x * 0.75);
                for (level, (x, y)) in image
                    .levels([xs, ys])
                    .into_iter()
                    .zip(xs.into_iter().zip(ys))
                {
                    let single = image.level_inside(x.into(), y.into()).unwrap_or(255.);
                    assert!((f64::from(level) - single).abs() < 1e-3);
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
