//! Finder patterns of small, faint or blurred symbols, found by their gray levels.
//!
//! With modules one or two pixels wide, or blurred by half a module, no threshold tells
//! the rings of a finder pattern apart. Its core still is the darkest or lightest place
//! around, and the gray levels beside it still follow the picture of a blurred pattern,
//! the light line around it included; in ordinary print hardly any place does. The image
//! itself is searched for modules of one to 2.4 pixels, each of its halved copies for
//! modules twice as large as the one before.
use crate::multiformat::gray_sample::Frame;
use crate::multiformat::numeric::{f32_i32, f32_isize, f32_usize, i32_f32, isize_f32, usize_f32};
use crate::multiformat::small_symbols::{CELL, Cells, cells};

/// Modules in pixels of the pictures compared, and their turns within a quarter turn.
const MODULES: [f32; 5] = [1., 1.25, 1.55, 1.95, 2.4];
const TURNS: usize = 6;
/// Modules from the middle of a pattern to the light line around it.
const REACH: isize = 4;
/// Distance in pixels at which the surroundings of a core are compared with it, and how
/// far their sums of 3 x 3 pixels lie apart at least.
const BESIDE: usize = 3;
const STANDS_OUT: u16 = 54;
/// Places of a row compared together.
const GROUP: usize = 16;
/// Radii in modules of circles that lie, however the pattern is turned, in its light ring,
/// its dark ring and the line around it.
const CIRCLES: [f32; 3] = [2.1, 3.4, 4.7];
/// Places compared on each circle.
const PLACES: usize = 8;
/// How far the dark ring stands out at least, as a share of the contrast between the core and
/// the light ring: blur leaves next to nothing of it.
const RINGED: f32 = -0.1;
/// Least correlation of the image with a picture on the axes and diagonals of the pattern
/// for every other turn and for the best one, and on all of its modules for that turn and
/// for the best one beside it.
const COARSE: f32 = 0.5;
const SKETCH: f32 = 0.6;
const ROUGH: f32 = 0.55;
const LIKENESS: f32 = 0.65;
/// Least standard deviation of the gray levels of a pattern.
const CONTRAST: f32 = 4.;

/// A finder pattern found by its gray levels.
pub struct GrayFinder {
    /// Module-to-image transform with a corner of the pattern at the origin.
    pub(super) grid: [f32; 8],
    /// Correlation with the picture of a blurred pattern.
    likeness: f32,
}

impl GrayFinder {
    /// The middle of the pattern in the image.
    #[must_use]
    pub fn center(&self) -> [f32; 2] {
        super::map(&self.grid, 3.5, 3.5)
    }
}

/// Copies of an image searched, itself included, and the ones of these searched in the textured
/// cells of the halved copy only: large blurred modules leave no texture there.
const COPIES: usize = 5;
const TEXTURED: usize = 2;
/// Cells along a side from which on their texture counts: it takes neighbors to show.
const LEAST_CELLS: usize = 3;
/// Most patterns returned.
const FINDERS: usize = 1024;

/// The finder patterns of an image, the clearest first. `copies` are
/// the image and its copies at a half, a quarter and so on of its size, with their widths
/// and heights.
#[must_use]
pub fn gray_finders(copies: &[(usize, usize, &[u8])]) -> Vec<GrayFinder> {
    let Some(&(width, height, halved)) = copies.get(1) else {
        return Vec::new();
    };
    let is_small = width.min(height) < LEAST_CELLS * CELL;
    let cells = (!is_small).then(|| cells(halved, width, height, TEXTURE));
    let mut found = Vec::new();
    let beside_edge = Pictures::new(PATCH);
    for (level, &(width, height, gray)) in copies.iter().take(COPIES).enumerate() {
        let levels = Frame {
            gray,
            width,
            height,
        };
        let cells = cells.as_ref().filter(|_| level < TEXTURED);
        search(&levels, 1 << level, cells, &beside_edge, &mut found);
    }
    found.sort_by(|a, b| b.likeness.total_cmp(&a.likeness));
    // One pattern may be found on two copies and at two extremes.
    let mut distinct: Vec<GrayFinder> = Vec::new();
    for finder in found {
        let [x, y] = finder.center();
        let apart = |other: &GrayFinder| {
            let ([u, v], module) = (other.center(), other.grid[0].hypot(other.grid[3]));
            (u - x).hypot(v - y) >= 2. * module
        };
        if distinct.iter().all(apart) {
            distinct.push(finder);
            if distinct.len() == FINDERS {
                break;
            }
        }
    }
    distinct
}

/// Finder patterns whose places are compared, the clearest ones.
const COMPARED: usize = 256;
/// Distance of the patterns of a QR Code in modules, of version 1 to 40 and with modules
/// measured a third too large or too small.
const APART: std::ops::Range<f32> = 10.5..227.;

/// Three finder patterns that lie like those of a QR Code.
pub struct FinderTriple {
    /// Their middles in the image: the one between the two others first, the others clockwise
    /// from it.
    pub centers: [[f32; 2]; 3],
    /// Pixels per module.
    pub module: f32,
}

impl FinderTriple {
    /// Whether the patterns of the `other` group lie alike elsewhere in the image, to within two
    /// modules.
    #[must_use]
    pub fn is_like(&self, other: &Self) -> bool {
        (1..3).all(|i| {
            let off = |axis: usize| {
                let from = |group: &Self| group.centers[i][axis] - group.centers[0][axis];
                from(self) - from(other)
            };
            off(0).hypot(off(1)) < 2. * self.module
        })
    }
}

/// The groups of three `finders` that lie like those of a QR Code, small and square ones
/// first.
#[must_use]
pub fn finder_triples(finders: &[GrayFinder]) -> Vec<FinderTriple> {
    let finders = &finders[..finders.len().min(COMPARED)];
    let modules: Vec<f32> = finders
        .iter()
        .map(|finder| finder.grid[0].hypot(finder.grid[3]))
        .collect();
    let mut found = Vec::new();
    for (i, corner) in finders.iter().enumerate() {
        let middle = corner.center();
        // The other patterns on the axes of this one.
        let beside = (0..finders.len()).filter_map(|j| {
            let to = [0, 1].map(|axis| finders[j].center()[axis] - middle[axis]);
            let far = to[0].hypot(to[1]);
            let module = (modules[i] * modules[j]).sqrt();
            let along = |x: f32, y: f32| (to[0] * x + to[1] * y).abs() / (far * modules[i]);
            let [ax, ay] = [corner.grid[0], corner.grid[3]];
            let fits = j != i
                && APART.contains(&(far / module))
                && (modules[i] / modules[j]).ln().abs() < 0.5
                && along(ax, ay).max(along(-ay, ax)) > 0.93;
            fits.then_some((j, to, far))
        });
        let beside: Vec<_> = beside.collect();
        for &(j, u, across) in &beside {
            for &(k, v, down) in &beside {
                let sine = (u[0] * v[1] - u[1] * v[0]) / (across * down);
                let uneven = (across / down).ln().abs();
                if sine > 0.9 && uneven < 0.4 {
                    let module = (modules[i] * modules[j] * modules[k]).cbrt();
                    let rank = (across + down) * (2. + uneven - sine);
                    let centers = [middle, finders[j].center(), finders[k].center()];
                    found.push((rank, FinderTriple { centers, module }));
                }
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, triple)| triple).collect()
}

/// Gray-level changes of a cell of the halved copy that make it textured.
const TEXTURE: u32 = 50;

/// Adds the patterns on `levels`, an image `scale` times smaller than the scanned one, in
/// the textured `cells` of the halved copy, if given. `beside_edge` are the pictures for [`patch`].
fn search(
    levels: &Frame<'_>,
    scale: usize,
    cells: Option<&Cells>,
    beside_edge: &Pictures,
    found: &mut Vec<GrayFinder>,
) {
    let pictures = Pictures::new(levels.width);
    visit(levels, scale, cells, |middle, core, sign| {
        let [x, y] = middle.map(f32_usize);
        let room = x.min(levels.width - 1 - x);
        let room = room.min(y).min(levels.height - 1 - y);
        let similar = if room < PATCH / 2 {
            let gray = &patch(levels, [x, y]);
            let levels = Frame {
                gray,
                width: PATCH,
                height: PATCH,
            };
            let middle = middle.map(|v| v.fract() + usize_f32(PATCH / 2));
            beside_edge.compare(&levels, middle, core, sign)
        } else {
            pictures.compare(levels, middle, core, sign)
        };
        if let Some((axis, likeness)) = similar {
            let scale = usize_f32(scale);
            let [ax, ay] = axis.map(|v| scale * v);
            let corner = |at: f32, step: f32| scale * at - 3.5 * step;
            let (x, y) = (corner(middle[0], ax - ay), corner(middle[1], ax + ay));
            let grid = [ax, -ay, x, ay, ax, y, 0., 0.];
            found.push(GrayFinder { grid, likeness });
        }
    });
}

/// Side in pixels of a patch, with room for the largest picture.
const PATCH: usize = 35;

/// The gray levels around the pixel (`x`, `y`). The levels on the edge of the image go on
/// beyond it.
fn patch(levels: &Frame<'_>, [x, y]: [usize; 2]) -> [u8; PATCH * PATCH] {
    let mut patch = [0; PATCH * PATCH];
    let half = PATCH / 2;
    let left = half.saturating_sub(x);
    let right = PATCH.min(levels.width + half - x);
    for (row, line) in patch.as_chunks_mut::<PATCH>().0.iter_mut().enumerate() {
        let row = (y + row).saturating_sub(half).min(levels.height - 1);
        let source = &levels.gray[row * levels.width..][..levels.width];
        line[left..right].copy_from_slice(&source[x + left - half..x + right - half]);
        line[..left].fill(source[0]);
        line[right..].fill(source[levels.width - 1]);
    }
    patch
}

/// Calls `found` for the extremes of `levels` in the textured `cells`, or everywhere.
fn visit(
    levels: &Frame<'_>,
    scale: usize,
    cells: Option<&Cells>,
    mut found: impl FnMut([f32; 2], f32, f32),
) {
    let cell = 2 * CELL / scale;
    // Rows and columns of the image without surroundings to compare them with.
    let edge = BESIDE + 1;
    let [across, down] = [levels.width, levels.height].map(|side| side.saturating_sub(edge));
    let mut sums = Vec::new();
    let Some(cells) = cells else {
        if edge < down && edge < across {
            extremes(
                levels,
                &(edge..down),
                &(edge..across),
                &mut sums,
                &mut found,
            );
        }
        return;
    };
    let lines = cells.textured.len() / cells.columns;
    // The last cells go on to the edge.
    let end_of = |cell_end: usize, count: usize, edge: usize| {
        if cell_end == count {
            edge
        } else {
            edge.min(cell_end * cell)
        }
    };
    for (cy, line) in cells.textured.chunks_exact(cells.columns).enumerate() {
        let rows = (cy * cell).max(edge)..end_of(cy + 1, lines, down);
        let mut end = 0;
        for run in line.chunk_by(|a, b| a == b) {
            let start = end;
            end += run.len();
            let columns = (start * cell).max(edge)..end_of(end, cells.columns, across);
            if run[0] && !rows.is_empty() && !columns.is_empty() {
                extremes(levels, &rows, &columns, &mut sums, &mut found);
            }
        }
    }
}

/// Calls `found` with the middle, the gray level and the sign of every place in `rows` and
/// `columns` around which 3 x 3 pixels are darker (with a sign of 1) or lighter (-1) than
/// around the neighbors and than the surroundings on all sides. `sums` is reused between
/// calls.
fn extremes(
    levels: &Frame<'_>,
    rows: &std::ops::Range<usize>,
    columns: &std::ops::Range<usize>,
    sums: &mut Vec<u16>,
    found: &mut impl FnMut([f32; 2], f32, f32),
) {
    let count = columns.len();
    // The columns are compared in groups, so rows are filled up.
    let wide = count.next_multiple_of(GROUP) + 2 * BESIDE;
    let inside = count + 2 * BESIDE;
    sums.clear();
    let mut line = vec![0; inside + 2];
    for y in rows.start - BESIDE..rows.end + BESIDE {
        let row =
            |y: usize| &levels.gray[y * levels.width + columns.start - BESIDE - 1..][..inside + 2];
        let three = row(y - 1).iter().zip(row(y)).zip(row(y + 1));
        for (sum, ((a, b), c)) in line.iter_mut().zip(three) {
            *sum = u16::from(*a) + u16::from(*b) + u16::from(*c);
        }
        let start = sums.len();
        sums.resize(start + wide, 0);
        let three = line.iter().zip(&line[1..]).zip(&line[2..]);
        for (sum, ((a, b), c)) in sums[start..].iter_mut().zip(three) {
            *sum = a + b + c;
        }
    }
    for (j, y) in rows.clone().enumerate() {
        let start = j * wide;
        let line = |row: usize| &sums[start + row * BESIDE * wide..][..wide];
        let lines = [line(0), line(1), line(2)];
        for from in (0..count).step_by(GROUP) {
            let [Some(above), Some(here), Some(below)] =
                lines.map(|line| line[from..].first_chunk::<{ GROUP + 2 * BESIDE }>())
            else {
                break;
            };
            let (near, far) = (BESIDE, 2 * BESIDE);
            let beside = |i: usize| {
                [
                    above[i],
                    above[i + near],
                    above[i + far],
                    here[i],
                    here[i + far],
                    below[i],
                    below[i + near],
                    below[i + far],
                ]
            };
            let low: [u16; GROUP] =
                std::array::from_fn(|i| beside(i).into_iter().fold(u16::MAX, u16::min));
            let high: [u16; GROUP] =
                std::array::from_fn(|i| beside(i).into_iter().fold(0, u16::max));
            let signs: [i8; GROUP] = std::array::from_fn(|i| {
                let middle = here[i + near];
                i8::from(middle + STANDS_OUT <= low[i]) - i8::from(high[i] + STANDS_OUT <= middle)
            });
            if signs == [0; GROUP] {
                continue;
            }
            for (i, &sign) in signs.iter().enumerate().filter(|(_, sign)| **sign != 0) {
                let i = from + i;
                if i >= count {
                    break;
                }
                let at = start + BESIDE * wide + i + BESIDE;
                let level = |at: usize| i32::from(sums[at]) * i32::from(sign);
                let before = [at - wide - 1, at - wide, at - wide + 1, at - 1];
                let after = [at + 1, at + wide - 1, at + wide, at + wide + 1];
                // Of equal neighbors the first one counts.
                if before.iter().all(|&other| level(other) > level(at))
                    && after.iter().all(|&other| level(other) >= level(at))
                {
                    // The bottom of the parabola through the sums on both sides.
                    let middle = |place: usize, step: usize| {
                        let [before, after] =
                            [at - 2 * step, at + 2 * step].map(|at| i32_f32(level(at)));
                        let bend = before + after - 2. * i32_f32(level(at));
                        usize_f32(place) + 0.5 + ((before - after) / bend.max(1.)).clamp(-1., 1.)
                    };
                    found(
                        [middle(columns.start + i, 1), middle(y, wide)],
                        f32::from(sums[at]) / 9.,
                        f32::from(sign),
                    );
                }
            }
        }
    }
}

/// Modules on the axes and diagonals of a pattern.
const LINES: usize = 8 * REACH.cast_unsigned() + 1;
/// Darkness of one in a sketch.
const DARK: f32 = 4096.;

/// Halves of a pixel, along its rows and columns, in which the middle of a pattern lies.
const PHASES: usize = 2;

/// Pictures of a blurred finder pattern and the steps, in pixels of an image, from the pixel
/// at its middle to its parts.
struct Pictures {
    modules: Vec<[isize; 2]>,
    dark: Vec<f32>,
    /// The darkness of the modules on the axes and diagonals, in shares of [`DARK`].
    sketch: [i32; LINES],
    /// For each phase of the rows and of the columns.
    steps: Vec<Steps>,
    /// Pixels between the middle and the farthest part for each of [`MODULES`].
    reach: [usize; MODULES.len()],
}

struct Steps {
    /// Steps to the modules on the axes and diagonals for each turn of each of [`MODULES`].
    lines: Vec<[isize; LINES]>,
    /// Steps to the places on the circles for each of [`MODULES`].
    circles: [[[isize; PLACES]; 3]; MODULES.len()],
}

impl Pictures {
    fn new(width: usize) -> Self {
        let modules: Vec<[isize; 2]> = (-REACH..=REACH)
            .flat_map(|y| (-REACH..=REACH).map(move |x| [x, y]))
            .collect();
        let on_line = |[x, y]: &[isize; 2]| *x == 0 || *y == 0 || x.abs() == y.abs();
        let line: Vec<[isize; 2]> = modules.iter().copied().filter(on_line).collect();
        let steps = (0..PHASES * PHASES).map(|phase| {
            let [down, along] = [phase / PHASES, phase % PHASES]
                .map(|phase| (usize_f32(phase) + 0.5) / usize_f32(PHASES));
            let step = |[x, y]: [f32; 2]| {
                let row = f32_isize((down + y).floor());
                row * width.cast_signed() + f32_isize((along + x).floor())
            };
            let lines = (0..MODULES.len() * TURNS).map(|index| {
                let axis = axis(index);
                std::array::from_fn(|i| step(place(axis, line[i])))
            });
            Steps {
                lines: lines.collect(),
                circles: MODULES.map(|module| {
                    CIRCLES.map(|radius| {
                        std::array::from_fn(|place| {
                            let turn = (usize_f32(place) + 0.25) / usize_f32(PLACES);
                            let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
                            step([radius * module * cos, radius * module * sin])
                        })
                    })
                }),
            }
        });
        let sketch = picture(&line);
        Self {
            dark: picture(&modules),
            sketch: std::array::from_fn(|i| f32_i32((DARK * sketch[i]).round())),
            steps: steps.collect(),
            reach: std::array::from_fn(reach),
            modules,
        }
    }

    /// The first axis of the most similar picture around a place and its likeness; dark
    /// parts are light in the image for a `sign` of -1.
    fn compare(
        &self,
        levels: &Frame<'_>,
        middle: [f32; 2],
        core: f32,
        sign: f32,
    ) -> Option<([f32; 2], f32)> {
        let [x, y] = middle.map(f32_usize);
        let at = y * levels.width + x;
        let [along, down] = middle.map(|v| f32_usize(v.fract() * usize_f32(PHASES)));
        let steps = &self.steps[down * PHASES + along];
        let level = |step: isize| i32::from(levels.gray[at.wrapping_add_signed(step)]);
        let room = x
            .min(y)
            .min(levels.width - 1 - x)
            .min(levels.height - 1 - y);
        let fits = |size: &usize| self.reach.get(*size).is_some_and(|&reach| reach <= room);
        // How far the dark ring stands out, as a share of the contrast to the core.
        let rings = |size: usize| {
            let [inner, ring, outer] = steps.circles[size].map(|steps| {
                let sum: i32 = steps.into_iter().map(level).sum();
                sign * (i32_f32(sum) / usize_f32(PLACES) - core)
            });
            (inner.min(outer) - ring) / inner.midpoint(outer).max(CONTRAST)
        };
        let clearest = |a: &(f32, usize), b: &(f32, usize)| a.0.total_cmp(&b.0);
        let sizes = (0..MODULES.len()).filter(fits);
        let (ringed, size) = sizes.map(|size| (rings(size), size)).max_by(clearest)?;
        if ringed < RINGED {
            return None;
        }
        let sketch = |turn: usize| {
            let levels = steps.lines[size * TURNS + turn].map(level);
            (sign * likeness(&levels, &self.sketch), turn)
        };
        let coarse = (0..TURNS).step_by(2).map(sketch).max_by(clearest)?;
        if coarse.0 < COARSE {
            return None;
        }
        let beside = |turn: usize| [(turn + 1) % TURNS, (turn + TURNS - 1) % TURNS];
        let finer = beside(coarse.1).map(sketch).into_iter();
        let (sketched, turn) = finer.chain([coarse]).max_by(clearest)?;
        if sketched < SKETCH {
            return None;
        }
        let mut levels_there = Vec::with_capacity(self.modules.len());
        let mut full = |(size, turn): (usize, usize)| {
            let axis = axis(size * TURNS + turn);
            levels_there.clear();
            levels_there.extend(self.modules.iter().map(|&at| {
                let [x, y] = place(axis, at);
                bilinear(levels, middle[0] + x - 0.5, middle[1] + y - 0.5)
            }));
            (axis, sign * correlation(&levels_there, &self.dark))
        };
        let first = full((size, turn));
        if first.1 < ROUGH {
            return None;
        }
        let [next, last] = beside(turn);
        let near = [
            (size, next),
            (size, last),
            (size + 1, turn),
            (size.wrapping_sub(1), turn),
        ];
        let near = near
            .into_iter()
            .filter(|(size, _)| fits(size))
            .map(&mut full);
        let best = near.fold(
            first,
            |best, other| if other.1 > best.1 { other } else { best },
        );
        (best.1 >= LIKENESS).then_some(best)
    }
}

/// The gray level between four pixels, `x` and `y` counted from the middle of the first.
fn bilinear(levels: &Frame<'_>, x: f32, y: f32) -> f32 {
    let (column, row) = (f32_usize(x), f32_usize(y));
    let (fx, fy) = (x - usize_f32(column), y - usize_f32(row));
    let pairs = &levels.gray[row * levels.width + column..];
    let between = |a: u8, b: u8, share: f32| f32::from(a) + share * (f32::from(b) - f32::from(a));
    let upper = between(pairs[0], pairs[1], fx);
    let lower = between(pairs[levels.width], pairs[levels.width + 1], fx);
    upper + fy * (lower - upper)
}

/// Pixels between the middle and the farthest part of a pattern of the given size.
fn reach(size: usize) -> usize {
    let corner = isize_f32(REACH) * std::f32::consts::SQRT_2 * MODULES[size];
    f32_usize(corner.ceil()) + 2
}

/// The first axis of the picture `index`: one of [`MODULES`], turned.
fn axis(index: usize) -> [f32; 2] {
    let turn = usize_f32(index % TURNS) / usize_f32(TURNS) * std::f32::consts::FRAC_PI_2;
    let module = MODULES[index / TURNS];
    [module * turn.cos(), module * turn.sin()]
}

/// The place of a module of a pattern with the first axis `axis`, from its middle.
fn place([ax, ay]: [f32; 2], [x, y]: [isize; 2]) -> [f32; 2] {
    let (x, y) = (isize_f32(x), isize_f32(y));
    [x * ax - y * ay, x * ay + y * ax]
}

/// The darkness of a finder pattern blurred by 0.6 modules at `modules`, less its mean and
/// scaled to a length of one.
fn picture(modules: &[[isize; 2]]) -> Vec<f32> {
    // The share of a square `width` modules wide in the blur around a module of a line.
    let share = |width: isize, at: isize| {
        let blur = [(-2, 0.003), (-1, 0.166), (0, 0.662), (1, 0.166), (2, 0.003)];
        let inside = blur
            .iter()
            .filter(|(step, _)| 2 * (at + step).abs() < width);
        inside.map(|(_, share)| share).sum::<f32>()
    };
    let square = |width: isize, [x, y]: [isize; 2]| share(width, x) * share(width, y);
    let dark = modules
        .iter()
        .map(|&at| square(7, at) - square(5, at) + square(3, at));
    let dark: Vec<f32> = dark.collect();
    let mean = dark.iter().sum::<f32>() / usize_f32(dark.len());
    let length = dark.iter().map(|v| (v - mean).powi(2)).sum::<f32>().sqrt();
    dark.into_iter().map(|v| (v - mean) / length).collect()
}

/// How much darker `levels` are where a sketch is: 1 if they follow it exactly.
fn likeness(levels: &[i32; LINES], sketch: &[i32; LINES]) -> f32 {
    let (mut sum, mut squares, mut product) = (0, 0, 0);
    for (level, dark) in levels.iter().zip(sketch) {
        sum += level;
        squares += level * level;
        product += level * dark;
    }
    let [sum, squares, product] = [sum, squares, product].map(i32_f32);
    share(sum, squares, product / DARK, usize_f32(LINES))
}

/// How much darker `levels` are where a `picture` is: 1 if they follow it exactly.
fn correlation(levels: &[f32], picture: &[f32]) -> f32 {
    let (mut sum, mut squares, mut product) = (0., 0., 0.);
    for (level, dark) in levels.iter().zip(picture) {
        sum += level;
        squares += level * level;
        product += level * dark;
    }
    share(sum, squares, product, usize_f32(levels.len()))
}

/// The correlation of `count` levels with a picture from their sums; 0 without contrast.
fn share(sum: f32, squares: f32, product: f32, count: f32) -> f32 {
    let spread = squares - sum * sum / count;
    if spread < count * CONTRAST * CONTRAST {
        return 0.;
    }
    -product / spread.sqrt()
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::{GrayFinder, finder_triples, gray_finders};
    use crate::multiformat::numeric::{f32_u8, usize_f32};

    const SIDE: usize = 160;

    /// A finder pattern with `module` pixels per module, turned by `turn` radians about its
    /// middle at `middle`, `dark` on `light` paper and blurred by about `blur` pixels.
    fn photo(
        module: f32,
        turn: f32,
        middle: [f32; 2],
        [dark, light]: [f32; 2],
        blur: f32,
    ) -> Vec<u8> {
        let (sin, cos) = turn.sin_cos();
        // The mean of 9 x 9 places spread over the pixel and the blur.
        let offsets: Vec<f32> = (0..9)
            .map(|i| (usize_f32(i) - 4.) / 9. * (1. + 3.5 * blur))
            .collect();
        let pixel = |i: usize| {
            let [px, py] = [i % SIDE, i / SIDE].map(|v| usize_f32(v) + 0.5);
            let mut covered = 0.;
            for dy in &offsets {
                for dx in &offsets {
                    let (x, y) = (px + dx - middle[0], py + dy - middle[1]);
                    let from = |v: f32| v.abs() / module;
                    let far = from(x * cos + y * sin).max(from(y * cos - x * sin));
                    covered += f32::from(u8::from(far < 1.5 || (2.5..3.5).contains(&far)));
                }
            }
            f32_u8((light + (dark - light) * covered / 81.).round())
        };
        (0..SIDE * SIDE).map(pixel).collect()
    }

    fn halved(gray: &[u8], side: usize) -> Vec<u8> {
        let half = side / 2;
        let mean = |i: usize| {
            let at = i / half * 2 * side + i % half * 2;
            let four = [at, at + 1, at + side, at + side + 1];
            let sum: u16 = four.into_iter().map(|at| u16::from(gray[at])).sum();
            u8::try_from(sum / 4).unwrap()
        };
        (0..half * half).map(mean).collect()
    }

    fn found(gray: &[u8]) -> Vec<GrayFinder> {
        let half = halved(gray, SIDE);
        let quarter = halved(&half, SIDE / 2);
        let eighth = halved(&quarter, SIDE / 4);
        let copy = |side: usize, gray| (side, side, gray);
        gray_finders(&[
            copy(SIDE, gray),
            copy(SIDE / 2, &half),
            copy(SIDE / 4, &quarter),
            copy(SIDE / 8, &eighth),
        ])
    }

    #[test]
    fn small_faint_and_blurred_finders_of_either_polarity_are_found() {
        let middle = [81.3, 78.6];
        for (module, turn, levels, blur) in [
            (1.5, 0.3, [40., 200.], 0.3),
            (1.8, 0.8, [80., 200.], 0.6),
            (3., 0., [200., 60.], 1.8),
            (4.5, 1.2, [60., 200.], 2.7),
            (8., 0.5, [160., 90.], 4.),
            (16., 0., [150., 200.], 11.),
        ] {
            let finders = found(&photo(module, turn, middle, levels, blur));
            let Some(finder) = finders.first() else {
                panic!("module {module} not found");
            };
            let off = [0, 1].map(|i| (finder.center()[i] - middle[i]).abs());
            assert!(off[0].max(off[1]) < module, "module {module}: {off:?} off");
            let size = finder.grid[0].hypot(finder.grid[3]) / module;
            assert!((0.75..1.35).contains(&size), "module {module}: {size}");
        }
    }

    #[test]
    fn finders_as_near_to_the_edge_as_their_quiet_zone_are_found() {
        let gray = photo(3., 0., [81.6, 78.4], [40., 210.], 1.5);
        // Two modules of paper beside the pattern on the left and above, or on the right
        // and below.
        for (left, top) in [(65, 62), (34, 31)] {
            let crop: Vec<u8> = (top..top + 64)
                .flat_map(|y| &gray[y * SIDE + left..][..64])
                .copied()
                .collect();
            let half = halved(&crop, 64);
            let finders = gray_finders(&[(64, 64, &crop), (32, 32, &half)]);
            let Some(finder) = finders.first() else {
                panic!("not found at {left} {top}");
            };
            let [x, y] = finder.center();
            let off = [x + usize_f32(left) - 81.6, y + usize_f32(top) - 78.4];
            assert!(off[0].hypot(off[1]) < 1.5, "{off:?}");
        }
    }

    #[test]
    fn the_finder_of_a_tightly_cropped_tiny_symbol_is_found() {
        // The place of a Micro QR symbol of 11 modules and its quiet zone.
        const CROP: usize = 20;
        let gray = photo(1.3, 0., [77.2, 77.2], [40., 210.], 0.4);
        let crop: Vec<u8> = (70..70 + CROP)
            .flat_map(|y| &gray[y * SIDE + 70..][..CROP])
            .copied()
            .collect();
        let half = halved(&crop, CROP);
        let finders = gray_finders(&[(CROP, CROP, &crop), (CROP / 2, CROP / 2, &half)]);
        let [x, y] = finders[0].center();
        assert!((x - 7.2).hypot(y - 7.2) < 1., "{x} {y}");
    }

    #[test]
    fn plain_and_striped_places_hold_no_finder() {
        assert!(found(&vec![128; SIDE * SIDE]).is_empty());
        let stripes = |wide: usize| {
            let level = |i: usize| {
                if (i % SIDE / wide).is_multiple_of(2) {
                    60
                } else {
                    200
                }
            };
            (0..SIDE * SIDE).map(level).collect::<Vec<u8>>()
        };
        for wide in [1, 2, 3, 5] {
            assert!(found(&stripes(wide)).is_empty(), "{wide} pixels wide");
        }
        // Dots and rings alone.
        for (inner, outer) in [(0., 5.), (6., 9.)] {
            let level = |i: usize| {
                let [x, y] = [i % SIDE, i / SIDE].map(|v| usize_f32(v) - 80.);
                if (inner..outer).contains(&x.hypot(y)) {
                    60
                } else {
                    200
                }
            };
            let gray: Vec<u8> = (0..SIDE * SIDE).map(level).collect();
            assert!(found(&gray).is_empty(), "{inner} to {outer}");
        }
    }

    /// Finder patterns with their middles and modules, turned by `turn` radians.
    fn placed(finders: &[([f32; 2], f32)], turn: f32) -> Vec<GrayFinder> {
        let place = |&([x, y], module): &([f32; 2], f32)| {
            let (sin, cos) = turn.sin_cos();
            let (ax, ay) = (module * cos, module * sin);
            let corner = [x - 3.5 * (ax - ay), y - 3.5 * (ax + ay)];
            let grid = [ax, -ay, corner[0], ay, ax, corner[1], 0., 0.];
            GrayFinder { grid, likeness: 1. }
        };
        finders.iter().map(place).collect()
    }

    #[test]
    fn three_finders_of_one_symbol_are_grouped_with_the_corner_first() {
        // Those of a symbol of 25 modules, 2 pixels each, in every order.
        let corners = [[50., 40.], [86., 40.], [50., 76.]];
        for order in [[0, 1, 2], [1, 2, 0], [2, 1, 0]] {
            let mut finders = order.map(|i: usize| (corners[i], 2.)).to_vec();
            // One far off their axes and one with other modules.
            finders.push(([120., 95.], 2.));
            finders.push(([110., 40.], 4.));
            let triples = finder_triples(&placed(&finders, 0.));
            assert_eq!(triples.len(), 1);
            for (found, expected) in triples[0].centers.iter().zip(corners) {
                assert!((found[0] - expected[0]).hypot(found[1] - expected[1]) < 0.01);
            }
            assert!((triples[0].module - 2.).abs() < 0.01);
        }
    }

    #[test]
    fn finders_that_do_not_lie_like_those_of_a_symbol_are_not_grouped() {
        for (corners, turn) in [
            // In a row, with sides of unequal length, nearer than in version 1, off the axes.
            ([[50., 40.], [86., 40.], [122., 40.]], 0.),
            ([[50., 40.], [140., 40.], [50., 76.]], 0.),
            ([[50., 40.], [66., 40.], [50., 56.]], 0.),
            ([[50., 40.], [86., 40.], [50., 76.]], 0.6),
        ] {
            let finders = placed(&corners.map(|corner| (corner, 2.)), turn);
            assert!(finder_triples(&finders).is_empty(), "{corners:?} {turn}");
        }
    }

    #[test]
    fn images_smaller_than_a_finder_hold_none() {
        for side in 0..12 {
            let gray: Vec<u8> = (0..side * side)
                .map(|i| if i % 3 == 0 { 0 } else { 255 })
                .collect();
            let copy = (side, side, &gray[..]);
            let half = (side / 2, side / 2, &gray[..]);
            assert!(gray_finders(&[copy, half, (side / 4, side / 4, &gray)]).is_empty());
        }
    }
}
