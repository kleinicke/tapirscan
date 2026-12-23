//! Samples between the pixels of an image.
#![forbid(unsafe_code)]
use crate::Image;
use crate::multiformat::numeric::{f64_f32, f64_usize, usize_f64};

const fn luminance_table(weight: f64) -> [f64; 256] {
    let mut a = [0.; 256];
    let mut i = 0;
    while i < 256 {
        a[i] = weight * usize_f64(i);
        i += 1;
    }
    a
}
const RED: [f64; 256] = luminance_table(0.299);
const GREEN: [f64; 256] = luminance_table(0.587);
const BLUE: [f64; 256] = luminance_table(0.114);
#[inline]
fn rgb_luminance(r: u8, g: u8, b: u8) -> f64 {
    RED[r as usize] + GREEN[g as usize] + BLUE[b as usize]
}
impl Image<'_> {
    /// Luminance as a binary fraction: all weighted terms and their sum are exact integers below 65536.
    #[inline]
    pub(crate) fn fixed_luminance(self, offset: usize) -> f64 {
        if self.channels == 1 {
            f64::from(self.data[offset])
        } else {
            f64::from(
                77 * u32::from(self.data[offset])
                    + 150 * u32::from(self.data[offset + 1])
                    + 29 * u32::from(self.data[offset + 2]),
            ) / 256.
        }
    }
    /// Edge-clamped bilinear [`Self::fixed_luminance`] at the source position (`x`, `y`).
    #[inline]
    pub(crate) fn bilinear_luminance(self, x: f64, y: f64) -> f64 {
        let [right, bottom] = [self.width, self.height].map(|side| usize_f64(side - 1));
        self.luminance_within(x.clamp(0., right), y.clamp(0., bottom))
    }

    /// [`Self::bilinear_luminance`] at a position within the outer pixel centers.
    #[inline]
    pub(crate) fn luminance_within(self, x: f64, y: f64) -> f64 {
        let (x0, y0) = (f64_usize(x), f64_usize(y));
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (fx, fy) = (x - usize_f64(x0), y - usize_f64(y0));
        let at = |x: usize, y: usize| self.fixed_luminance(y * self.stride + x * self.channels);
        (at(x0, y0) * (1. - fx) + at(x1, y0) * fx) * (1. - fy)
            + (at(x0, y1) * (1. - fx) + at(x1, y1) * fx) * fy
    }

    /// The reference of [`BilinearCursor::sample`].
    #[cfg(test)]
    pub(crate) fn bilinear(self, x: f64, y: f64) -> f32 {
        use crate::multiformat::numeric::{f64_f32, f64_usize, usize_f64};
        let gray = |x: f64, y: f64| {
            let x = f64_usize(x.clamp(0., usize_f64(self.width - 1)));
            let y = f64_usize(y.clamp(0., usize_f64(self.height - 1)));
            let i = y * self.stride + x * self.channels;
            if self.channels == 1 {
                f64::from(self.data[i])
            } else {
                rgb_luminance(self.data[i], self.data[i + 1], self.data[i + 2])
            }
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
/// Pixels are converted to gray before interpolation, and rows are blended horizontally before
/// vertically: changing either order changes rounding and can flip borderline decisions.
pub(crate) struct BilinearCursor<'a> {
    image: Image<'a>,
    key: [usize; 4],
    values: [f64; 4],
}
impl<'a> BilinearCursor<'a> {
    pub(crate) fn new(image: Image<'a>) -> Self {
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
            let left = f64_usize(x0) * image.channels;
            let top = f64_usize(y0) * image.stride;
            (left, left + image.channels, top, top + image.stride)
        } else {
            (
                f64_usize(x0.clamp(0., usize_f64(image.width - 1))) * image.channels,
                f64_usize((x0 + 1.).clamp(0., usize_f64(image.width - 1))) * image.channels,
                f64_usize(y0.clamp(0., usize_f64(image.height - 1))) * image.stride,
                f64_usize((y0 + 1.).clamp(0., usize_f64(image.height - 1))) * image.stride,
            )
        };
        let key = [left, right, top, bottom];
        if key != self.key {
            let gray = |i: usize| {
                if image.channels == 1 {
                    f64::from(image.data[i])
                } else {
                    rgb_luminance(image.data[i], image.data[i + 1], image.data[i + 2])
                }
            };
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
    fn cursor_matches_uncached_bits_for_color_stride_boundary_and_direction() {
        for channels in [1, 3, 4] {
            for (width, height) in [(1, 1), (1, 7), (9, 1), (9, 7)] {
                let stride = width * channels + 5;
                let mut data = vec![0; stride * height];
                for (i, byte) in data.iter_mut().enumerate() {
                    *byte = u8::try_from((i * 71 + i / 3) % 256).unwrap();
                }
                let image = Image {
                    data: &data,
                    width,
                    height,
                    channels,
                    stride,
                };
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
    }
}

#[cfg(test)]
mod luminance_table_tests {
    use super::*;
    #[test]
    fn every_rgb_color_is_bit_identical() {
        for r in 0..=255u8 {
            for g in 0..=255u8 {
                for b in 0..=255u8 {
                    let old = 0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b);
                    assert_eq!(rgb_luminance(r, g, b).to_bits(), old.to_bits());
                }
            }
        }
    }
}

#[cfg(test)]
mod fixed_luminance_tests {
    use crate::Image;
    #[test]
    fn integer_luminance_preserves_all_rgb_triples() {
        for red in 0..=255_u8 {
            for green in 0..=255_u8 {
                for blue in 0..=255_u8 {
                    let data = [red, green, blue];
                    let image = Image {
                        data: &data,
                        width: 1,
                        height: 1,
                        channels: 3,
                        stride: 3,
                    };
                    let expected =
                        (77. * f64::from(red) + 150. * f64::from(green) + 29. * f64::from(blue))
                            / 256.;
                    assert_eq!(image.fixed_luminance(0).to_bits(), expected.to_bits());
                }
            }
        }
    }
}
