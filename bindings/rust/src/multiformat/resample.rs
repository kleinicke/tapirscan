//! Grayscale crop resampling for the enlarged and reduced matrix retries.
//!
//! - [`enlarge`]: separable cubic with precomputed taps, a horizontal f32 pass over the
//!   touched rows, then a vertical pass. Bilinear enlargement blurs away modules little
//!   wider than a pixel.
//! - [`sampled_average`]: integer area average from at most four evenly spaced
//!   samples per axis (Data Matrix large-box retry).
use crate::multiformat::numeric;

/// How far the cubic weights undershoot: 0.5 is Catmull-Rom. 1 restores more of the
/// contrast that a camera takes from modules little wider than a pixel.
const SHARPNESS: f32 = 1.;

/// The cubic weights of the four samples around a place, `t` past the second of them.
pub(crate) fn cubic_weights(t: f32) -> [f32; 4] {
    let (a, t2, t3) = (SHARPNESS, t * t, t * t * t);
    [
        a * (2. * t2 - t3 - t),
        (2. - a) * t3 - (3. - a) * t2 + 1.,
        (a - 2.) * t3 + (3. - 2. * a) * t2 + a * t,
        a * (t3 - t2),
    ]
}

/// Area average of the crop `[x0, y0, x1, y1)` at the given output size, from
/// at most four evenly spaced samples per axis and output pixel.
pub(crate) fn sampled_average(
    gray: &[u8],
    stride: usize,
    [x0, y0, x1, y1]: [usize; 4],
    (out_w, out_h): (usize, usize),
) -> Vec<u8> {
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut out = vec![0_u8; out_w * out_h];
    for y in 0..out_h {
        let (ya, yb) = (
            y * ch / out_h,
            ((y + 1) * ch / out_h).max(y * ch / out_h + 1).min(ch),
        );
        for x in 0..out_w {
            let (xa, xb) = (
                x * cw / out_w,
                ((x + 1) * cw / out_w).max(x * cw / out_w + 1).min(cw),
            );
            // At most four evenly spaced samples per axis keep the pass cheap.
            let (ys, xs) = ((yb - ya).min(4), (xb - xa).min(4));
            let mut sum = 0_u32;
            for j in 0..ys {
                let row = y0 + ya + (2 * j + 1) * (yb - ya) / (2 * ys);
                for i in 0..xs {
                    let column = x0 + xa + (2 * i + 1) * (xb - xa) / (2 * xs);
                    sum += u32::from(gray[row * stride + column]);
                }
            }
            let count = u32::try_from(ys * xs).unwrap_or(1);
            out[y * out_w + x] = u8::try_from((sum + count / 2) / count).unwrap_or(255);
        }
    }
    out
}

/// Cubic taps (source indices, weights) for one output coordinate.
fn cubic_taps(out: usize, origin: usize, factor: usize, limit: usize) -> ([usize; 4], [f32; 4]) {
    let position = (numeric::usize_f32(out) + 0.5) / numeric::usize_f32(factor) - 0.5
        + numeric::usize_f32(origin);
    let floor = position.floor();
    let t = position - floor;
    let base = numeric::f32_isize(floor);
    let last = numeric::usize_f32(limit - 1);
    let index =
        |offset: isize| numeric::f32_usize(numeric::isize_f32(base + offset).clamp(0., last));
    ([index(-1), index(0), index(1), index(2)], cubic_weights(t))
}

/// The window `[x0, x0 + width) x [y0, y0 + height)` of a `stride` x `rows`
/// image, enlarged `factor` times with [`cubic_weights`].
pub(crate) fn enlarge(
    gray: &[u8],
    stride: usize,
    rows: usize,
    window: [usize; 4],
    factor: usize,
) -> (Vec<u8>, usize, usize) {
    let [x0, y0, width, height] = window;
    let (out_width, out_height) = (width * factor, height * factor);
    let columns: Vec<_> = (0..out_width)
        .map(|x| cubic_taps(x, x0, factor, stride))
        .collect();
    let lines: Vec<_> = (0..out_height)
        .map(|y| cubic_taps(y, y0, factor, rows))
        .collect();
    // Horizontal pass for the source rows the vertical taps touch.
    let first = lines.iter().map(|l| l.0[0]).min().unwrap_or(0);
    let last = lines.iter().map(|l| l.0[3]).max().unwrap_or(0);
    let mut wide = vec![0_f32; (last + 1 - first) * out_width];
    for (row, target) in wide.chunks_exact_mut(out_width).enumerate() {
        let source = &gray[(first + row) * stride..(first + row + 1) * stride];
        for (value, (index, weight)) in target.iter_mut().zip(&columns) {
            *value = (0..4)
                .map(|k| f32::from(source[index[k]]) * weight[k])
                .sum();
        }
    }
    let mut output = vec![0_u8; out_width * out_height];
    for (target, (index, weight)) in output.chunks_exact_mut(out_width).zip(&lines) {
        for (x, value) in target.iter_mut().enumerate() {
            let sum: f32 = (0..4)
                .map(|k| wide[(index[k] - first) * out_width + x] * weight[k])
                .sum();
            *value = numeric::f32_u8(sum.round().clamp(0., 255.));
        }
    }
    (output, out_width, out_height)
}
