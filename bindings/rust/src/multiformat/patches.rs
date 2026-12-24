//! The four-connected patches of set pixels and their moments.
//!
//! Diagonal neighbours belong to two patches: dots and finder patterns often touch the next
//! module at a corner.
use crate::multiformat::numeric::{f64_f32, u64_f64, usize_f32, usize_u32};

/// One patch.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Patch {
    /// The patch that it is part of, itself if of none.
    parent: u32,
    /// Its pixels.
    pub(crate) pixels: u32,
    /// Sums over the pixels of x and y and of x², y² and xy.
    sums: [u64; 2],
    squares: [u64; 3],
    /// Its first and last columns and rows.
    min: [u32; 2],
    max: [u32; 2],
}

impl Patch {
    /// The pixels `start..end` of the row `y`.
    fn run(parent: u32, y: u32, start: u32, end: u32) -> Self {
        let [n, row, first] = [end - start, y, start].map(u64::from);
        let across = n * first + n * (n - 1) / 2;
        // Sum of (first + i)² for i below n.
        let squares = n * first * first + first * n * (n - 1) + (n - 1) * n * (2 * n - 1) / 6;
        Self {
            parent,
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

fn root(patches: &mut [Patch], mut at: u32) -> u32 {
    while patches[at as usize].parent != at {
        let above = patches[at as usize].parent;
        patches[at as usize].parent = patches[above as usize].parent;
        at = above;
    }
    at
}

/// Joins two patches and returns the one that holds both.
fn join(patches: &mut [Patch], a: u32, b: u32) -> u32 {
    let (a, b) = (root(patches, a), root(patches, b));
    let (keep, gone) = (a.min(b), a.max(b));
    if keep != gone {
        let other = patches[gone as usize];
        patches[keep as usize].add(&other);
        patches[gone as usize].parent = keep;
    }
    keep
}

/// The patches of the set pixels of `height` rows. `row` puts the places where a row changes
/// color into a list, as [`crate::multiformat::transition_offsets_into`] does, and tells
/// whether its first pixel is set.
pub(crate) fn patches(
    height: usize,
    mut row: impl FnMut(usize, &mut Vec<usize>) -> bool,
) -> Vec<Patch> {
    let mut patches: Vec<Patch> = Vec::new();
    // Start, end and patch of the runs of the row above and of this one.
    let (mut above, mut here): (Vec<[u32; 3]>, Vec<[u32; 3]>) = Default::default();
    let mut offsets = Vec::new();
    for y in 0..height {
        let first_set = row(y, &mut offsets);
        here.clear();
        let mut next = 0;
        for ends in offsets[usize::from(!first_set)..].as_chunks::<2>().0 {
            let [start, end] = ends.map(usize_u32);
            while next < above.len() && above[next][1] <= start {
                next += 1;
            }
            let mut touched = above[next..].iter().take_while(|run| run[0] < end);
            let run = |parent| Patch::run(parent, usize_u32(y), start, end);
            let patch = if let Some(&[_, _, first]) = touched.next() {
                let first = root(&mut patches, first);
                patches[first as usize].add(&run(first));
                touched.fold(first, |patch, run| join(&mut patches, patch, run[2]))
            } else {
                let new = usize_u32(patches.len());
                patches.push(run(new));
                new
            };
            here.push([start, end, patch]);
        }
        std::mem::swap(&mut above, &mut here);
    }
    let mut at = 0..;
    patches.retain(|patch| at.next() == Some(patch.parent));
    patches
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
