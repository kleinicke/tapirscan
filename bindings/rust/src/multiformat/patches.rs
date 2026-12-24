//! The connected patches of set pixels, labelled run by run, and the moments of four-connected
//! ones.
use crate::multiformat::numeric::{f64_f32, u64_f64, usize_f32, usize_u32};

/// What is added up over the pixels of a patch.
pub(crate) trait Sum: Copy {
    /// That of the pixels `left..right` of the row `y`.
    fn run(y: u32, left: u32, right: u32) -> Self;
    /// Adds that of other pixels, none of them above the first row.
    fn add(&mut self, other: &Self);
}

/// The pixels `left..right` of the row `y` and a label of their patch.
#[derive(Clone, Copy, Default)]
pub(crate) struct Run {
    pub(crate) y: u32,
    pub(crate) left: u32,
    pub(crate) right: u32,
    pub(crate) label: u32,
}

/// The patches of an image whose rows are added one by one. With a `REACH` of 1, diagonal
/// neighbours belong to the same patch, with 0 to two.
pub(crate) struct Labeller<S, const REACH: u32> {
    runs: Vec<Run>,
    /// Where the runs of the last row begin.
    last: usize,
    /// An earlier label of the same patch, itself for the first one, and the sum of each label.
    labels: Vec<(u32, S)>,
}

impl<S: Sum, const REACH: u32> Labeller<S, REACH> {
    /// Room for so many `runs`, so that they are seldom moved.
    pub(crate) fn with_room(runs: usize) -> Self {
        Self {
            runs: Vec::with_capacity(runs),
            last: 0,
            labels: Vec::with_capacity(runs / 4),
        }
    }

    /// Adds the row `y`, which changes color at `offsets`, those of
    /// [`crate::multiformat::transition_offsets_into`]; `first_set` tells whether its first
    /// pixel is set.
    pub(crate) fn row(&mut self, y: usize, offsets: &[usize], first_set: bool) {
        let Self { runs, last, labels } = self;
        let row = offsets[usize::from(!first_set)..].as_chunks::<2>().0;
        let (y, start) = (usize_u32(y), runs.len());
        runs.resize(start + row.len(), Run::default());
        let (above, here) = runs.split_at_mut(start);
        let mut above = &above[std::mem::replace(last, start)..];
        for (run, ends) in here.iter_mut().zip(row) {
            let [left, right] = ends.map(usize_u32);
            let sum = S::run(y, left, right);
            while let [first, rest @ ..] = above
                && first.right + REACH <= left
            {
                above = rest;
            }
            let mut label = usize_u32(labels.len());
            if let [first, ..] = above
                && first.left < right + REACH
            {
                label = first.label;
                labels[label as usize].1.add(&sum);
            } else {
                labels.push((label, sum));
            }
            // Of the runs that touch this one, only the last can touch the next one.
            while let [_, rest @ ..] = above
                && let [next, ..] = rest
                && next.left < right + REACH
            {
                if next.label != label {
                    let [a, b] = [label, next.label].map(|label| first_label(labels, label));
                    labels[a.max(b) as usize].0 = a.min(b);
                }
                above = rest;
            }
            *run = Run {
                y,
                left,
                right,
                label,
            };
        }
    }

    /// The runs, row by row, and for the first label of each patch, those in the order of their
    /// first pixels, itself and the sum of the patch, for others an earlier label of the patch.
    pub(crate) fn finish(self) -> (Vec<Run>, Vec<(u32, S)>) {
        let Self {
            runs, mut labels, ..
        } = self;
        for label in (0..labels.len()).rev() {
            let (earlier, sum) = labels[label];
            if earlier as usize != label {
                labels[earlier as usize].1.add(&sum);
            }
        }
        (runs, labels)
    }
}

/// The first label of the patch of `label` so far.
fn first_label<S>(labels: &mut [(u32, S)], mut label: u32) -> u32 {
    while labels[label as usize].0 != label {
        let earlier = labels[labels[label as usize].0 as usize].0;
        labels[label as usize].0 = earlier;
        label = earlier;
    }
    label
}

/// The moments of a patch.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Patch {
    /// Its pixels.
    pub(crate) pixels: u32,
    /// Sums over the pixels of x and y and of x², y² and xy.
    sums: [u64; 2],
    squares: [u64; 3],
    /// Its first and last columns and rows.
    min: [u32; 2],
    max: [u32; 2],
}

impl Sum for Patch {
    fn run(y: u32, start: u32, end: u32) -> Self {
        let [n, row, first] = [end - start, y, start].map(u64::from);
        let across = n * first + n * (n - 1) / 2;
        // Sum of (first + i)² for i below n.
        let squares = n * first * first + first * n * (n - 1) + (n - 1) * n * (2 * n - 1) / 6;
        Self {
            pixels: end - start,
            sums: [across, n * row],
            squares: [squares, n * row * row, across * row],
            min: [start, y],
            max: [end - 1, y],
        }
    }

    fn add(&mut self, other: &Self) {
        self.pixels += other.pixels;
        for (sum, more) in self.sums.iter_mut().zip(other.sums) {
            *sum += more;
        }
        for (sum, more) in self.squares.iter_mut().zip(other.squares) {
            *sum += more;
        }
        for axis in 0..2 {
            self.min[axis] = self.min[axis].min(other.min[axis]);
            self.max[axis] = self.max[axis].max(other.max[axis]);
        }
    }
}

impl Patch {
    /// Columns and rows from its first to its last pixel.
    pub(crate) fn extent(&self) -> [u32; 2] {
        [0, 1].map(|axis| self.max[axis] - self.min[axis] + 1)
    }

    pub(crate) fn area(&self) -> f32 {
        usize_f32(self.pixels as usize)
    }

    /// The mean place of its pixels.
    pub(crate) fn center(&self) -> [f32; 2] {
        self.sums
            .map(|sum| f64_f32(u64_f64(sum) / f64::from(self.pixels) + 0.5))
    }

    /// The second moments xx, yy and xy around the center.
    pub(crate) fn spread(&self) -> [f32; 3] {
        let mean = |sum: u64| u64_f64(sum) / f64::from(self.pixels);
        let [x, y] = self.sums.map(mean);
        let [xx, yy, xy] = self.squares.map(mean);
        // A pixel is an area, not a point.
        let pixel = 1. / 12.;
        [xx - x * x + pixel, yy - y * y + pixel, xy - x * y].map(f64_f32)
    }
}

/// The four-connected patches of the set pixels of `height` rows. `row` puts the places where a
/// row changes color into a list, as [`crate::multiformat::transition_offsets_into`] does, and
/// tells whether its first pixel is set.
pub(crate) fn patches(
    height: usize,
    mut row: impl FnMut(usize, &mut Vec<usize>) -> bool,
) -> Vec<Patch> {
    let mut labeller = Labeller::<_, 0>::with_room(0);
    let mut offsets = Vec::new();
    for y in 0..height {
        let first_set = row(y, &mut offsets);
        labeller.row(y, &offsets, first_set);
    }
    let (_, labels) = labeller.finish();
    let first = |(label, (earlier, patch))| (label == earlier).then_some(patch);
    (0..).zip(labels).filter_map(first).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::transition_offsets_into;

    #[test]
    fn patches_have_the_moments_of_their_pixels() {
        const ROWS: [&str; 5] = ["1100001", "0100011", "0111100", "0000100", "1000100"];
        let bits: Vec<bool> = ROWS
            .iter()
            .flat_map(|row| row.bytes().map(|b| b == b'1'))
            .collect();
        let row = |y: usize, offsets: &mut Vec<usize>| {
            transition_offsets_into(&bits[7 * y..][..7], offsets);
            bits[7 * y]
        };
        let found = patches(5, row);
        // The two on the right touch at a corner only.
        assert_eq!(
            found.iter().map(|p| p.pixels).collect::<Vec<_>>(),
            [9, 3, 1]
        );
        assert_eq!(found[0].extent(), [5, 5]);
        assert_eq!(found[1].center(), [6. + 1. / 6., 1. + 1. / 6.]);
        let [xx, yy, xy] = found[1].spread();
        for (seen, expected) in [
            (xx, 2. / 9. + 1. / 12.),
            (yy, 2. / 9. + 1. / 12.),
            (xy, -1. / 9.),
        ] {
            assert!((seen - expected).abs() < 1e-5, "{seen} {expected}");
        }
    }
}
