//! Altered copies of an image. High scans them after the image itself: symbols that one
//! sampling of the pixels just misses often read from a slightly different one.
// Sides stay below 2^17 and every value converted back is within its target range.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
use crate::Quad;
use crate::multiformat::sampling::Gray;

/// Gray level around a turned copy.
const SURROUND: u8 = 128;
/// Images above this many pixels are reduced for the turned copy, smaller ones enlarged.
const REDUCED_PIXELS: usize = 500_000;
/// Images up to this many pixels also get an enlarged copy.
const ENLARGED_PIXELS: usize = 4_000_000;
/// Longest side a scan accepts.
const MAX_SIDE: f64 = 65_535.;
/// Largest copy, relative to the image's pixels or [`REDUCED_PIXELS`] if that is more:
/// turning a long strip would otherwise surround it with a huge empty frame.
const MAX_GROWTH: usize = 4;

/// Most reads that are blanked before a copy is made. On sheets of more symbols the read
/// ones help to find their neighbours.
pub(crate) const MOST_BLANKED: usize = 4;

/// How a copy differs from the image.
#[derive(Clone, Copy)]
pub(crate) struct Alteration {
    /// Side length relative to the image.
    scale: f64,
    /// Turn about the center, in degrees.
    degrees: f64,
}

/// The copies of a `width` x `height` image, in scan order.
pub(crate) fn alterations(width: usize, height: usize) -> impl Iterator<Item = Alteration> {
    let pixels = width * height;
    let turned = Alteration {
        scale: if pixels > REDUCED_PIXELS { 0.7 } else { 1.2 },
        degrees: 10.,
    };
    let enlarged = (pixels <= ENLARGED_PIXELS).then_some(Alteration {
        scale: 1.5,
        degrees: 0.,
    });
    std::iter::once(turned).chain(enlarged)
}

/// Blank the quad on the `pixels` of an image: fill it with the lightest level within.
pub(crate) fn blank(pixels: &mut [u8], width: usize, quad: &Quad) {
    let height = pixels.len() / width;
    let spans = (0..height).filter_map(|y| {
        let level = y as f64 + 0.5;
        let crossings = (0..4).filter_map(|side| {
            let ([x, from], [end, to]) = (quad[side], quad[(side + 1) % 4]);
            ((from <= level) != (to <= level)).then(|| x + (end - x) * (level - from) / (to - from))
        });
        let [left, right] = crossings
            .fold([f64::INFINITY, 0.], |[left, right], x| {
                [x.min(left), x.max(right)]
            })
            .map(|x| x.clamp(0., width as f64).round() as usize);
        (left < right).then_some(y * width + left..y * width + right)
    });
    let spans: Vec<_> = spans.collect();
    let within = spans.iter().flat_map(|span| &pixels[span.clone()]);
    let lightest = within.copied().max().unwrap_or_default();
    for span in spans {
        pixels[span].fill(lightest);
    }
}

/// A grayscale copy with packed rows.
pub(crate) struct Copy {
    pixels: Vec<u8>,
    width: usize,
    height: usize,
    /// Source coordinates of the copy's origin, and their change per copy column and row.
    origin: [f64; 2],
    column: [f64; 2],
    row: [f64; 2],
}

impl Copy {
    /// `None` where the copy would become too large.
    pub(crate) fn new(image: Gray<'_>, alteration: Alteration) -> Option<Self> {
        let (width, height) = (image.width as f64, image.height as f64);
        let (sin, cos) = alteration.degrees.to_radians().sin_cos();
        let extent = |along: f64, across: f64| {
            (alteration.scale * (along * cos.abs() + across * sin.abs())).ceil()
        };
        let (new_width, new_height) = (extent(width, height), extent(height, width));
        let most_pixels = MAX_GROWTH * (image.width * image.height).max(REDUCED_PIXELS);
        if new_width.max(new_height) > MAX_SIDE || new_width * new_height > most_pixels as f64 {
            return None;
        }
        let column = [cos / alteration.scale, sin / alteration.scale];
        let row = [-column[1], column[0]];
        let origin = [0, 1].map(|axis| {
            [width, height][axis] / 2. - column[axis] * new_width / 2. - row[axis] * new_height / 2.
        });
        let mut copy = Self {
            pixels: vec![SURROUND; new_width as usize * new_height as usize],
            width: new_width as usize,
            height: new_height as usize,
            origin,
            column,
            row,
        };
        copy.sample(image.data, image.width, image.height);
        Some(copy)
    }

    /// Fill the copy by bilinear interpolation; places outside the image stay as they are.
    fn sample(&mut self, gray: &[u8], width: usize, height: usize) {
        let step = self.column.map(|value| value as f32);
        for (y, line) in self.pixels.chunks_exact_mut(self.width).enumerate() {
            let start = [0, 1].map(|axis| {
                (self.origin[axis] + self.row[axis] * (y as f64 + 0.5) + self.column[axis] * 0.5
                    - 0.5) as f32
            });
            for (x, pixel) in line.iter_mut().enumerate() {
                let at = [0, 1].map(|axis| start[axis] + step[axis] * x as f32);
                if at[0] < 0. || at[1] < 0. {
                    continue;
                }
                let (left, top) = (at[0] as usize, at[1] as usize);
                if left + 1 >= width || top + 1 >= height {
                    continue;
                }
                let (dx, dy) = (at[0] - left as f32, at[1] - top as f32);
                let first = top * width + left;
                let value = |index: usize| f32::from(gray[index]);
                let upper = value(first) + (value(first + 1) - value(first)) * dx;
                let below = first + width;
                let lower = value(below) + (value(below + 1) - value(below)) * dx;
                *pixel = (upper + (lower - upper) * dy + 0.5) as u8;
            }
        }
    }

    pub(crate) fn image(&self) -> Gray<'_> {
        Gray::new(&self.pixels, self.width, self.height)
    }

    /// Map a polygon found on the copy to the source image.
    pub(crate) fn to_source(&self, polygon: &mut Quad) {
        for point in polygon {
            let [x, y] = *point;
            *point =
                [0, 1].map(|axis| self.origin[axis] + self.column[axis] * x + self.row[axis] * y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Copy, Gray, alterations, blank};

    /// A turned dark square disappears and nothing around it changes, even if it
    /// reaches beyond the image.
    #[test]
    fn a_blanked_quad_is_as_light_as_its_paper() {
        for center in [20., 3.] {
            let [quad, larger] = [8., 9.].map(|r| {
                [[-r, 0.], [0., -r], [r, 0.], [0., r]].map(|[x, y]| [center + x, 20. + y])
            });
            let mut pixels: Vec<u8> = (0..40 * 40)
                .map(|at| {
                    let away = [at % 40, at / 40].map(|v| f64::from(v) + 0.5);
                    let away = (away[0] - center).abs() + (away[1] - 20.).abs();
                    if away < 8. {
                        30
                    } else if away < 9.5 {
                        200
                    } else {
                        90
                    }
                })
                .collect();
            let before = pixels.clone();
            blank(&mut pixels, 40, &larger);
            let expected = before.iter().map(|&v| if v == 30 { 200 } else { v });
            assert!(pixels.iter().copied().eq(expected));
            pixels.clone_from(&before);
            blank(&mut pixels, 40, &quad.map(|p| p.map(|v| v + 100.)));
            assert_eq!(pixels, before);
        }
    }

    /// A dark block keeps its place on both copies.
    #[test]
    fn copies_map_back_to_the_source() {
        let (width, height) = (200, 120);
        let mut pixels = vec![255_u8; width * height];
        for y in 40..60 {
            pixels[y * width + 130..y * width + 160].fill(0);
        }
        let source = Gray::new(&pixels, width, height);
        let copies: Vec<_> = alterations(width, height)
            .map(|alteration| Copy::new(source, alteration).unwrap())
            .collect();
        assert_eq!(copies.len(), 2);
        for copy in copies {
            let image = copy.image();
            let dark: Vec<[f64; 2]> = (0..image.width * image.height)
                .filter(|&at| image.data[at] < 64)
                .map(|at| {
                    [
                        (at % image.width) as f64 + 0.5,
                        (at / image.width) as f64 + 0.5,
                    ]
                })
                .collect();
            let mean = [0, 1]
                .map(|axis| dark.iter().map(|point| point[axis]).sum::<f64>() / dark.len() as f64);
            let mut polygon = [mean; 4];
            copy.to_source(&mut polygon);
            let [x, y] = polygon[0];
            assert!((x - 145.).abs() < 0.5 && (y - 50.).abs() < 0.5, "{x} {y}");
        }
    }

    #[test]
    fn a_long_strip_gets_no_huge_copy() {
        let pixels = vec![255_u8; 65_535 * 12];
        let source = Gray::new(&pixels, 65_535, 12);
        assert!(alterations(65_535, 12).all(|alteration| Copy::new(source, alteration).is_none()));
    }
}
