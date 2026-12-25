//! Light evened out: every gray level as a share of the light of the paper around it, so that
//! the bars on both sides of the edge of a shadow or a reflection are alike.
use super::bands::{Frame, point};
use crate::multiformat::numeric::{f32_u8, f32_usize, usize_f32};
use std::array::from_fn;

/// Pixels a side of the cells for which the paper is measured.
pub(super) const CELL: usize = 4;
/// Cells to every side in which some paper shows between and beside the bars.
const REACH: usize = 5;
/// The gray level that paper gets, and the darkest that is taken for paper.
const PAPER: f32 = 240.;
const DARKEST: f32 = 8.;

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
                for (cell, light) in cells.iter_mut().zip(row.chunks(CELL / 2)) {
                    *cell = light.iter().fold(*cell, |a, &b| a.max(b));
                }
            }
        }
        // Dark things smaller than the reach vanish, and larger ones stay as they are.
        let paper = spread(&spread(&paper, width, u8::max), width, u8::min);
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
        /// The most light, as a share of the least, that is even.
        const EVEN: f32 = 1.3;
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
        most > EVEN * least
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

/// What `pick` takes of the cells within the reach of each cell.
fn spread(cells: &[u8], width: usize, pick: impl Fn(u8, u8) -> u8) -> Vec<u8> {
    let height = cells.len() / width;
    let mut wide = cells.to_vec();
    for (out, line) in wide.chunks_exact_mut(width).zip(cells.chunks_exact(width)) {
        for k in 1..=REACH.min(width - 1) {
            for (out, &light) in out.iter_mut().zip(&line[k..]) {
                *out = pick(*out, light);
            }
            for (out, &light) in out[k..].iter_mut().zip(line) {
                *out = pick(*out, light);
            }
        }
    }
    let mut out = wide.clone();
    for (y, out) in out.chunks_exact_mut(width).enumerate() {
        for near in y.saturating_sub(REACH)..(y + REACH + 1).min(height) {
            for (out, &light) in out.iter_mut().zip(&wide[near * width..]) {
                *out = pick(*out, light);
            }
        }
    }
    out
}
