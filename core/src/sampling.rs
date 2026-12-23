//! Validated borrowed images and samples between their pixels.
#![forbid(unsafe_code)]
use std::fmt;

pub use barcode_multiformat::MAX_IMAGE_BYTES;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Dimensions,
    Channels,
    Stride,
    BufferLength,
    OutputShape,
    Parameters,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid sampler {self:?}")
    }
}
impl std::error::Error for Error {}

/// Pixel coordinates refer to the original image; stride is in bytes.
#[derive(Clone, Copy)]
pub struct ImageView<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) channels: usize,
    pub(crate) stride: usize,
}
const fn luminance_table(weight: f64) -> [f64; 256] {
    let mut a = [0.; 256];
    let mut i = 0;
    while i < 256 {
        a[i] = weight * crate::numeric::usize_f64(i);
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
impl<'a> ImageView<'a> {
    /// # Errors
    /// Rejects invalid dimensions, channels, stride, size overflow and undersized image buffers.
    pub fn new(
        data: &'a [u8],
        width: usize,
        height: usize,
        channels: usize,
        stride: usize,
    ) -> Result<Self, Error> {
        let required = image_len(width, height, channels, stride)?;
        if data.len() < required {
            return Err(Error::BufferLength);
        }
        Ok(Self {
            data,
            width,
            height,
            channels,
            stride,
        })
    }

    /// The reference of [`BilinearCursor::sample`].
    #[cfg(test)]
    pub(crate) fn bilinear(self, x: f64, y: f64) -> f32 {
        use crate::numeric::{f64_f32, f64_usize, usize_f64};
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
/// vertically: changing either order changes rounding and can flip borderline decisions
/// (core/README.md, Numerical rules).
pub(crate) struct BilinearCursor<'a> {
    image: ImageView<'a>,
    key: [usize; 4],
    values: [f64; 4],
}
impl<'a> BilinearCursor<'a> {
    pub(crate) fn new(image: ImageView<'a>) -> Self {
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
            && x0 < crate::numeric::usize_f64(image.width - 1)
            && y0 < crate::numeric::usize_f64(image.height - 1)
        {
            let left = crate::numeric::f64_usize(x0) * image.channels;
            let top = crate::numeric::f64_usize(y0) * image.stride;
            (left, left + image.channels, top, top + image.stride)
        } else {
            (
                crate::numeric::f64_usize(x0.clamp(0., crate::numeric::usize_f64(image.width - 1)))
                    * image.channels,
                crate::numeric::f64_usize(
                    (x0 + 1.).clamp(0., crate::numeric::usize_f64(image.width - 1)),
                ) * image.channels,
                crate::numeric::f64_usize(
                    y0.clamp(0., crate::numeric::usize_f64(image.height - 1)),
                ) * image.stride,
                crate::numeric::f64_usize(
                    (y0 + 1.).clamp(0., crate::numeric::usize_f64(image.height - 1)),
                ) * image.stride,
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
        crate::numeric::f64_f32(
            (top_left * (1. - fx) + top_right * fx) * (1. - fy)
                + (bottom_left * (1. - fx) + bottom_right * fx) * fy,
        )
    }
}

/// # Errors
/// Rejects zero/oversized dimensions, unsupported channel counts, short strides and size overflow.
pub fn image_len(
    width: usize,
    height: usize,
    channels: usize,
    stride: usize,
) -> Result<usize, Error> {
    if width == 0 || height == 0 {
        return Err(Error::Dimensions);
    }
    if ![1, 3, 4].contains(&channels) {
        return Err(Error::Channels);
    }
    let row = width.checked_mul(channels).ok_or(Error::Dimensions)?;
    if stride < row {
        return Err(Error::Stride);
    }
    let n = (height - 1)
        .checked_mul(stride)
        .and_then(|n| n.checked_add(row))
        .ok_or(Error::Dimensions)?;
    if n > MAX_IMAGE_BYTES {
        return Err(Error::Dimensions);
    }
    Ok(n)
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
                let image = ImageView::new(&data, width, height, channels, stride).unwrap();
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

    #[test]
    fn validates_images() {
        for (w, h, c, s, e) in [
            (0, 1, 1, 1, Error::Dimensions),
            (usize::MAX, 2, 3, 3, Error::Dimensions),
            (1, 1, 2, 2, Error::Channels),
            (2, 1, 3, 5, Error::Stride),
            (2, 2, 1, 2, Error::BufferLength),
        ] {
            assert_eq!(ImageView::new(&[0; 3], w, h, c, s).err(), Some(e));
        }
        assert!(ImageView::new(&[0; 8], 2, 2, 3, 2).is_err());
        assert!(ImageView::new(&[0; 10], 2, 2, 3, 4).is_err());
        assert!(ImageView::new(&[0; 14], 2, 2, 3, 8).is_ok());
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
