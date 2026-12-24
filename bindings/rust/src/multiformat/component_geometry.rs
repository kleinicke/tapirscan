//! Bounded connected-component geometry shared by matrix finder detectors.
use crate::multiformat::dm_detect;
use crate::multiformat::numeric::usize_f32;

type Quad = [[f32; 2]; 4];
/// The four-connected components of a window `[left, top, right, bottom]` of a threshold
/// image, each traced once however many places in it are looked up.
pub(crate) struct Components<'a> {
    bits: &'a [bool],
    width: usize,
    window: [usize; 4],
    /// Components with more pixels are not traced to their end.
    most: f32,
    /// The number of the component traced at each pixel of the window, from 1.
    labels: Vec<u8>,
    /// The number of pixels and the first and last one per row of each component that lies
    /// inside the window.
    traced: Vec<Option<(usize, Vec<[usize; 2]>)>>,
}

impl<'a> Components<'a> {
    pub(crate) fn new(bits: &'a [bool], width: usize, window: [usize; 4], most: f32) -> Self {
        let [left, top, right, bottom] = window;
        Self {
            bits,
            width,
            window,
            most,
            labels: vec![0; (right - left) * (bottom - top)],
            traced: Vec::new(),
        }
    }

    /// The number and the pixels of the component at `[x, y]`, unless it reaches the border
    /// of the window or is too large.
    pub(crate) fn at(&mut self, [x, y]: [usize; 2]) -> Option<(u8, usize)> {
        let [left, top, right, bottom] = self.window;
        if x <= left || y <= top || x + 1 >= right || y + 1 >= bottom {
            return None;
        }
        let mut label = self.labels[(y - top) * (right - left) + x - left];
        if label == 0 {
            label = u8::try_from(self.traced.len() + 1).ok()?;
            let traced = self.trace([x, y], label);
            self.traced.push(traced);
        }
        let (count, _) = self.traced[usize::from(label) - 1].as_ref()?;
        Some((label, *count))
    }

    /// The convex hull of the component `number` that [`Self::at`] returned.
    pub(crate) fn hull(&self, number: u8) -> Vec<[f32; 2]> {
        let traced = self.traced[usize::from(number) - 1].as_ref();
        // Row endpoints preserve the convex hull of the complete pixel squares.
        let mut boundary = Vec::new();
        for (y, &[a, b]) in traced.map_or(&[][..], |(_, rows)| rows).iter().enumerate() {
            if a > b {
                continue;
            }
            let y = usize_f32(y + self.window[1]);
            boundary.extend([
                [usize_f32(a), y],
                [usize_f32(b) + 1., y],
                [usize_f32(b) + 1., y + 1.],
                [usize_f32(a), y + 1.],
            ]);
        }
        dm_detect::hull(boundary)
    }

    fn trace(&mut self, [x, y]: [usize; 2], label: u8) -> Option<(usize, Vec<[usize; 2]>)> {
        let (bits, width, labels) = (self.bits, self.width, &mut self.labels);
        let [left, top, right, bottom] = self.window;
        let span = right - left;
        let color = bits[y * width + x];
        let mut stack = vec![(x, y)];
        let mut rows = vec![[right, left]; bottom - top];
        let mut count = 0;
        while let Some((x, y)) = stack.pop() {
            let row = (y - top) * span;
            match labels[row + x - left] {
                0 => {}
                other if other == label => continue,
                // The rest of a component whose tracing ended early.
                _ => return None,
            }
            if x <= left || y <= top || x + 1 >= right || y + 1 >= bottom {
                return None;
            }
            // Runs are labelled whole.
            let mut a = x;
            let mut b = x + 1;
            while a > left && bits[y * width + a - 1] == color {
                a -= 1;
            }
            while b < right && bits[y * width + b] == color {
                b += 1;
            }
            if a == left || b == right {
                return None;
            }
            labels[row + a - left..row + b - left].fill(label);
            count += b - a;
            if usize_f32(count) > self.most {
                return None;
            }
            let [first, last] = rows[y - top];
            rows[y - top] = [first.min(a), last.max(b - 1)];
            // Four-connected component: adjacent rows overlap this span exactly.
            for yy in [y - 1, y + 1] {
                let row = (yy - top) * span;
                let open =
                    |x: usize| bits[yy * width + x] == color && labels[row + x - left] != label;
                let mut xx = a;
                while xx < b {
                    if open(xx) {
                        stack.push((xx, yy));
                        xx += 1;
                        while xx < b && open(xx) {
                            xx += 1;
                        }
                    } else {
                        xx += 1;
                    }
                }
            }
        }
        Some((count, rows))
    }
}

/// The quadrilateral of the component at `seed`, if it lies inside `window` and the number
/// of its pixels in `count_range`.
pub(crate) fn quad(
    bits: &[bool],
    width: usize,
    seed: [usize; 2],
    window: [usize; 4],
    [least, most]: [f32; 2],
) -> Option<Quad> {
    let mut components = Components::new(bits, width, window, most);
    let (number, count) = components.at(seed)?;
    if usize_f32(count) < least {
        return None;
    }
    dm_detect::quad(components.hull(number))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn span_trace_matches_pixel_flood_with_holes_and_size_limits() {
        let w = 31;
        let mut state = 71829_u32;
        for density in [25, 45, 65, 85] {
            for _ in 0..30 {
                let mut bits = vec![false; w * w];
                for y in 1..w - 1 {
                    for x in 1..w - 1 {
                        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        bits[y * w + x] = state % 100 < density;
                    }
                }
                bits[15 * w + 15] = true;
                let mut seen = vec![false; bits.len()];
                let mut stack = vec![(15, 15)];
                let mut pixels = Vec::new();
                while let Some((x, y)) = stack.pop() {
                    if seen[y * w + x] || !bits[y * w + x] {
                        continue;
                    }
                    seen[y * w + x] = true;
                    pixels.push((x, y));
                    stack.extend([(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]);
                }
                let boundary = pixels
                    .iter()
                    .flat_map(|&(x, y)| {
                        let (x, y) = (usize_f32(x), usize_f32(y));
                        [[x, y], [x + 1., y], [x + 1., y + 1.], [x, y + 1.]]
                    })
                    .collect();
                let hull = dm_detect::hull(boundary);
                for most in [2000., 200., 30.] {
                    let mut components = Components::new(&bits, w, [0, 0, w, w], most);
                    let inside = usize_f32(pixels.len()) <= most;
                    let expected = inside.then_some((1, pixels.len()));
                    // Every other pixel of the component finds the first trace again, also
                    // the part that a component too large was not traced to.
                    for &(x, y) in &pixels {
                        let found = components.at([x, y]);
                        assert_eq!(found.is_some(), inside);
                        assert!(found.is_none() || found == expected);
                    }
                    assert!(!inside || components.hull(1) == hull);
                }
            }
        }
    }
}
