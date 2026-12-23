//! Small matrix symbols, located as textured blobs instead of by their finder patterns.
//!
//! The finder patterns, borders and bullseyes that the readers search for vanish first
//! when modules are one or two pixels wide. The symbol as a whole still stands out: it is
//! a compact patch in which dark and light alternate often along both of its axes.
//! [`find`] lists such patches and [`Blob::crop`] cuts one out upright and enlarged, a
//! copy on which every reader finds its symbol.
use crate::dm_detect::{fast_all_components, rotated_rectangle};
use crate::gray_sample::Frame;
use crate::module_fit::rectangle;
use crate::numeric::{f32_usize, usize_f32};
use crate::qr_detect::{homography, map};

type Point = [f32; 2];

/// Side in pixels of the cells whose texture and brightness are measured.
const CELL: usize = 8;
/// How clearly the symbols looked for stand out.
#[derive(Clone, Copy)]
pub struct Clarity {
    /// Gray-level changes along a cell's rows, and along its columns, that make it
    /// textured, as a sum over the sampled pixels.
    changes: u32,
    /// How much darker than its surroundings ink is.
    margin: u32,
    /// How many times longer than wide a symbol is at most.
    longest: f32,
}

/// Print whose modules are told apart.
pub const SHARP: Clarity = Clarity {
    changes: 150,
    margin: 7,
    longest: 4.5,
};
/// Square symbols whose modules blur into each other: with half the changes or a smaller
/// margin a fifth more time finds no more on test photos, with twice the changes symbols
/// are lost.
pub const BLURRED: Clarity = Clarity {
    changes: 50,
    margin: 4,
    longest: 1.25,
};
/// Sides of the blobs in pixels.
const SIDES: std::ops::RangeInclusive<usize> = 14..=200;
/// Longest side of the blobs that are enlarged three times instead of twice.
const TINY: f32 = 56.;
/// Dark-light changes per row and per column that ordinary printing rarely reaches.
const CHANGES: f32 = 5.;
/// The same for the blobs of a sheet of equal symbols.
const SHEET_CHANGES: f32 = 2.5;
/// Blobs of about the same size that make a sheet.
const SHEET: usize = 6;
/// Shares of the usual darkness of a symbol's rows below which a row lies beside it: light
/// rows inside some symbols are as light as the gap to the print beside others.
const GAPS: [f32; 2] = [0.3, 0.6];
/// Paper around a crop.
const PAPER: usize = 12;

/// A textured patch of the size of a small symbol.
pub struct Blob {
    /// The smallest rectangle around the patch.
    pub quad: [Point; 4],
    /// Whether dark and light alternate as often as in the symbols that readers know by
    /// their texture alone.
    pub textured: bool,
    /// Whether the image shows many patches of this size, as a sheet of labels does.
    pub on_sheet: bool,
    /// Whether it fills its upright box. Enlarging such a patch gains nothing.
    pub upright: bool,
    /// The smaller of its dark-light changes per row and per column.
    changes: f32,
}

/// An upright, enlarged copy of a [`Blob`].
pub struct Crop {
    pub pixels: Vec<u8>,
    pub width: usize,
    pub height: usize,
    to_image: [f32; 8],
}

impl Crop {
    /// The place in the image of a point of the crop.
    #[must_use]
    pub fn to_image(&self, [x, y]: Point) -> Point {
        let frame = usize_f32(PAPER);
        crate::qr_detect::map(&self.to_image, x - frame, y - frame)
    }
}

/// The textured cells of an image and their brightness.
struct Cells {
    columns: usize,
    textured: Vec<bool>,
    brightness: Vec<u32>,
}

/// Measures the cells on every fourth row of pixels. A cell counts as textured when it and
/// at least two of its neighbours change often in both directions, or beside such a cell.
fn cells(gray: &[u8], w: usize, h: usize, clarity: Clarity) -> Cells {
    let (columns, rows) = (w / CELL, h / CELL);
    let mut brightness = vec![0; columns * rows];
    let mut strong = vec![false; columns * rows];
    let mut sums = vec![[0_u32; 3]; columns];
    for cy in 0..rows {
        sums.fill([0; 3]);
        for y in [cy * CELL, cy * CELL + CELL / 2] {
            let (row, below) = gray[y * w..(y + 2) * w].split_at(w);
            let pairs = row.as_chunks::<CELL>().0.iter().zip(below.as_chunks().0);
            for ([across, down, light], (row, below)) in sums.iter_mut().zip(pairs) {
                let below: &[u8; CELL] = below;
                let differences = |a: &[u8], b: &[u8]| -> u32 {
                    let sum: u16 = a
                        .iter()
                        .zip(b)
                        .map(|(a, b)| u16::from(a.abs_diff(*b)))
                        .sum();
                    sum.into()
                };
                // Seven steps lie between eight pixels.
                *across += differences(&row[1..], &row[..CELL - 1]) * 8 / 7;
                *down += differences(row, below);
                *light += u32::from(row.iter().map(|&v| u16::from(v)).sum::<u16>());
            }
        }
        let line = cy * columns..(cy + 1) * columns;
        let cells = brightness[line.clone()].iter_mut().zip(&mut strong[line]);
        for ((brightness, strong), [across, down, light]) in cells.zip(&sums) {
            *brightness = light / 16;
            *strong = *across.min(down) >= clarity.changes;
        }
    }
    let mut textured = vec![false; columns * rows];
    for (cell, _) in strong.iter().enumerate().filter(|(_, strong)| **strong) {
        let near = || around(cell, columns, rows);
        if near().flatten().filter(|&cell| strong[cell]).count() >= 3 {
            near().for_each(|line| textured[line].fill(true));
        }
    }
    Cells {
        columns,
        textured,
        brightness,
    }
}

/// The 3 x 3 cells around a cell, as one range per row.
fn around(
    cell: usize,
    columns: usize,
    rows: usize,
) -> impl Iterator<Item = std::ops::Range<usize>> {
    let (cx, cy) = (cell % columns, cell / columns);
    let (x0, x1) = (cx.saturating_sub(1), (cx + 2).min(columns));
    (cy.saturating_sub(1)..(cy + 2).min(rows)).map(move |y| y * columns + x0..y * columns + x1)
}

/// The ink of the textured cells, every pixel widened by its neighbours: this joins the
/// modules of a symbol but not symbols with a quiet zone between them.
fn widened_ink(gray: &[u8], w: usize, h: usize, cells: &Cells, margin: u32) -> Vec<bool> {
    let (columns, rows) = (cells.columns, h / CELL);
    let mut ink = vec![false; w * h];
    let (mut cuts, mut dark) = (Vec::new(), Vec::new());
    for cy in 0..rows {
        let line = &cells.textured[cy * columns..(cy + 1) * columns];
        let mut end = 0;
        for run in line.chunk_by(|a, b| a == b) {
            let start = end;
            end += run.len();
            if !run[0] {
                continue;
            }
            cuts.clear();
            cuts.extend((start..end).map(|cx| {
                let near = around(cy * columns + cx, columns, rows);
                let (sum, count) = near.fold((0, 0), |(sum, count), line| {
                    let line = &cells.brightness[line];
                    (
                        sum + line.iter().sum::<u32>(),
                        count + 1_u32.max(length(line)),
                    )
                });
                u8::try_from((sum / count).saturating_sub(margin)).unwrap_or(u8::MAX)
            }));
            let (x0, wide) = (start * CELL, run.len() * CELL);
            for y in cy * CELL..(cy + 1) * CELL {
                dark.clear();
                dark.resize(wide + 2, false);
                let pixels = gray[y * w + x0..][..wide].as_chunks::<CELL>().0;
                let targets = dark[1..].as_chunks_mut::<CELL>().0.iter_mut();
                for ((target, pixels), cut) in targets.zip(pixels).zip(&cuts) {
                    for (target, value) in target.iter_mut().zip(pixels) {
                        *target = value < cut;
                    }
                }
                for row in y.saturating_sub(1)..(y + 2).min(h) {
                    let target = &mut ink[row * w + x0..][..wide];
                    for shift in 0..3 {
                        for (ink, dark) in target.iter_mut().zip(&dark[shift..]) {
                            *ink |= dark;
                        }
                    }
                }
            }
        }
    }
    ink
}
fn length(line: &[u32]) -> u32 {
    u32::try_from(line.len()).unwrap_or(u32::MAX)
}

fn sides(quad: &[Point; 4]) -> [f32; 2] {
    [1, 3].map(|i| (quad[i][0] - quad[0][0]).hypot(quad[i][1] - quad[0][1]))
}

/// The dark-light changes of the image in a rectangle per row and per column, whichever
/// are fewer; `None` without contrast.
fn changes(gray: &[u8], w: usize, h: usize, quad: &[Point; 4]) -> Option<f32> {
    let [across, along] = sides(quad).map(|side| f32_usize(side.round()));
    let step =
        |to: Point, count: usize| [0, 1].map(|axis| (to[axis] - quad[0][axis]) / usize_f32(count));
    let (right, down) = (step(quad[1], across), step(quad[3], along));
    let mut grid = Vec::with_capacity(across * along);
    let mut histogram = [0_usize; 256];
    for row in 0..along {
        for column in 0..across {
            let (row, column) = (usize_f32(row) + 0.5, usize_f32(column) + 0.5);
            let [x, y] = [(0, w), (1, h)].map(|(axis, limit)| {
                let place = quad[0][axis] + column * right[axis] + row * down[axis];
                f32_usize(place.max(0.)).min(limit - 1)
            });
            let value = gray[y * w + x];
            grid.push(value);
            histogram[usize::from(value)] += 1;
        }
    }
    let level = |percent: usize| {
        let mut left = across * along * percent / 100;
        let mut counts = histogram.iter();
        let found = counts.position(|&count| {
            let found = count > left;
            left = left.saturating_sub(count);
            found
        });
        found.unwrap_or(255)
    };
    let (dark, light) = (level(5), level(95));
    if light < dark + 40 {
        return None;
    }
    let cut = u8::try_from(usize::midpoint(dark, light)).unwrap_or(u8::MAX);
    let differ = |a: u8, b: u8| (a < cut) != (b < cut);
    let rows = grid
        .chunks_exact(across)
        .flat_map(|row| row.windows(2))
        .filter(|pair| differ(pair[0], pair[1]))
        .count();
    let columns = grid
        .iter()
        .zip(&grid[across..])
        .filter(|(a, b)| differ(**a, **b))
        .count();
    Some((usize_f32(rows) / usize_f32(along)).min(usize_f32(columns) / usize_f32(across)))
}

/// The blobs that may be small symbols: those of a sheet of equal symbols first, then the
/// most textured.
///
/// # Panics
///
/// Panics if `gray` has fewer than `w * h` pixels.
#[must_use]
pub fn find(gray: &[u8], w: usize, h: usize, clarity: Clarity) -> Vec<Blob> {
    let cells = cells(gray, w, h, clarity);
    if !cells.textured.contains(&true) {
        return Vec::new();
    }
    let components = fast_all_components(&widened_ink(gray, w, h, &cells, clarity.margin), w, h);
    let mut blobs = Vec::new();
    for component in &components.list {
        let (width, height) = (
            component.x1 + 1 - component.x0,
            component.y1 + 1 - component.y0,
        );
        if !SIDES.contains(&width) || !SIDES.contains(&height) {
            continue;
        }
        let Some(quad) = rotated_rectangle(&components.hull(component)) else {
            continue;
        };
        let [n, m] = sides(&quad);
        if n.min(m) < 10.
            || n.max(m) > clarity.longest * n.min(m)
            || usize_f32(component.count) < 0.5 * n * m
        {
            continue;
        }
        if let Some(changes) = changes(gray, w, h, &quad).filter(|&v| v >= SHEET_CHANGES) {
            blobs.push(Blob {
                quad,
                textured: changes >= CHANGES,
                on_sheet: false,
                upright: usize_f32(component.count) > 0.92 * usize_f32(width * height),
                changes,
            });
        }
    }
    let sizes: Vec<_> = blobs
        .iter()
        .map(|blob| {
            let [n, m] = sides(&blob.quad);
            [n.max(m), n.min(m)]
        })
        .collect();
    for (blob, size) in blobs.iter_mut().zip(&sizes) {
        let alike = |other: &&[f32; 2]| {
            let mut pairs = size.iter().zip(*other);
            pairs.all(|(size, other)| (other - size).abs() <= 0.12 * size)
        };
        blob.on_sheet = sizes.iter().filter(alike).count() >= SHEET;
        blob.textured |= blob.on_sheet;
    }
    blobs.sort_by(|a, b| {
        let sheets = b.on_sheet.cmp(&a.on_sheet);
        sheets.then(b.changes.total_cmp(&a.changes))
    });
    blobs
}

/// The span of the longest run of lines that the shares `dark` of dark ink make, without
/// print beside it: lines with less than the share `gap` of the usual darkness end it.
fn span(dark: &[f32], gap: f32) -> Option<[f32; 2]> {
    let mut sorted = dark.to_vec();
    let usual = *sorted
        .select_nth_unstable_by(dark.len() / 2, f32::total_cmp)
        .1;
    let (mut end, mut longest) = (0, 0..0);
    for run in dark.chunk_by(|a, b| (*a < gap * usual) == (*b < gap * usual)) {
        let start = end;
        end += run.len();
        if run[0] >= gap * usual && run.len() > longest.len() {
            longest = start..end;
        }
    }
    let run = &dark[longest.clone()];
    // The place where half of the darkness of the outermost modules is reached.
    let edge = |lines: &mut dyn Iterator<Item = f32>| {
        let lines: Vec<f32> = lines.collect();
        let first = lines.iter().position(|&v| v >= usual / 2.)?;
        let cut = lines[first..].iter().take(3).fold(usual, |a, &b| a.max(b)) / 2.;
        let first = lines.iter().position(|&v| v >= cut)?;
        let outer = if first == 0 { 0. } else { lines[first - 1] };
        Some(usize_f32(first) - 0.5 + ((cut - outer) / (lines[first] - outer)).clamp(0., 1.))
    };
    Some([
        usize_f32(longest.start) + edge(&mut run.iter().copied())?,
        usize_f32(longest.end) - edge(&mut run.iter().rev().copied())?,
    ])
}

/// The left, top, right and bottom end of the symbol in an upright image of `across` columns;
/// rows of less than the share `gap` of its darkness lie beside it.
fn outline(darkness: &[f32], across: usize, gap: f32) -> Option<[f32; 4]> {
    let rows = || darkness.chunks_exact(across);
    let dark: Vec<f32> = rows().map(|row| row.iter().sum()).collect();
    let [top, bottom] = span(&dark, gap)?;
    let inside = f32_usize(top.max(0.).round())..f32_usize(bottom.round());
    let mut dark = vec![0.; across];
    for row in rows().take(inside.end).skip(inside.start) {
        for (sum, dark) in dark.iter_mut().zip(row) {
            *sum += dark;
        }
    }
    let [left, right] = span(&dark, gap)?;
    Some([left, top, right, bottom])
}

impl Blob {
    /// The corners of the symbol to about half a module, by different [`GAPS`]: without the
    /// widening of the ink and without the print beside it.
    pub(crate) fn outlines(&self, frame: &Frame<'_>) -> Vec<[Point; 4]> {
        let [across, along] = sides(&self.quad).map(|side| f32_usize(side.ceil()));
        let corners = rectangle([0., 0., usize_f32(across), usize_f32(along)]);
        let Some(to_image) = homography(corners, self.quad) else {
            return Vec::new();
        };
        let levels: Vec<Option<f32>> = (0..across * along)
            .map(|at| {
                let [x, y] = [at % across, at / across].map(|v| usize_f32(v) + 0.5);
                frame.at(&to_image, x, y)
            })
            .collect();
        let mut sorted: Vec<f32> = levels.iter().flatten().copied().collect();
        let paper = sorted.len() * 95 / 100;
        if sorted.is_empty() {
            return Vec::new();
        }
        let light = *sorted.select_nth_unstable_by(paper, f32::total_cmp).1;
        let levels = levels.into_iter().map(|level| level.unwrap_or(light));
        let darkness: Vec<f32> = levels.map(|level| light - level).collect();
        let mut outlines: Vec<[f32; 4]> = GAPS
            .iter()
            .filter_map(|&gap| outline(&darkness, across, gap))
            .collect();
        outlines.dedup_by(|a, b| a.iter().zip(b).all(|(a, b)| (*a - *b).abs() <= 0.3));
        outlines
            .into_iter()
            .map(|ends| rectangle(ends).map(|[x, y]| map(&to_image, x, y)))
            .collect()
    }

    /// The ink of the blob if it fills about a square, without the widening.
    #[must_use]
    pub fn square(&self) -> Option<[Point; 4]> {
        let [n, m] = sides(&self.quad);
        if n.min(m) < 0.8 * n.max(m) {
            return None;
        }
        let [right, down] = [(1, n), (3, m)]
            .map(|(i, side)| [0, 1].map(|axis| (self.quad[i][axis] - self.quad[0][axis]) / side));
        let inwards = [(1., 1.), (-1., 1.), (-1., -1.), (1., -1.)];
        Some(std::array::from_fn(|i| {
            let (x, y) = inwards[i];
            [0, 1].map(|axis| self.quad[i][axis] + x * right[axis] + y * down[axis])
        }))
    }

    /// The blob upright, enlarged and with paper around it.
    #[must_use]
    pub fn crop(&self, gray: &[u8], w: usize, h: usize) -> Option<Crop> {
        let [n, m] = sides(&self.quad);
        let scale = if n.max(m) > TINY { 2. } else { 3. };
        let (inner, n, m, to_image) = crate::pdf_localize::rectify(gray, w, h, self.quad, scale)?;
        let mut sorted = inner.clone();
        let paper = *sorted.select_nth_unstable(inner.len() * 95 / 100).1;
        let (width, height) = (n + 2 * PAPER, m + 2 * PAPER);
        let mut pixels = vec![paper; width * height];
        let rows = pixels[PAPER * width..].chunks_exact_mut(width);
        for (row, inner) in rows.zip(inner.chunks_exact(n)) {
            row[PAPER..PAPER + n].copy_from_slice(inner);
        }
        Some(Crop {
            pixels,
            width,
            height,
            to_image,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dm_gray::tests::ROWS;

    const SIZE: [usize; 2] = [320, 200];

    /// Data Matrix symbols of 16 x 16 modules of two pixels, turned by 0.4 radians.
    fn image(centres: &[Point]) -> Vec<u8> {
        let (sin, cos) = 0.4_f32.sin_cos();
        let mut pixels = vec![220; SIZE[0] * SIZE[1]];
        for (i, pixel) in pixels.iter_mut().enumerate() {
            let (x, y) = (usize_f32(i % SIZE[0]) + 0.5, usize_f32(i / SIZE[0]) + 0.5);
            for centre in centres {
                let [x, y] = [x - centre[0], y - centre[1]];
                let [u, v] = [x * cos + y * sin, y * cos - x * sin].map(|v| v / 2. + 8.);
                if u.min(v) >= 0. && u.max(v) < 16. {
                    let dark = ROWS[f32_usize(v)].as_bytes()[f32_usize(u)] == b'1';
                    *pixel = if dark { 40 } else { 220 };
                }
            }
        }
        pixels
    }

    #[test]
    fn a_turned_symbol_is_cropped_upright() {
        let mut pixels = image(&[[80., 100.]]);
        // Bars alternate along one axis only.
        for row in &mut pixels.as_chunks_mut::<{ SIZE[0] }>().0[60..120] {
            for (x, pixel) in row[180..260].iter_mut().enumerate() {
                *pixel = if x / 2 % 2 == 0 { 40 } else { 220 };
            }
        }
        let blobs = find(&pixels, SIZE[0], SIZE[1], SHARP);
        assert_eq!(blobs.len(), 1);
        assert!(!blobs[0].on_sheet);
        let crop = blobs[0].crop(&pixels, SIZE[0], SIZE[1]).unwrap();
        // 32 pixels and the widened ink, three times enlarged, inside the frame.
        for side in [crop.width, crop.height] {
            assert!((117..=135).contains(&side), "{side}");
        }
        let centre = crop.to_image([crop.width, crop.height].map(|side| usize_f32(side) / 2.));
        assert!((centre[0] - 80.).abs() < 1.5 && (centre[1] - 100.).abs() < 1.5);
        let frame = &crop.pixels[..crop.width * PAPER];
        assert!(frame.iter().all(|&v| v == frame[0] && v >= 220));
    }

    #[test]
    fn a_square_blob_gives_the_outline_of_its_symbol() {
        let pixels = image(&[[80., 100.]]);
        let blobs = find(&pixels, SIZE[0], SIZE[1], BLURRED);
        assert_eq!(blobs.len(), 1);
        let outline = blobs[0].square().unwrap();
        for [x, y] in outline {
            // Half the diagonal of 32 pixels.
            let far = (x - 80.).hypot(y - 100.);
            assert!((far - 22.6).abs() < 1.5, "{far}");
        }
        let long = Blob {
            quad: [[0., 0.], [40., 0.], [40., 30.], [0., 30.]],
            ..blobs[0]
        };
        assert!(long.square().is_none());
    }

    #[test]
    fn equal_symbols_make_a_sheet() {
        let centres: Vec<_> = (0..6)
            .map(|i| [50. + 80. * usize_f32(i % 3), 50. + 90. * usize_f32(i / 3)])
            .collect();
        for count in [5, 6] {
            let blobs = find(&image(&centres[..count]), SIZE[0], SIZE[1], SHARP);
            assert_eq!(blobs.len(), count);
            assert!(blobs.iter().all(|blob| blob.on_sheet == (count == 6)));
        }
    }

    #[test]
    fn blank_and_tiny_images_have_no_blobs() {
        for (w, h) in [(0, 0), (7, 40), (64, 64)] {
            assert!(find(&vec![90; w * h], w, h, SHARP).is_empty());
        }
    }
}
