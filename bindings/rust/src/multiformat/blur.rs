//! Numeric helpers of the readers that fit drawn, blurred bars to gray levels.
use crate::multiformat::numeric::{f32_usize, usize_f32};
use std::array::from_fn;
use std::sync::OnceLock;

/// Sum of the products of `a` and `b`, added in eight lanes, which vectorizes.
#[inline]
pub(crate) fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut lanes = [0.; 8];
    let ((a_chunks, a_tail), (b_chunks, b_tail)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    for (x, y) in a_chunks.iter().zip(b_chunks) {
        for (lane, (x, y)) in lanes.iter_mut().zip(x.iter().zip(y)) {
            *lane += x * y;
        }
    }
    let tail: f32 = a_tail.iter().zip(b_tail).map(|(x, y)| x * y).sum();
    lanes.iter().sum::<f32>() + tail
}

/// Moves `values` around their mean and gives their length.
pub(crate) fn center(values: &mut [f32]) -> f32 {
    let mean = values.iter().sum::<f32>() / usize_f32(values.len());
    for value in &mut *values {
        *value -= mean;
    }
    dot(values, values).sqrt()
}

/// Value of `row` at position `x`, or at its end nearest to `x`.
pub(crate) fn interpolate(row: &[f32], x: f32) -> f32 {
    let last = row.len() - 1;
    let x = x.clamp(0., usize_f32(last));
    let i = f32_usize(x).min(last - 1);
    let t = x - usize_f32(i);
    row[i] * (1. - t) + row[i + 1] * t
}

/// Add to `out` what [`interpolate`] gives at `n` places, for a few of them at a time.
pub(crate) fn sample(row: &[f32], n: usize, place: impl Fn(usize) -> f32, out: &mut Vec<f32>) {
    const LANES: usize = 8;
    let last = row.len() - 1;
    let end = usize_f32(last);
    let to = out.len() + n;
    for block in 0..n.div_ceil(LANES) {
        let places: [f32; LANES] = from_fn(|k| place(block * LANES + k).clamp(0., end));
        let cells = places.map(|x| f32_usize(x).min(last - 1));
        let pairs = cells.map(|i| [row[i], row[i + 1]]);
        let values: [f32; LANES] = from_fn(|k| {
            let t = places[k] - usize_f32(cells[k]);
            pairs[k][0] * (1. - t) + pairs[k][1] * t
        });
        out.extend(values);
    }
    out.truncate(to);
}

/// The standard normal distribution function, interpolated in a table.
pub(crate) fn phi(z: f32) -> f32 {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        (0..=640_usize)
            .map(|i| normal_cdf(usize_f32(i) / 64. - 5.))
            .collect()
    });
    if z <= -5. {
        return 0.;
    }
    if z >= 5. {
        return 1.;
    }
    let at = (z + 5.) * 64.;
    let i = f32_usize(at).min(639);
    let t = at - usize_f32(i);
    table[i] * (1. - t) + table[i + 1] * t
}

/// The standard normal distribution function by Simpson's rule.
fn normal_cdf(x: f32) -> f32 {
    let step = x / 16.;
    let inner: f32 = (1_u8..16)
        .map(|i| bell(step * f32::from(i)) * if i % 2 == 0 { 2. } else { 4. })
        .sum();
    0.5 + (bell(0.) + inner + bell(x)) * step / 3.
}

/// Density of the normal distribution.
pub(crate) fn bell(z: f32) -> f32 {
    (-z * z / 2.).exp() * 0.398_942_3
}

/// Normal equations of a least-squares fit, of which the lower half is kept.
#[derive(Clone)]
pub(crate) struct System<const N: usize> {
    pub(crate) matrix: [[f32; N]; N],
    pub(crate) right: [f32; N],
}

impl<const N: usize> System<N> {
    pub(crate) const EMPTY: Self = Self {
        matrix: [[0.; N]; N],
        right: [0.; N],
    };

    #[inline]
    pub(crate) fn add(&mut self, row: &[f32; N], rest: f32) {
        for (x, factor) in row.iter().enumerate() {
            self.right[x] += factor * rest;
            for (sum, other) in self.matrix[x][..=x].iter_mut().zip(row) {
                *sum += factor * other;
            }
        }
    }
    /// The solution (Cholesky decomposition), drawn towards zero where the rows say little:
    /// by the share `damping` of the diagonal and by `least`.
    pub(crate) fn solve(self, damping: f32, least: f32) -> Option<[f32; N]> {
        let (mut a, mut b) = (self.matrix, self.right);
        for x in 0..N {
            a[x][x] = a[x][x] * (1. + damping) + least;
            for y in 0..=x {
                let sum = a[x][y] - dot(&a[x][..y], &a[y][..y]);
                a[x][y] = if x > y {
                    sum / a[y][y]
                } else if sum > 0. {
                    sum.sqrt()
                } else {
                    return None;
                };
            }
            b[x] = (b[x] - dot(&a[x][..x], &b[..x])) / a[x][x];
        }
        for x in (0..N).rev() {
            let known: f32 = (x + 1..N).map(|k| a[k][x] * b[k]).sum();
            b[x] = (b[x] - known) / a[x][x];
        }
        Some(b)
    }
}
