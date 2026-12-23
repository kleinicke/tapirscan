//! Measurements of one place joined to their mean.
use crate::multiformat::numeric::{f32_usize, usize_f32};

/// Cell side in pixels. Matching radii are a few pixels, and on fine textures a
/// cell holds one place per few pixels, so small cells keep each search short.
const CELL: usize = 16;

/// Means of `N` values, of which the first two are a place in the image, each with the
/// number of its measurements, in the order of their first ones.
pub(crate) struct Clusters<const N: usize> {
    pub means: Vec<([f32; N], usize)>,
    /// The means in each cell of the image.
    cells: Vec<Vec<usize>>,
    columns: usize,
    rows: usize,
}
impl<const N: usize> Clusters<N> {
    pub fn new(width: usize, height: usize) -> Self {
        let columns = width.div_ceil(CELL).max(1);
        let rows = height.div_ceil(CELL).max(1);
        Self {
            means: Vec::new(),
            cells: vec![Vec::new(); columns * rows],
            columns,
            rows,
        }
    }
    fn cell(&self, x: f32, y: f32) -> usize {
        let column = (f32_usize(x.max(0.)) / CELL).min(self.columns - 1);
        let row = (f32_usize(y.max(0.)) / CELL).min(self.rows - 1);
        row * self.columns + column
    }
    /// The first mean less than `radius` from `values` along both axes that is the `same`.
    pub fn find(
        &self,
        values: &[f32; N],
        radius: f32,
        same: impl Fn(&[f32; N]) -> bool,
    ) -> Option<usize> {
        let (x, y) = (values[0], values[1]);
        let first = self.cell(x - radius, y - radius);
        let last = self.cell(x + radius, y + radius);
        let mut found = None;
        for row in first / self.columns..=last / self.columns {
            for column in first % self.columns..=last % self.columns {
                for &index in &self.cells[row * self.columns + column] {
                    let mean = &self.means[index].0;
                    if found.is_none_or(|old| index < old)
                        && (mean[0] - x).abs() < radius
                        && (mean[1] - y).abs() < radius
                        && same(mean)
                    {
                        found = Some(index);
                    }
                }
            }
        }
        found
    }
    pub fn push(&mut self, values: [f32; N], support: usize) {
        let cell = self.cell(values[0], values[1]);
        self.cells[cell].push(self.means.len());
        self.means.push((values, support));
    }
    /// Adds `values` to the mean that [`Self::find`] names, or as a new one.
    pub fn insert(&mut self, values: [f32; N], radius: f32, same: impl Fn(&[f32; N]) -> bool) {
        let Some(index) = self.find(&values, radius, same) else {
            return self.push(values, 1);
        };
        let (mean, support) = &mut self.means[index];
        let before = [mean[0], mean[1]];
        let count = usize_f32(*support);
        for (mean, value) in mean.iter_mut().zip(values) {
            *mean = (*mean * count + value) / (count + 1.);
        }
        *support += 1;
        let after = [mean[0], mean[1]];
        let [before, after] = [before, after].map(|[x, y]| self.cell(x, y));
        if before != after {
            self.cells[before].retain(|&old| old != index);
            self.cells[after].push(index);
        }
    }
}

/// The distance between two places, the first two values of each.
pub(crate) fn distance<const N: usize>(a: &[f32; N], b: &[f32; N]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_means_match_a_search_over_all_of_them() {
        let mut indexed = Clusters::<3>::new(320, 180);
        let mut expected: Vec<([f32; 3], usize)> = Vec::new();
        let mut seed = 18_374_u32;
        for _ in 0..5000 {
            let mut random = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                f32::from(u16::try_from(seed % 65_536).unwrap()) / f32::from(u16::MAX)
            };
            // Places on the borders of the image and of its cells too.
            let on_border = random() < 0.2;
            let place = [random() * 320., random() * 180.];
            let [x, y] = place.map(|v| {
                if on_border {
                    (v / 16.).round() * 16.
                } else {
                    v
                }
            });
            let module = random() * 12. + 0.8;
            let values = [x, y, module];
            let radius = module * 1.5;
            indexed.insert(values, radius, |old| distance(old, &values) < radius);
            let old = expected
                .iter_mut()
                .find(|(old, _)| distance(old, &values) < radius);
            if let Some((old, support)) = old {
                let count = usize_f32(*support);
                for (old, value) in old.iter_mut().zip(values) {
                    *old = (*old * count + value) / (count + 1.);
                }
                *support += 1;
            } else {
                expected.push((values, 1));
            }
        }
        assert_eq!(indexed.means, expected);
    }
}
