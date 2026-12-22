//! Grayscale grid refinement for Data Matrix candidates whose binary samples did not decode.
//!
//! Blooming, blur and uneven light shift a hull-based grid by a fraction of a module and
//! merge the dark L with neighboring modules in the binary image. The gray values of the
//! border modules still separate: the corners are tuned to maximize that separation and the
//! interior is classified against a threshold learned from the border.
use crate::{datamatrix, gray_sample::bilinear, numeric::usize_f32, qr_detect::map};

type Point = [f32; 2];

/// Largest number of border evaluations spent on one refinement.
const EVALUATION_LIMIT: usize = 400;
/// Sample offsets (in modules) averaged for one interior module.
const OFFSETS: [[f32; 2]; 5] = [[0., 0.], [0.2, 0.], [-0.2, 0.], [0., 0.2], [0., -0.2]];

/// A gray frame, read as light on dark when `inverted`.
#[derive(Clone, Copy)]
struct Frame<'a> {
    gray: &'a [u8],
    width: usize,
    height: usize,
    inverted: bool,
}

impl Frame<'_> {
    /// Bilinear gray value at the grid position `at`, or `None` off the frame.
    fn sample(&self, transform: &[f32; 8], at: [f32; 2]) -> Option<f32> {
        let mixed = bilinear(self.gray, self.width, self.height, transform, at[0], at[1])?;
        Some(if self.inverted { 255. - mixed } else { mixed })
    }

    /// Whether the module at (`column`, `row`) is dark against the gray level `cut`.
    fn sample_module(
        &self,
        transform: &[f32; 8],
        (column, row): (usize, usize),
        cut: f32,
    ) -> Option<bool> {
        let mut sum = 0.;
        for offset in OFFSETS {
            sum += self.sample(
                transform,
                [
                    usize_f32(column) + 0.5 + offset[0],
                    usize_f32(row) + 0.5 + offset[1],
                ],
            )?;
        }
        Some(sum / 5. < cut)
    }

    /// Dark and light means of the border modules, or `None` when one is off the frame.
    fn border_means(&self, transform: &[f32; 8], size: (usize, usize)) -> Option<(f32, f32)> {
        self.border_means_along(transform, size, &[-0.25, 0., 0.25])
    }

    /// `border_means` sampling each border module at the given offsets along the border.
    fn border_means_along(
        &self,
        transform: &[f32; 8],
        (cols, rows): (usize, usize),
        along: &[f32],
    ) -> Option<(f32, f32)> {
        let (mut dark, mut light, mut dark_count, mut light_count) = (0., 0., 0_u32, 0_u32);
        for (edge, length) in [(0, cols), (1, rows), (2, cols), (3, rows)] {
            for module in 0..length {
                let (column, row, expected) = match edge {
                    0 => (module, 0, module % 2 == 0),
                    1 => (cols - 1, module, module % 2 == 1),
                    2 => (module, rows - 1, true),
                    _ => (0, module, true),
                };
                for &shift in along {
                    let along = if edge % 2 == 0 {
                        [shift, 0.]
                    } else {
                        [0., shift]
                    };
                    let value = self.sample(
                        transform,
                        [
                            usize_f32(column) + 0.5 + along[0],
                            usize_f32(row) + 0.5 + along[1],
                        ],
                    )?;
                    if expected {
                        dark += value;
                        dark_count += 1;
                    } else {
                        light += value;
                        light_count += 1;
                    }
                }
            }
        }
        Some((
            dark / f32::from(u16::try_from(dark_count).ok()?),
            light / f32::from(u16::try_from(light_count).ok()?),
        ))
    }

    /// Light minus dark border level of the grid `q` for a symbol of `size` modules.
    fn contrast(&self, q: &[Point; 4], size: (usize, usize)) -> Option<f32> {
        let transform = crate::dm_detect::rectangle_transform(size.0, size.1, *q)?;
        let (dark, light) = self.border_means(&transform, size)?;
        Some(light - dark)
    }

    /// Coordinate descent on the four corners, maximizing the border contrast.
    fn refine(&self, mut q: [Point; 4], size: (usize, usize)) -> Option<[Point; 4]> {
        let mut recent = crate::dm_detect::RecentQuads::new();
        let contrast = |q: &[Point; 4]| self.contrast(q, size);
        let mut best = recent.value(&q, contrast)?;
        let module = (q[1][0] - q[0][0]).hypot(q[1][1] - q[0][1]) / usize_f32(size.0);
        let mut step = (module * 0.5).max(0.5);
        let mut evaluations = 0;
        while step >= (module * 0.04).max(0.15) && evaluations < EVALUATION_LIMIT {
            let mut improved = false;
            for corner in 0..4 {
                for axis in 0..2 {
                    for sign in [1., -1.] {
                        let mut candidate = q;
                        candidate[corner][axis] += sign * step;
                        evaluations += 1;
                        if let Some(value) = recent.value(&candidate, contrast)
                            && value > best
                        {
                            best = value;
                            q = candidate;
                            improved = true;
                        }
                    }
                }
            }
            if !improved {
                step *= 0.5;
            }
        }
        Some(q)
    }
}

/// Position (in `0..=1`) of the first crossing of `cut` from light to dark (or dark to
/// light when `to_light`) along the grid segment `from`..`to`.
fn crossing(
    frame: &Frame<'_>,
    transform: &[f32; 8],
    from: Point,
    to: Point,
    cut: f32,
    to_light: bool,
) -> Option<f32> {
    const STEPS: u8 = 24;
    let at = |k: u8| {
        let f = f32::from(k) / f32::from(STEPS);
        let p = [
            from[0] + (to[0] - from[0]) * f,
            from[1] + (to[1] - from[1]) * f,
        ];
        frame.sample(transform, p).map(|v| (f, v))
    };
    let (mut f0, mut v0) = at(0)?;
    for k in 1..=STEPS {
        let (f1, v1) = at(k)?;
        let crossed = if to_light {
            v0 < cut && v1 >= cut
        } else {
            v0 >= cut && v1 < cut
        };
        if crossed {
            return Some(f0 + (f1 - f0) * (v0 - cut) / (v0 - v1));
        }
        (f0, v0) = (f1, v1);
    }
    None
}

/// Measured offsets (in modules) along one side of the grid, linearly interpolated between
/// the measured positions and constant beyond the ends.
struct Profile(Vec<(f32, f32)>);

impl Profile {
    /// The profile, or `None` when fewer than a third of `expected` positions were measured.
    fn of(points: Vec<(f32, f32)>, expected: usize) -> Option<Self> {
        (!points.is_empty() && points.len() * 3 >= expected).then_some(Self(points))
    }

    fn at(&self, position: f32) -> f32 {
        let points = &self.0;
        let next = points.partition_point(|p| p.0 < position);
        if next == 0 {
            return points[0].1;
        }
        if next == points.len() {
            return points[next - 1].1;
        }
        let (before, after) = (points[next - 1], points[next]);
        before.1 + (after.1 - before.1) * (position - before.0) / (after.0 - before.0).max(1e-6)
    }
}

/// How far each side of a grid lies from where a plane grid puts it, in modules: across
/// each side, and along the two clock tracks.
struct Outline {
    top: Profile,
    bottom: Profile,
    left: Profile,
    right: Profile,
    along_top: Profile,
    along_right: Profile,
}

/// Reach (in modules) of the searches for an edge or a module boundary.
const EDGE_REACH: f32 = 0.7;
const BOUNDARY_REACH: f32 = 0.6;

impl Outline {
    /// The outer edges of the L and of the dark clock modules give each side's offset
    /// across it; the clock tracks, read on their own center lines, the module boundaries
    /// along them.
    fn measure(
        frame: &Frame<'_>,
        transform: &[f32; 8],
        (cols, rows): (usize, usize),
        cut: f32,
    ) -> Option<Self> {
        let (width, height) = (usize_f32(cols), usize_f32(rows));
        let edge = |from: Point, to: Point| {
            crossing(frame, transform, from, to, cut, false).map(|f| EDGE_REACH * (2. * f - 1.))
        };
        let (mut top, mut bottom) = (Vec::new(), Vec::new());
        for column in 0..cols {
            let at = usize_f32(column) + 0.5;
            if column % 2 == 0
                && let Some(offset) = edge([at, -EDGE_REACH], [at, EDGE_REACH])
            {
                top.push((at, offset));
            }
            if let Some(offset) = edge([at, height + EDGE_REACH], [at, height - EDGE_REACH]) {
                bottom.push((at, -offset));
            }
        }
        let (mut left, mut right) = (Vec::new(), Vec::new());
        for row in 0..rows {
            let at = usize_f32(row) + 0.5;
            if let Some(offset) = edge([-EDGE_REACH, at], [EDGE_REACH, at]) {
                left.push((at, offset));
            }
            if row % 2 == 1
                && let Some(offset) = edge([width + EDGE_REACH, at], [width - EDGE_REACH, at])
            {
                right.push((at, -offset));
            }
        }
        let (top, bottom) = (Profile::of(top, cols / 2)?, Profile::of(bottom, cols)?);
        let (left, right) = (Profile::of(left, rows)?, Profile::of(right, rows / 2)?);
        let boundary = |from: Point, to: Point, to_light: bool| {
            crossing(frame, transform, from, to, cut, to_light)
                .map(|f| BOUNDARY_REACH * (2. * f - 1.))
        };
        // Top track modules are dark in even columns, right track modules in odd rows.
        let mut along_top = vec![(0., left.at(0.5))];
        for column in 1..cols {
            let (at, line) = (usize_f32(column), 0.5 + top.at(usize_f32(column)));
            if let Some(offset) = boundary(
                [at - BOUNDARY_REACH, line],
                [at + BOUNDARY_REACH, line],
                column % 2 == 1,
            ) {
                along_top.push((at, offset));
            }
        }
        along_top.push((width, right.at(0.5)));
        let mut along_right = vec![(0., top.at(width - 0.5))];
        for row in 1..rows {
            let (at, line) = (usize_f32(row), width - 0.5 + right.at(usize_f32(row)));
            if let Some(offset) = boundary(
                [line, at - BOUNDARY_REACH],
                [line, at + BOUNDARY_REACH],
                row % 2 == 0,
            ) {
                along_right.push((at, offset));
            }
        }
        along_right.push((height, bottom.at(width - 0.5)));
        Some(Self {
            along_top: Profile::of(along_top, cols / 2)?,
            along_right: Profile::of(along_right, rows / 2)?,
            top,
            bottom,
            left,
            right,
        })
    }

    /// Offset of the grid position `at` in a grid of `size` modules: a Coons patch of the
    /// four sides' offsets.
    fn offset(&self, at: Point, (width, height): (f32, f32)) -> Point {
        let (across, down) = (at[0] / width, at[1] / height);
        let top = |u: f32| [self.along_top.at(u), self.top.at(u)];
        let bottom = |u: f32| [self.along_top.at(u), self.bottom.at(u)];
        let left = |v: f32| [self.left.at(v), self.along_right.at(v)];
        let right = |v: f32| [self.right.at(v), self.along_right.at(v)];
        let sides = [top(at[0]), bottom(at[0]), left(at[1]), right(at[1])];
        let corners = [top(0.), top(width), bottom(0.), bottom(width)];
        [0, 1].map(|axis| {
            (1. - down) * sides[0][axis]
                + down * sides[1][axis]
                + (1. - across) * sides[2][axis]
                + across * sides[3][axis]
                - (1. - across) * (1. - down) * corners[0][axis]
                - across * (1. - down) * corners[1][axis]
                - (1. - across) * down * corners[2][axis]
                - across * down * corners[3][axis]
        })
    }
}

/// Modules sampled on a grid bent to the symbol's measured outline. Follows curved labels
/// and gentle paper warp that a plane grid misses by half a module.
fn warped_matrix(
    frame: &Frame<'_>,
    transform: &[f32; 8],
    (cols, rows): (usize, usize),
    cut: f32,
) -> Option<Vec<bool>> {
    let outline = Outline::measure(frame, transform, (cols, rows), cut)?;
    let extent = (usize_f32(cols), usize_f32(rows));
    let mut matrix = Vec::with_capacity(cols * rows);
    for row in 0..rows {
        for column in 0..cols {
            let at = [usize_f32(column) + 0.5, usize_f32(row) + 0.5];
            let offset = outline.offset(at, extent);
            let mut sum = 0.;
            for shift in OFFSETS {
                sum += frame.sample(
                    transform,
                    [at[0] + offset[0] + shift[0], at[1] + offset[1] + shift[1]],
                )?;
            }
            matrix.push(sum / 5. < cut);
        }
    }
    Some(matrix)
}

/// Refine the grid of `q` for `size`, classify the modules from gray values and decode;
pub(crate) fn recover(
    gray: &[u8],
    dimensions: (usize, usize),
    q: [Point; 4],
    size: datamatrix::Size,
    inverted: bool,
) -> Option<(crate::qr::Payload, [Point; 4])> {
    let frame = Frame {
        gray,
        width: dimensions.0,
        height: dimensions.1,
        inverted,
    };
    let grid = (size.w, size.h);
    let q = frame.refine(q, grid)?;
    let transform = crate::dm_detect::rectangle_transform(size.w, size.h, q)?;
    let (dark, light) = frame.border_means(&transform, grid)?;
    if light - dark < 24. {
        return None;
    }
    let cut = f32::midpoint(light, dark);
    let mut matrix = Vec::with_capacity(size.w * size.h);
    for row in 0..size.h {
        for column in 0..size.w {
            matrix.push(frame.sample_module(&transform, (column, row), cut)?);
        }
    }
    if let Some(read) = datamatrix::decode_matrix(&matrix, size.w, size.h) {
        return Some((read, q));
    }
    if let Some(warped) = warped_matrix(&frame, &transform, (size.w, size.h), cut)
        && let Some(read) = datamatrix::decode_matrix(&warped, size.w, size.h)
    {
        return Some((read, q));
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// "TAPIRSCAN-DM-42", a 16 x 16 symbol.
    pub(crate) const ROWS: [&str; 16] = [
        "1010101010101010",
        "1111010001001111",
        "1110010101000000",
        "1000010100110011",
        "1001010101000100",
        "1100101100010011",
        "1010010111010010",
        "1100110110100101",
        "1000000011001000",
        "1100110000010111",
        "1110100010011000",
        "1100011100110001",
        "1010110111001110",
        "1111100111000101",
        "1011000000100010",
        "1111111111111111",
    ];

    /// "TAPIRSCAN-DM-42" with a three-module quiet zone, `module` pixels per module,
    /// blurred by two box passes per axis.
    fn blurred_symbol(module: usize, radius: usize) -> (Vec<u8>, usize) {
        let size = 22 * module;
        let mut plane = vec![255_f32; size * size];
        for y in 0..16 * module {
            for x in 0..16 * module {
                let dark = ROWS[y / module].as_bytes()[x / module] == b'1';
                plane[(y + 3 * module) * size + x + 3 * module] = if dark { 50. } else { 200. };
            }
        }
        for vertical in [false, true, false, true] {
            let source = plane.clone();
            for line in 0..size {
                for at in 0..size {
                    let (lo, hi) = (at.saturating_sub(radius), (at + radius).min(size - 1));
                    let sum: f32 = (lo..=hi)
                        .map(|i| {
                            if vertical {
                                source[i * size + line]
                            } else {
                                source[line * size + i]
                            }
                        })
                        .sum();
                    let value = sum / usize_f32(hi - lo + 1);
                    if vertical {
                        plane[at * size + line] = value;
                    } else {
                        plane[line * size + at] = value;
                    }
                }
            }
        }
        (
            plane
                .iter()
                .map(|&v| crate::numeric::f32_u8(v.round()))
                .collect(),
            size,
        )
    }

    fn size_16() -> datamatrix::Size {
        *datamatrix::SIZES
            .iter()
            .find(|s| s.w == 16 && s.h == 16)
            .unwrap()
    }

    #[test]
    fn a_grid_off_by_a_third_of_a_module_is_pulled_onto_the_border() {
        let module = 24;
        let (gray, side) = blurred_symbol(module, 6);
        let (lo, hi) = (usize_f32(3 * module), usize_f32(19 * module));
        // Shifted and stretched by up to 0.4 module on every corner.
        let skew = usize_f32(module) * 0.4;
        let quad = [
            [lo + skew, lo - skew],
            [hi - skew, lo + skew],
            [hi + skew, hi - skew],
            [lo - skew, hi + skew],
        ];
        let (read, refined) = recover(&gray, (side, side), quad, size_16(), false).unwrap();
        assert_eq!(read.text, "TAPIRSCAN-DM-42");
        let tolerance = usize_f32(module) * 0.25;
        for (point, expected) in refined.iter().zip([[lo, lo], [hi, lo], [hi, hi], [lo, hi]]) {
            assert!(
                (point[0] - expected[0]).hypot(point[1] - expected[1]) < tolerance,
                "{point:?} vs {expected:?}"
            );
        }
    }

    #[test]
    fn light_modules_on_a_dark_ground_need_the_inverted_flag() {
        let module = 20;
        let (mut gray, side) = blurred_symbol(module, 4);
        for value in &mut gray {
            *value = 255 - *value;
        }
        let (lo, hi) = (usize_f32(3 * module), usize_f32(19 * module));
        let quad = [[lo, lo], [hi, lo], [hi, hi], [lo, hi]];
        assert!(recover(&gray, (side, side), quad, size_16(), true).is_some());
        assert!(recover(&gray, (side, side), quad, size_16(), false).is_none());
    }

    #[test]
    fn a_flat_patch_has_no_border_contrast_and_reads_nothing() {
        let gray = vec![128_u8; 200 * 200];
        let quad = [[20., 20.], [180., 20.], [180., 180.], [20., 180.]];
        assert!(recover(&gray, (200, 200), quad, size_16(), false).is_none());
    }

    #[test]
    fn an_unread_candidate_of_a_large_blurred_symbol_reads_from_an_averaged_crop() {
        let module = 60;
        let (gray, side) = blurred_symbol(module, 20);
        let (lo, hi) = (usize_f32(3 * module), usize_f32(19 * module));
        let candidate = [[lo, lo], [hi, lo], [hi, hi], [lo, hi]];
        let reads = crate::dm_detect::crop_retries_for(&gray, (side, side), &[candidate], &[]);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "TAPIRSCAN-DM-42");
        let centre = reads[0]
            .polygon
            .iter()
            .fold([0., 0.], |s, p| [s[0] + p[0] / 4., s[1] + p[1] / 4.]);
        assert!((centre[0] - usize_f32(11 * module)).abs() < usize_f32(module));
        assert!((centre[1] - usize_f32(11 * module)).abs() < usize_f32(module));
        // A read symbol is not retried.
        assert!(
            crate::dm_detect::crop_retries_for(&gray, (side, side), &[candidate], &reads)
                .is_empty()
        );
    }

    #[test]
    fn an_unread_two_pixel_symbol_reads_from_an_enlarged_crop() {
        let module = 2;
        let (gray, side) = blurred_symbol(module, 0);
        let (lo, hi) = (usize_f32(3 * module), usize_f32(19 * module));
        let candidate = [[lo, lo], [hi, lo], [hi, hi], [lo, hi]];
        let reads = crate::dm_detect::crop_retries_for(&gray, (side, side), &[candidate], &[]);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "TAPIRSCAN-DM-42");
        let centre = reads[0]
            .polygon
            .iter()
            .fold([0., 0.], |s, p| [s[0] + p[0] / 4., s[1] + p[1] / 4.]);
        assert!((centre[0] - usize_f32(11 * module)).abs() < usize_f32(module) * 2.);
    }

    /// `rows` with a three-module quiet zone, `module` pixels per module, its columns
    /// shifted by up to `bow` modules around the middle row.
    fn bowed_symbol(rows: &[&str], module: usize, bow: f32) -> (Vec<u8>, usize) {
        let n = rows.len();
        let size = (n + 6) * module;
        let mut plane = vec![230_f32; size * size];
        let quiet = usize_f32(3 * module);
        for y in 0..size {
            for x in 0..size {
                let v = (usize_f32(y) - quiet) / usize_f32(n * module);
                let shift = bow * (std::f32::consts::PI * v).sin() * usize_f32(module);
                let (mx, my) = (
                    (usize_f32(x) - quiet - shift) / usize_f32(module),
                    (usize_f32(y) - quiet) / usize_f32(module),
                );
                if (0. ..usize_f32(n)).contains(&mx) && (0. ..usize_f32(n)).contains(&my) {
                    let dark = rows[crate::numeric::f32_usize(my)].as_bytes()
                        [crate::numeric::f32_usize(mx)]
                        == b'1';
                    plane[y * size + x] = if dark { 40. } else { 220. };
                }
            }
        }
        let source = plane.clone();
        for y in 1..size - 1 {
            for x in 1..size - 1 {
                plane[y * size + x] = (source[y * size + x] * 2.
                    + source[y * size + x - 1]
                    + source[y * size + x + 1]
                    + source[(y - 1) * size + x]
                    + source[(y + 1) * size + x])
                    / 6.;
            }
        }
        (
            plane
                .iter()
                .map(|&v| crate::numeric::f32_u8(v.round()))
                .collect(),
            size,
        )
    }

    #[test]
    fn a_bowed_single_region_symbol_reads_on_its_measured_outline() {
        let module = 8;
        let (gray, side) = bowed_symbol(&ROWS, module, 0.8);
        let (lo, hi) = (usize_f32(3 * module), usize_f32(19 * module));
        let quad = [[lo, lo], [hi, lo], [hi, hi], [lo, hi]];
        let (read, _) = recover(&gray, (side, side), quad, size_16(), false).unwrap();
        assert_eq!(read.text, "TAPIRSCAN-DM-42");
    }
}
