//! Parallel lines of pixels across an image.
use crate::multiformat::numeric::{f32_usize, f64_i64, usize_f32};

/// Lines at an angle to the rows of an image, one pixel apart, that cover all of it.
pub(crate) struct Lines<'a, T> {
    pixels: &'a [T],
    size: [usize; 2],
    cos: f32,
    sin: f32,
    /// The least place along a line and across the lines, from the origin of the image.
    least: [f32; 2],
    /// Pixels in a line, and lines.
    pub width: usize,
    pub height: usize,
}

impl<'a, T: Copy> Lines<'a, T> {
    pub fn new(pixels: &'a [T], size: [usize; 2], degrees: f32) -> Self {
        let (sin, cos) = if degrees == 0. {
            (0., 1.)
        } else {
            degrees.to_radians().sin_cos()
        };
        let [right, bottom] = size.map(|side| usize_f32(side) - 1.);
        let corners = [[0., 0.], [right, 0.], [right, bottom], [0., bottom]];
        let bounds = |place: &dyn Fn([f32; 2]) -> f32| {
            let places = corners.map(place);
            let least = places.into_iter().fold(f32::INFINITY, f32::min);
            let most = places.into_iter().fold(f32::NEG_INFINITY, f32::max);
            (least, f32_usize((most - least).ceil()) + 1)
        };
        let (along, width) = bounds(&|[x, y]| x * cos + y * sin);
        let (across, height) = bounds(&|[x, y]| y * cos - x * sin);
        Self {
            pixels,
            size,
            cos,
            sin,
            least: [along, across],
            width,
            height,
        }
    }

    /// The place in the image of the place `x` on line `y`.
    pub fn to_image(&self, x: f32, y: f32) -> [f32; 2] {
        let [x, y] = [x + self.least[0], y + self.least[1]];
        [x * self.cos - y * self.sin, x * self.sin + y * self.cos]
    }

    /// Fills `row` with the pixels of line `y` that lie in the image and returns the place of
    /// the first.
    pub fn sample(&self, y: usize, row: &mut Vec<T>) -> usize {
        row.clear();
        let w = self.size[0];
        if self.sin == 0. && [self.width, self.height] == self.size {
            row.extend_from_slice(&self.pixels[y * w..(y + 1) * w]);
            return 0;
        }
        // Places in 2^-32 pixels, half a pixel on so that whole pixels round to the nearest.
        let fixed = |v: f32| f64_i64(f64::from(v) * 4_294_967_296.);
        let first = self.to_image(0., usize_f32(y)).map(|v| fixed(v + 0.5));
        let step = [self.cos, self.sin].map(fixed);
        let count = i64::try_from(self.width).unwrap_or(i64::MAX);
        let ends = [0, 1].map(|axis| {
            let side = i64::try_from(self.size[axis]).unwrap_or(0) << 32;
            inside(first[axis], step[axis], side, count)
        });
        let start = ends[0][0].max(ends[1][0]);
        let end = ends[0][1].min(ends[1][1]);
        if start >= end {
            return 0;
        }
        let whole = |v: u64| usize::try_from(v >> 32).unwrap_or(usize::MAX);
        let place = |i: i64| [0, 1].map(|axis| (first[axis] + i * step[axis]).cast_unsigned());
        let ([mut x, mut y], last) = (place(start), place(end - 1));
        if whole(x) == whole(last[0]) && step[1] == 1 << 32 {
            let column = whole(y) * w + whole(x)..=whole(last[1]) * w + whole(x);
            row.extend(self.pixels[column].iter().step_by(w));
        } else {
            // In registers: the compiler cannot tell the written bytes from an array.
            let (pixels, [across, down]) = (self.pixels, step);
            row.extend((start..end).map(move |_| {
                let value = pixels[whole(y) * w + whole(x)];
                x = x.wrapping_add_signed(across);
                y = y.wrapping_add_signed(down);
                value
            }));
        }
        usize::try_from(start).unwrap_or(0)
    }
}

/// From where to where the first `count` of the places `from`, `from + step`, … lie in
/// `0..side`.
fn inside(from: i64, step: i64, side: i64, count: i64) -> [i64; 2] {
    if step == 0 {
        return [0, if (0..side).contains(&from) { count } else { 0 }];
    }
    let from = if step < 0 { side - 1 - from } else { from };
    let step = step.abs();
    [-from, side - from].map(|end| (end + step - 1).div_euclid(step).clamp(0, count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::numeric::f32_isize;

    #[test]
    fn lines_hold_every_pixel_near_them() {
        for size in [[1, 1], [2, 3], [40, 41], [101, 57]] {
            let [w, h] = size;
            let gray: Vec<u8> = (0..w * h).map(|i| u8::try_from(i % 251).unwrap()).collect();
            // At 45 degrees many places lie halfway between two pixels.
            for degrees in [0., 90., 44.7, -44.7] {
                let lines = Lines::new(&gray, size, degrees);
                let mut row = Vec::new();
                for y in 0..lines.height {
                    let start = lines.sample(y, &mut row);
                    let expected: Vec<_> = (0..lines.width)
                        .filter_map(|x| {
                            let [px, py] = lines
                                .to_image(usize_f32(x), usize_f32(y))
                                .map(|v| f32_isize((v + 0.5).floor()));
                            let [px, py] = [usize::try_from(px).ok()?, usize::try_from(py).ok()?];
                            (px < w && py < h).then(|| (x, gray[py * w + px]))
                        })
                        .collect();
                    let found: Vec<_> = (start..).zip(row.iter().copied()).collect();
                    assert_eq!(found, expected, "{size:?} {degrees} {y}");
                }
            }
        }
    }
}
