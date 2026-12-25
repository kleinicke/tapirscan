//! Light evened out: every gray level as a share of the light of the paper around it, so that
//! the bars on both sides of the edge of a shadow or a reflection are alike.
use super::bands::{Frame, point};
use crate::multiformat::numeric::{f32_u8, f32_usize, usize_f32};
use crate::multiformat::paper::{DARKEST, UNEVEN};
use std::array::from_fn;

/// Pixels a side of the cells for which the paper is measured.
pub(super) const CELL: usize = 4;
/// Cells to every side in which some paper shows between and beside the bars.
const REACH: usize = 5;
/// The gray level that paper gets. It is lighter than that of a row, since fewer symbols in the
/// dark read with coarser steps between the gray levels of their bars.
const PAPER: f32 = 240.;

/// How much lighter each cell of a frame would be on paper in even light.
pub(super) struct Gains {
    cells: Vec<f32>,
    width: usize,
}

impl Gains {
    /// From the copy of the frame of half its size.
    pub(super) fn new(half: &Frame<'_>) -> Self {
        let [width, height] = [half.width, half.height].map(|side| side.div_ceil(CELL / 2));
        // The lightest place of each cell.
        let mut paper = vec![0_u8; width * height];
        let rows = half.light.chunks(CELL / 2 * half.width);
        for (cells, rows) in paper.chunks_exact_mut(width).zip(rows) {
            for row in rows.chunks_exact(half.width) {
                let (pairs, last) = row.as_chunks::<{ CELL / 2 }>();
                for (cell, &[a, b]) in cells.iter_mut().zip(pairs) {
                    *cell = (*cell).max(a.max(b));
                }
                if let (&[light], Some(cell)) = (last, cells.last_mut()) {
                    *cell = (*cell).max(light);
                }
            }
        }
        // Dark things smaller than the reach vanish, and larger ones stay as they are.
        let paper = spread(&paper, width, 0, u8::max);
        let paper = spread(&paper, width, u8::MAX, u8::min);
        let gain = |&paper: &u8| PAPER / f32::from(paper).max(DARKEST);
        Self {
            cells: paper.iter().map(gain).collect(),
            width,
        }
    }

    /// Whether the light is uneven along a line of some length and on both sides of what lies
    /// so high around it.
    pub(super) fn differ(
        &self,
        (centre, axis): ([f32; 2], [f32; 2]),
        [length, height]: [f32; 2],
    ) -> bool {
        const PLACES: usize = 12;
        let rows = self.cells.len() / self.width;
        let cell = |p: f32, count: usize| f32_usize(p.max(0.) / usize_f32(CELL)).min(count - 1);
        let (mut least, mut most) = (f32::INFINITY, 0_f32);
        for i in 0..=PLACES {
            let u = (usize_f32(i) / usize_f32(PLACES) - 0.5) * length;
            for v in [-1.2, 0., 1.2] {
                let [x, y] = point(centre, axis, u, v * height);
                let gain = self.cells[cell(y, rows) * self.width + cell(x, self.width)];
                (least, most) = (least.min(gain), most.max(gain));
            }
        }
        most > UNEVEN * least
    }

    /// The part of a frame in a box, as if its paper were lit evenly. The box starts at a cell.
    pub(super) fn level(
        &self,
        frame: &Frame<'_>,
        [left, top, right, bottom]: [usize; 4],
    ) -> Frame<'static> {
        let last = self.cells.len() / self.width - 1;
        let row = |y: usize| &self.cells[y.min(last) * self.width..][..self.width];
        let columns = left / CELL..right.div_ceil(CELL);
        // The cells of the box and one more on either side.
        let near: Vec<usize> = (columns.start..columns.end + 2)
            .map(|x| x.saturating_sub(1).min(self.width - 1))
            .collect();
        let mut light = Vec::with_capacity((right - left) * (bottom - top));
        let mut own = vec![0.; near.len()];
        let mut gains = vec![[0.; CELL]; near.len() - 2];
        for y in top..bottom {
            // Between the middles of the cells.
            let share = |k: usize| (usize_f32(k % CELL) + 0.5) / usize_f32(CELL);
            let below = y + CELL / 2;
            let rows = [(below / CELL).saturating_sub(1), below / CELL].map(row);
            for (own, &x) in own.iter_mut().zip(&near) {
                *own = rows[0][x] + (rows[1][x] - rows[0][x]) * share(below);
            }
            for (gains, own) in gains.iter_mut().zip(own.windows(3)) {
                *gains = from_fn(|k| {
                    let k = k + CELL / 2;
                    let [a, b] = [own[k / CELL], own[k / CELL + 1]];
                    a + (b - a) * share(k)
                });
            }
            let line = &frame.light[y * frame.width..][left..right];
            let lit = |(&light, gain): (&u8, &f32)| f32_u8((f32::from(light) * gain).min(255.));
            light.extend(line.iter().zip(gains.as_flattened()).map(lit));
        }
        Frame {
            light: light.into(),
            width: right - left,
            height: bottom - top,
        }
    }
}

/// What `pick` takes of the cells within the reach of each cell, and of `none` beyond the edges.
fn spread(cells: &[u8], width: usize, none: u8, pick: impl Fn(u8, u8) -> u8) -> Vec<u8> {
    /// Together twice the reach.
    const STEPS: [usize; 4] = [1, 2, 4, 3];
    let row = width + 2 * REACH;
    let mut wide = vec![none; row * (cells.len() / width + 2 * REACH)];
    let lines = wide.chunks_exact_mut(row).skip(REACH);
    for (out, line) in lines.zip(cells.chunks_exact(width)) {
        out[REACH..][..width].copy_from_slice(line);
    }
    // From each cell on, twice as many to the right and then down with every step.
    for step in STEPS.into_iter().chain(STEPS.map(|step| step * row)) {
        let pairs = wide.iter().zip(&wide[step..]);
        wide = pairs.map(|(&a, &b)| pick(a, b)).collect();
    }
    let lines = wide.chunks(row).map(|line| &line[..width]);
    lines.collect::<Vec<_>>().concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_spread_as_far_as_the_reach() {
        let [width, height] = [23, 17];
        let cell = |i: usize| u8::try_from(i * i % 251).unwrap();
        let cells: Vec<u8> = (0..width * height).map(cell).collect();
        let near = |i: usize| {
            let (x, y) = (i % width, i / width);
            let columns = x.saturating_sub(REACH)..(x + REACH + 1).min(width);
            let rows = y.saturating_sub(REACH)..(y + REACH + 1).min(height);
            rows.flat_map(move |y| columns.clone().map(move |x| cell(y * width + x)))
        };
        let expected = |pick: fn(u8, u8) -> u8| -> Vec<u8> {
            let picked = |i: usize| near(i).reduce(pick).unwrap();
            (0..cells.len()).map(picked).collect()
        };
        assert_eq!(spread(&cells, width, 0, u8::max), expected(u8::max));
        assert_eq!(spread(&cells, width, u8::MAX, u8::min), expected(u8::min));
    }
}
