//! Template-matched re-read of a rectified PDF417 crop.
//!
//! Print gain and blur fill the narrow gaps of a row, so its run lengths stop
//! spelling codewords and the run reader loses whole rows. The start guards still
//! give the left edge, the module width and the blur. The codewords beside them, the
//! left row indicators, tell which row each line shows, and so where every row lies,
//! how many there are and how many columns they have; the end of the lines confirms
//! the columns and gives the right edge. Each codeword is then matched once, as a
//! blurred bar pattern, against the mean of its row's middle lines. The check
//! codewords decide between the best and second best matches.
use super::{accepted_start, metadata};
use crate::Format;
use crate::multiformat::blur::{System, center, dot, interpolate, phi};
use crate::multiformat::pdf_localize::blurred;
use crate::multiformat::pdf417_tables::CODES;
use crate::multiformat::qr::Payload;
use crate::multiformat::{
    Detection, linear, numeric, pdf_localize, reed_prime, refine_run_offsets_into, run_offsets,
    threshold,
};
use std::cell::OnceCell;
use std::collections::BTreeSet;

type Quad = [[f32; 2]; 4];

/// Lines whose start guards give its place and blur.
const GUARD_LINES: usize = 16;
/// Least standard deviation of the gray levels of a codeword.
const LEAST_DEVIATION: f32 = 12.;
/// Lines of a crop that must show the same start guard, and the same end.
const MIN_LINES: usize = 4;
/// Neighbouring rows whose cells are found together.
const GROUP_ROWS: usize = 6;
/// Share of a row's height whose lines are averaged.
const ROW_CORE: f32 = 0.45;
/// Blur from row to row, per blur along the rows. Above one, as the rows beside a row are mixed
/// themselves: their light is taken off a little too small. Chosen on photos, 1 to 1.6 read about
/// as well.
const ROW_BLUR: f32 = 1.4;
/// The median misfit of the row indicators beside the guards of a symbol at most.
const INDICATOR_ERROR: f32 = 0.55;
/// Lines whose row indicators are read at most.
const INDICATOR_LINES: usize = 192;
/// The stop pattern in modules.
const STOP: [u8; 9] = [7, 1, 1, 3, 1, 1, 1, 2, 1];
/// Lines compared with the end of a symbol, and how alike they must be.
const LEVEL_LINES: usize = 16;
const LEAST_END: f32 = 0.3;
/// What the column count of the indicators adds to the likeness.
const COUNTED: f32 = 0.6;
/// How much longer or shorter than its guard tells a symbol may be, as a share of its length: a
/// little, or more if its row indicators agree on the column count, as the modules of a bent or
/// tilted label change their width along the rows.
const SLACK: f32 = 0.035;
const STRETCH: f32 = 0.25;
/// What an end loses of its likeness for the `SLACK`, or a quarter of the `STRETCH`, it is away.
const AWAY: f32 = 0.05;
/// Quarter modules by which the first and the last line may disagree on the end.
const END_TURN: isize = 8;
/// Share of the row indicators that must fit a symbol for its width to be taken from them. In
/// 3,600 crops of drawn symbols that the image cuts, the 8 wrong sizes fitted at most 0.71, most
/// others 0.9. In whole, but creased or damaged symbols, wrong ones fitted up to 0.92.
const AGREED: f32 = 0.8;
/// Different rows that must state each of the three values of the size before the codewords
/// outside the image are counted: fewer stated the wrong sizes of those whole symbols.
const STATING_ROWS: usize = 3;
/// Share of a row that a crop must cut off to be laid out anew.
const MISPLACED: f32 = 0.4;
/// Natural logarithm of the highest chance that a correction is an accident, if the length in
/// front is wrong too. In a damaged symbol it is mostly intact and says nothing: the chance is
/// then up to 929 times as high, 1e-5.
const MOST_CHANCE: f32 = -18.;

/// Left edge and module width of the first start guard on a line.
fn start_guard(pixels: &[u8]) -> Option<(f32, f32)> {
    let bits = threshold(pixels, 0);
    let offsets = run_offsets(&bits);
    let mut widths = Vec::new();
    refine_run_offsets_into(&offsets, pixels, false, &mut widths);
    let first = usize::from(!bits[0]);
    let exact = (first..widths.len().saturating_sub(9))
        .step_by(2)
        .find(|&s| {
            accepted_start(&offsets, s, pixels, false)
                && linear::pattern_error(&widths[s..], &[8, 1, 1, 1, 1, 1, 1, 3]) <= 0.18
        })
        .map(|s| {
            let left = widths[..s].iter().sum::<f32>();
            let module = widths[s..s + 8].iter().sum::<f32>() / 17.;
            // Print gain widens the first bar of the guard by the amount it
            // moves the bar's left edge outwards.
            (left + (widths[s] - 8. * module) / 2., module)
        });
    exact.or_else(|| {
        (first..offsets.len() - 1)
            .step_by(2)
            .find_map(|s| blurred::start(pixels, &offsets, s, blurred::NOISY))
    })
}

fn median(values: &mut [f32]) -> f32 {
    values.sort_by(f32::total_cmp);
    values[values.len() / 2]
}

/// Modules of a codeword and the black one after it.
const MODULES: usize = 18;

/// Every codeword as blurred bars seen through one pixel window. Its darkness is the sum of
/// that of its black modules.
struct Templates {
    /// Window start relative to the whole pixel of the codeword's origin.
    first: isize,
    /// Pixels merged into one sample.
    stride: usize,
    /// Darkness of each black module around its mean, over the samples of the window.
    modules: [Vec<f32>; MODULES],
    /// One over the length of the darkness of each codeword of each cluster.
    scales: Vec<f32>,
}

impl Templates {
    /// Templates for an origin `fraction` pixels right of a pixel edge.
    fn new(fraction: f32, module: f32, blur: f32) -> Self {
        let first = numeric::f32_isize((fraction - module).floor());
        let stride = if module >= 3. { 2 } else { 1 };
        let samples = (numeric::f32_usize((module * 19.).ceil()) + 2).div_ceil(stride);
        let sigma = module * blur;
        let modules: [Vec<f32>; MODULES] = std::array::from_fn(|black| {
            let edge = fraction + numeric::usize_f32(black) * module;
            let mut darkness: Vec<f32> = (0..samples)
                .map(|x| {
                    let center = numeric::isize_f32(first)
                        + numeric::usize_f32(x * stride)
                        + numeric::usize_f32(stride) / 2.;
                    phi((center - edge) / sigma) - phi((center - edge - module) / sigma)
                })
                .collect();
            center(&mut darkness);
            // The window sees a little more than the codeword, which no codeword explains.
            darkness.resize(samples.next_multiple_of(8), 0.);
            darkness
        });
        let products: [[f32; MODULES]; MODULES] =
            std::array::from_fn(|a| std::array::from_fn(|b| dot(&modules[a], &modules[b])));
        let [high, low] = [1, 9].map(|from| sums(&products[from..from + 8]));
        let length = |code: &u32| {
            let [_, _, above, below] = code.to_be_bytes().map(usize::from);
            let black = |m: usize| (code << 1 | 1) >> (MODULES - 1 - m) & 1 == 1;
            let shares = (0..MODULES).map(|m| {
                let share =
                    products[0][m] + high[above][m] + low[below][m] + products[MODULES - 1][m];
                if black(m) { share } else { 0. }
            });
            shares.sum::<f32>().sqrt()
        };
        let scales = CODES.iter().flatten().map(|code| 1. / length(code));
        Self {
            first,
            stride,
            scales: scales.collect(),
            modules,
        }
    }

    /// The codeword of `clusters` most like the gray `level` of a line from `start` on.
    fn best(
        &self,
        level: impl Fn(usize) -> f32,
        width: usize,
        start: isize,
        clusters: std::ops::Range<usize>,
    ) -> Option<Match> {
        let pixel = |at: isize| {
            let at = usize::try_from(at).ok().filter(|&at| at < width);
            at.map_or(255., &level)
        };
        let mut values = vec![0f32; self.modules[0].len()];
        let mut used = 0;
        for (k, value) in values.iter_mut().enumerate() {
            let at = start + (k * self.stride).cast_signed();
            if at >= width.cast_signed() {
                break;
            }
            *value = (0..self.stride)
                .map(|i| pixel(at + i.cast_signed()))
                .sum::<f32>()
                / numeric::usize_f32(self.stride);
            used = k + 1;
        }
        if used < 8 {
            return None;
        }
        let mean = values[..used].iter().sum::<f32>() / numeric::usize_f32(used);
        values[..used].iter_mut().for_each(|v| *v = mean - *v);
        let energy = dot(&values, &values);
        if energy < numeric::usize_f32(used) * LEAST_DEVIATION * LEAST_DEVIATION {
            return None;
        }
        // How much of the gray levels each module explains if it is black. The first one always
        // is, as is the one after the codeword.
        let shares: [[f32; 1]; MODULES] = std::array::from_fn(|m| [dot(&self.modules[m], &values)]);
        let fixed = shares[0][0] + shares[MODULES - 1][0];
        let [high, low] = [1, 9].map(|from| sums(&shares[from..from + 8]));
        let mut best = [(0., 0); 2];
        let range = clusters.start * 929..clusters.end * 929;
        let codes = CODES[clusters].as_flattened();
        for ((index, code), scale) in range.clone().zip(codes).zip(&self.scales[range]) {
            let [_, _, above, below] = code.to_be_bytes().map(usize::from);
            let along = (fixed + high[above][0] + low[below][0]) * scale;
            if along > best[0].0 {
                best = [(along, index), best[0]];
            } else if along > best[1].0 {
                best[1] = (along, index);
            }
        }
        let [(first, index), (second, other)] = best;
        Some(Match {
            error: 1. - first * first / energy,
            cluster: index / 929,
            value: index % 929,
            other: other % 929,
            margin: (first * first - second * second) / numeric::usize_f32(used),
        })
    }
}

/// The sum of the `parts` of every set of eight, the last of which is the lowest bit.
fn sums<const N: usize>(parts: &[[f32; N]]) -> [[f32; N]; 256] {
    let mut sums = [[0.; N]; 256];
    for (bit, part) in parts.iter().rev().enumerate() {
        let (done, next) = sums.split_at_mut(1 << bit);
        for (sum, without) in next.iter_mut().zip(done) {
            *sum = std::array::from_fn(|i| without[i] + part[i]);
        }
    }
    sums
}

/// The codeword most like a place of the image.
#[derive(Clone, Copy)]
struct Match {
    /// The share of the contrast that it leaves unexplained.
    error: f32,
    cluster: usize,
    value: usize,
    /// The second best value, and by how much less of the contrast it explains.
    other: usize,
    margin: f32,
}

/// A straight edge of the symbol: the position `at` row 0 and the drift per row.
#[derive(Clone, Copy)]
struct Edge(f32, f32);

impl Edge {
    fn at(self, y: usize) -> f32 {
        self.0 + self.1 * numeric::usize_f32(y)
    }

    /// Least-squares line through `(row, position)` points, refitted once
    /// without the points more than `tolerance` away from the first fit.
    fn fit(points: &[(usize, f32)], tolerance: f32) -> Option<Self> {
        let line = |points: &[(usize, f32)]| {
            let fit =
                pdf_localize::fit_line(points.iter().map(|&(y, x)| [x, numeric::usize_f32(y)]));
            Self(fit.intercept, fit.slope)
        };
        if points.len() < MIN_LINES {
            return None;
        }
        let rough = line(points);
        let kept: Vec<(usize, f32)> = points
            .iter()
            .copied()
            .filter(|&(y, x)| (x - rough.at(y)).abs() <= tolerance)
            .collect();
        (kept.len() >= MIN_LINES).then(|| line(&kept))
    }
}

struct Layout {
    left: Edge,
    right: Edge,
    /// Modules from the left edge to the right edge.
    length: f32,
    /// Data columns.
    columns: usize,
    /// Right row indicator and full stop pattern, not a compact symbol's single bar.
    full: bool,
}

impl Layout {
    fn module(&self, y: usize) -> f32 {
        (self.right.at(y) - self.left.at(y)) / self.length
    }

    fn origin(&self, y: usize, cell: usize) -> f32 {
        self.left.at(y) + self.module(y) * 17. * numeric::usize_f32(cell + 1)
    }
}

/// Templates for the four quarter-pixel fractions of a cell origin, built on first use.
struct Bank {
    module: f32,
    blur: f32,
    sets: [OnceCell<Templates>; 4],
}

impl Bank {
    fn new(module: f32, blur: f32) -> Self {
        Self {
            module,
            blur,
            sets: Default::default(),
        }
    }

    fn get(&self, quarter: usize) -> &Templates {
        self.sets[quarter].get_or_init(|| {
            Templates::new(numeric::usize_f32(quarter) / 4., self.module, self.blur)
        })
    }
}

/// The middle line of row `r`: `.0[0] + .0[1] * r + .0[2] * r * r`.
#[derive(Clone, Copy)]
struct Middle([f32; 3]);

impl Middle {
    fn at(self, row: usize) -> f32 {
        let row = numeric::usize_f32(row);
        self.0[0] + (self.0[1] + self.0[2] * row) * row
    }
    fn height(self, row: usize) -> f32 {
        self.0[1] + 2. * self.0[2] * numeric::usize_f32(row)
    }

    /// The rows in even steps on which the `points` of the most weight lie, each a row, a line
    /// and its weight, and that weight. It must be a sixth of `total`, and a third of the rows
    /// be seen.
    fn fit(points: &[(usize, f32, f32)], count: usize, total: f32) -> Option<(f32, Self)> {
        let points = points.iter().copied().filter(|p| p.0 < count);
        let points: Vec<[f32; 3]> = points
            .map(|(row, y, weight)| [numeric::usize_f32(row), y, weight])
            .collect();
        let near = |[from, step]: [f32; 2]| {
            let on = move |p: &&[f32; 3]| {
                (from + step * p[0] - p[1]).abs() <= (step.abs() * 0.7).max(1.)
            };
            points.iter().filter(on)
        };
        let half = points.len() / 2;
        let stride = points.len().div_ceil(64).max(1);
        let (weight, line) = [half, half / 2, half / 4]
            .into_iter()
            .flat_map(|apart| points.iter().zip(points.iter().skip(apart)).step_by(stride))
            .filter(|(a, b)| (a[0] - b[0]).abs() > 0.5)
            .map(|(a, b)| {
                let step = (b[1] - a[1]) / (b[0] - a[0]);
                [a[1] - step * a[0], step]
            })
            .filter(|line| line[1].abs() >= 1.)
            .map(|line| (near(line).map(|p| p[2]).sum::<f32>(), line))
            .max_by(|a, b| a.0.total_cmp(&b.0))?;
        if weight * 6. < total {
            return None;
        }
        let mut system = System::<3>::EMPTY;
        let mut rows = [false; 90];
        for &[row, y, _] in near(line) {
            rows[numeric::f32_usize(row)] = true;
            system.add(&[1., row, row * row], y);
        }
        system.matrix[2][2] += system.matrix[0][0] * 20.;
        let middle = Self(system.solve(1e-6, 1e-6)?);
        let seen = rows.iter().filter(|&&seen| seen).count();
        let least = middle.height(0).abs().min(middle.height(count - 1).abs());
        (seen * 3 >= count && seen >= 2 && least >= 1.).then_some((weight, middle))
    }
}

/// What the row indicators of one side tell: the codewords of the lines, and where the rows lie.
struct Indicators {
    /// Index of the last group of three rows, and the correction level and last row of that group.
    upper: usize,
    lower: usize,
    middle: Middle,
    /// The share of the lines that these fit.
    fit: f32,
    /// The share of the lines that spell each column count.
    columns: [f32; 30],
}

impl Indicators {
    /// Row indicators repeat per cluster: the third carries the column count and the others
    /// one value each for the whole symbol. A line that disagrees lies between two rows or
    /// does not belong to the symbol.
    fn new(lines: &[(f32, Match)]) -> Option<Self> {
        let mut votes = [[0f32; 30]; 3];
        for (_, m) in lines {
            votes[m.cluster][m.value % 30] += m.margin;
        }
        let most = |cluster: usize| {
            let votes = votes[cluster];
            let mut values: Vec<usize> = (0..30).filter(|&v| votes[v] > 0.).collect();
            values.sort_by(|&a, &b| votes[b].total_cmp(&votes[a]));
            values.truncate(3);
            values
        };
        let total = lines.iter().map(|(_, m)| m.margin).sum::<f32>();
        let lowers = most(1);
        let told = most(0)
            .into_iter()
            .flat_map(|upper| lowers.iter().map(move |&l| [upper, l]));
        let (on, upper, lower, middle) = told
            .filter_map(|told| {
                let [upper, lower] = told;
                // Some column count must fit them.
                let (count, ..) = (1..=30).find_map(|columns| metadata(upper, lower, columns))?;
                let (on, middle) = Middle::fit(&rows_told(lines, told, 0), count, total)?;
                Some((on, upper, lower, middle))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))?;
        let all = votes[2].iter().sum::<f32>().max(f32::MIN_POSITIVE);
        let columns = votes[2].map(|votes| votes / all);
        Some(Self {
            upper,
            lower,
            middle,
            fit: on / total,
            columns,
        })
    }

    /// The column count, if the lines agree on the size of the symbol.
    fn agreed(&self) -> Option<usize> {
        let mut told = self.columns.iter();
        let columns = told.position(|&share| share > 0.5)? + 1;
        (self.fit > AGREED).then_some(columns)
    }
}

/// The fewest different rows that state one of the three values of a size.
fn stating_rows(lines: &[(f32, Match)], size: [usize; 3]) -> usize {
    let rows = |cluster: usize| {
        let states = |m: &&Match| m.cluster == cluster && m.value % 30 == size[cluster];
        let told = lines.iter().map(|(_, m)| m).filter(states);
        told.map(|m| m.value / 30).collect::<BTreeSet<_>>().len()
    };
    (0..3).map(rows).min().unwrap_or(0)
}

/// The row that each line tells, if its indicator fits the symbol. The indicators of the right
/// side are those of the left side two clusters on, a `turn` of two.
fn rows_told(
    lines: &[(f32, Match)],
    [upper, lower]: [usize; 2],
    turn: usize,
) -> Vec<(usize, f32, f32)> {
    let fits = |m: &Match| match (m.cluster + turn) % 3 {
        0 => m.value % 30 == upper,
        1 => m.value % 30 == lower,
        _ => true,
    };
    let told = lines.iter().filter(|(_, m)| fits(m));
    told.map(|&(y, m)| (m.value / 30 * 3 + m.cluster, y, m.margin))
        .collect()
}

/// The rows of a symbol.
struct Rows {
    count: usize,
    checks: usize,
    /// The middles of the rows at the left and at the right indicator.
    middles: [Middle; 2],
}

impl Rows {
    fn new(crop: &Crop, layout: &Layout, left: &Indicators) -> Option<Self> {
        let (count, _, checks) = metadata(left.upper, left.lower, layout.columns)?;
        let right = layout
            .full
            .then(|| crop.codewords(crop.evenly(), |y| layout.origin(y, layout.columns + 1)));
        let right = right
            .and_then(|lines| {
                let told = rows_told(&lines, [left.upper, left.lower], 2);
                let total = lines.iter().map(|(_, m)| m.margin).sum::<f32>();
                Some(Middle::fit(&told, count, total)?.1)
            })
            .filter(|right| (right.height(0) / left.middle.height(0) - 1.).abs() < 0.3);
        Some(Self {
            count,
            checks,
            middles: [left.middle, right.unwrap_or(left.middle)],
        })
    }

    fn height(&self, row: usize) -> f32 {
        self.middles[0].height(row).abs()
    }

    /// The corners of the symbol, which can lie outside the crop.
    fn outline(&self, layout: &Layout) -> [[f32; 2]; 4] {
        let last = self.count - 1;
        let [[a, d], [b, c]] = self.middles.map(|middle| {
            let from = middle.at(0) - middle.height(0) / 2.;
            let to = middle.at(last) + middle.height(last) / 2.;
            [from.min(to), from.max(to)]
        });
        let corner = |Edge(start, slope): Edge, y: f32| [start + slope * y, y];
        [
            corner(layout.left, a),
            corner(layout.right, b),
            corner(layout.right, c),
            corner(layout.left, d),
        ]
    }

    /// The middle of the codeword at a row and a cell, the left indicator being the first.
    fn middle(&self, layout: &Layout, (row, cell): (usize, usize)) -> [f32; 2] {
        let part = numeric::usize_f32(cell) / numeric::usize_f32(layout.columns + 1);
        let [left, right] = self.middles.map(|middle| middle.at(row));
        let y = left + (right - left) * part;
        let line = numeric::f32_usize(y.max(0.));
        let start = layout.origin(line, cell);
        [start + layout.module(line) * 8.5, y]
    }

    /// The codeword at a row and a cell, the left indicator being the first, seen `moved`
    /// pixels and `sink` rows beside its place.
    fn cell(
        &self,
        crop: &Crop,
        layout: &Layout,
        (row, cell): (usize, usize),
        (moved, sink): (f32, f32),
    ) -> Option<Match> {
        let part = numeric::usize_f32(cell) / numeric::usize_f32(layout.columns + 1);
        let [left, right] = self.middles.map(|middle| middle.at(row));
        let height = self.height(row);
        let middle = left + (right - left) * part + sink * height + 0.5;
        let y = numeric::f32_usize(middle.max(0.)).min(crop.height - 1);
        let cluster = row % 3;
        crop.codeword(
            crop.row(middle, height)?,
            layout.origin(y, cell) + moved,
            cluster..cluster + 1,
        )
    }
}

/// The cells of all rows, without the row indicators.
fn read_cells(crop: &Crop, layout: &Layout, rows: &Rows) -> Vec<Option<Match>> {
    let step = numeric::f32_isize((crop.module * 0.6).round()).clamp(1, 3);
    let offsets = [-2 * step, -step, 0, step, 2 * step];
    let mut cells = vec![None; rows.count * layout.columns];
    let all: Vec<usize> = (0..rows.count).collect();
    for group in all.chunks(GROUP_ROWS) {
        let (mut shift, mut sink) = (0, 0f32);
        for cell in 0..=layout.columns {
            let at = |offset: isize, sink: f32| {
                let moved = numeric::isize_f32(shift + offset) / 4.;
                let found: Vec<Option<Match>> = group
                    .iter()
                    .map(|&row| rows.cell(crop, layout, (row, cell), (moved, sink)))
                    .collect();
                let error = |m: &Option<Match>| m.map_or(1., |m| m.error);
                (found.iter().map(error).sum::<f32>(), found)
            };
            let tried = offsets.map(|offset| (offset, at(offset, sink)));
            let nearest = |a: &(isize, (f32, _)), b: &(isize, (f32, _))| a.1.0.total_cmp(&b.1.0);
            let Some((offset, mut best)) = tried.into_iter().min_by(nearest) else {
                break;
            };
            for tried in [sink - 0.2, sink + 0.2] {
                let other = at(offset, tried);
                if other.0 < best.0 {
                    best = other;
                    sink = tried;
                }
            }
            shift += offset;
            if cell > 0 {
                for (&row, found) in group.iter().zip(best.1) {
                    cells[row * layout.columns + cell - 1] = found;
                }
            }
        }
    }
    cells
}

/// The lines of a crop whose rows run left to right, and where its start guards lie.
struct Crop {
    width: usize,
    height: usize,
    /// Sums of the gray levels above every pixel.
    sums: Vec<f32>,
    /// Left edge of the symbol, as drawn by its start guards.
    left: Edge,
    /// Module width of the guards.
    module: f32,
    bank: Bank,
    /// Lines whose start guard agrees with `left`.
    aligned: Vec<usize>,
    /// Whether the end of the symbol may lie beyond the crop, as at the border of the image.
    open: bool,
    /// How far right of its place a pixel was, per square of its distance from the left edge.
    bend: f32,
}

impl Crop {
    /// The mean gray level of the lines `from..to` at a pixel.
    fn mean(&self, from: usize, to: usize) -> impl Fn(usize) -> f32 {
        let row = |y: usize| &self.sums[y * self.width..][..self.width];
        let (above, below) = (row(from), row(to));
        let count = numeric::usize_f32(to - from);
        move |x| (below[x] - above[x]) / count
    }

    fn line(&self, y: usize) -> Vec<f32> {
        (0..self.width).map(self.mean(y, y + 1)).collect()
    }

    /// The gray level at a pixel of a row of `height` around `middle`, without what blur adds
    /// of the rows beside it.
    fn row(&self, middle: f32, height: f32) -> Option<impl Fn(usize) -> f32> {
        let half = height * ROW_CORE / 2.;
        let core = |middle: f32| {
            let [y, from, to] = [middle, (middle - half).round(), (middle + half).round()]
                .map(|y| numeric::f32_usize(y.max(0.)));
            let (from, to) = if to > from { (from, to) } else { (y, y + 1) };
            (to <= self.height).then(|| self.mean(from, to))
        };
        let own = core(middle)?;
        let beside = [middle - height, middle + height];
        let beside = beside.map(|middle| (middle >= half).then(|| core(middle))?);
        let blur = self.bank.blur * self.module * ROW_BLUR;
        let part = |y: f32| phi((y * half - height / 2.) / blur) / 3.;
        let share = part(-0.7) + part(0.) + part(0.7);
        Some(move |x| {
            let beside = beside.iter().flatten().map(|level| level(x));
            own(x) - share * beside.sum::<f32>()
        })
    }

    /// The best of `clusters` at an `origin` on a line of this gray `level`.
    fn codeword(
        &self,
        level: impl Fn(usize) -> f32,
        origin: f32,
        clusters: std::ops::Range<usize>,
    ) -> Option<Match> {
        let at = numeric::f32_isize((origin * 4.).round());
        let set = self
            .bank
            .get(usize::try_from(at.rem_euclid(4)).unwrap_or(0));
        set.best(level, self.width, at.div_euclid(4) + set.first, clusters)
    }

    /// The codewords at an `origin` on `lines`, with the line.
    fn codewords(
        &self,
        lines: impl Iterator<Item = usize>,
        origin: impl Fn(usize) -> f32,
    ) -> Vec<(f32, Match)> {
        lines
            .filter_map(|y| {
                let found = self.codeword(self.mean(y, y + 1), origin(y), 0..3);
                Some((numeric::usize_f32(y), found?))
            })
            .collect()
    }

    fn evenly(&self) -> impl Iterator<Item = usize> {
        (0..self.height).step_by(self.height.div_ceil(INDICATOR_LINES))
    }

    /// The left row indicators, if most of the guards have a codeword beside them.
    fn indicators(&self) -> Option<Vec<(f32, Match)>> {
        let origin = |y: usize| self.left.at(y) + self.module * 17.;
        let guards = self.aligned.iter().copied();
        let guards = guards.step_by(self.aligned.len().div_ceil(GUARD_LINES));
        let mut errors: Vec<f32> = self
            .codewords(guards, origin)
            .iter()
            .map(|(_, m)| m.error)
            .collect();
        let codeword = errors.len() >= MIN_LINES && median(&mut errors) <= INDICATOR_ERROR;
        codeword.then(|| self.codewords(self.evenly(), origin))
    }

    fn new(gray: &[u8], w: usize, h: usize, mirrored: bool) -> Option<Self> {
        let mut pixels = gray.to_vec();
        if mirrored {
            pixels.chunks_exact_mut(w).for_each(<[u8]>::reverse);
        }
        let lines: Vec<&[u8]> = pixels.chunks_exact(w).take(h).collect();
        let starts: Vec<(usize, f32, f32)> = lines
            .iter()
            .enumerate()
            .filter_map(|(y, line)| start_guard(line).map(|(left, module)| (y, left, module)))
            .collect();
        if starts.len() < MIN_LINES {
            return None;
        }
        let module = median(&mut starts.iter().map(|s| s.2).collect::<Vec<_>>());
        let alike = |m: f32| (m / module - 1.).abs() < 0.08;
        let points: Vec<(usize, f32)> = starts
            .iter()
            .filter(|s| alike(s.2))
            .map(|s| (s.0, s.1))
            .collect();
        let left = Edge::fit(&points, module)?;
        let aligned: Vec<usize> = starts
            .iter()
            .filter(|s| (s.1 - left.at(s.0)).abs() < module && alike(s.2))
            .map(|s| s.0)
            .collect();
        if aligned.len() < MIN_LINES {
            return None;
        }
        // The mean of some lines tells the guard's edge, module width and blur best.
        let guards = aligned.iter().step_by(aligned.len().div_ceil(GUARD_LINES));
        let guards: Vec<(f32, Vec<f32>)> = guards
            .map(|&y| (left.at(y), lines[y].iter().map(|&v| f32::from(v)).collect()))
            .collect();
        let [shift, scale, blur] = blurred::fit(|along| {
            let levels = guards.iter();
            let levels = levels.map(|(left, line)| interpolate(line, left + along * module - 0.5));
            levels.sum()
        });
        let left = Edge(left.0 + shift * module, left.1);
        let module = module * scale;
        let mut sums = vec![0.; (h + 1) * w];
        for (y, line) in lines.iter().enumerate() {
            for (x, &level) in line.iter().enumerate() {
                sums[(y + 1) * w + x] = sums[y * w + x] + f32::from(level);
            }
        }
        Some(Self {
            width: w,
            height: h,
            sums,
            left,
            module,
            bank: Bank::new(module, blur),
            aligned,
            open: false,
            bend: 0.,
        })
    }

    /// Where a place of these lines was before they were made even.
    fn before(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let along = (x - self.left.0 - self.left.1 * y).max(0.);
        [x + self.bend * along * along, y]
    }

    /// The crop with modules as wide as those of the guard all along the rows of a symbol of
    /// `length` modules, which are a share of `wider` than that on average.
    fn even(mut self, length: f32, wider: f32) -> Self {
        let length = self.module * length;
        self.bend = wider / length;
        // Rows of narrower modules become longer than the crop.
        let left = self.left.at(0).max(self.left.at(self.height - 1));
        let right = numeric::f32_usize((left + length + 4. * self.module).max(0.));
        let width = self.width.max(right);
        let mut sums = vec![0.; width * (self.height + 1)];
        for y in 0..self.height {
            let line = self.line(y);
            for x in 0..width {
                let place = [numeric::usize_f32(x) + 0.5, numeric::usize_f32(y)];
                let level = interpolate(&line, self.before(place)[0] - 0.5);
                sums[(y + 1) * width + x] = sums[y * width + x] + level;
            }
        }
        Self {
            width,
            sums,
            ..self
        }
    }

    /// The column count and right edge of a full or Compact symbol that fit the crop best:
    /// where the lines look most like the end of such a symbol, in a straight line. If they do
    /// not where the row indicators agree on it, the symbol ends beyond the crop.
    fn layout(&self, left: &Indicators) -> Option<Layout> {
        let stride = self.aligned.len().div_ceil(LEVEL_LINES);
        let lines: Vec<usize> = self.aligned.iter().step_by(stride).copied().collect();
        let ends = [true, false].map(|full| self.end(&lines, full, left));
        let best = |a: (f32, Layout), b: (f32, Layout)| if b.0 > a.0 { b } else { a };
        let found = ends.into_iter().flatten().reduce(best).map(|end| end.1);
        let Some(columns) = left.agreed() else {
            return found;
        };
        let length = 17. * numeric::usize_f32(columns + 4) + 1.;
        let Edge(start, slope) = self.left;
        found
            .filter(|found| found.columns == columns)
            .or(Some(Layout {
                left: self.left,
                right: Edge(start + self.module * length, slope),
                length,
                columns,
                full: true,
            }))
    }

    /// The best end of a `full` or Compact symbol, and how well it fits.
    fn end(&self, lines: &[usize], full: bool, left: &Indicators) -> Option<(f32, Layout)> {
        let end = End::new(if full { &STOP } else { &[1] }, self.bank.blur);
        let levels: Vec<Vec<f32>> = lines.iter().map(|&y| self.line(y)).collect();
        let (first, last) = (lines[0], *lines.last()?);
        let distance = numeric::usize_f32((last - first).max(1));
        let mut found: Option<(f32, Layout)> = None;
        for columns in 1..=30 {
            if metadata(left.upper, left.lower, columns).is_none() {
                continue;
            }
            let length = 17. * numeric::usize_f32(columns + if full { 4 } else { 2 }) + 1.;
            let near = (length * SLACK * 4.).clamp(4., 16.);
            let told = !self.open && left.columns[columns - 1] > 0.5;
            let (slack, far) = if told {
                (length * STRETCH * 4., near.max(length * STRETCH))
            } else {
                (near, near)
            };
            let slack = numeric::f32_isize(slack);
            // The right edge on a line, `shift` quarter modules beside its place.
            let right = |y: usize, shift: isize| {
                self.left.at(y) + self.module * (length + numeric::isize_f32(shift) / 4.)
            };
            if right(first, -slack).min(right(last, -slack)) > numeric::usize_f32(self.width) {
                continue;
            }
            let alike = |(&y, line): (&usize, &Vec<f32>)| -> Vec<f32> {
                let level = |at: f32| interpolate(line, at - 0.5);
                (-slack..=slack)
                    .map(|shift| {
                        // The bars at the end are as much wider again as those before them.
                        let wider = numeric::isize_f32(shift) / 2. / length;
                        let module = self.module * (1. + wider);
                        end.alike(|along| level(right(y, shift) + along * module))
                    })
                    .collect()
            };
            let alike: Vec<Vec<f32>> = lines.iter().zip(&levels).map(alike).collect();
            let shifts = (-slack..=slack).flat_map(|top| {
                let bottoms = (top - END_TURN).max(-slack)..=(top + END_TURN).min(slack);
                bottoms.map(move |bottom| (top, bottom))
            });
            for (top, bottom) in shifts {
                let at = |y: usize| {
                    let part = numeric::usize_f32(y - first) / distance;
                    let shift = numeric::isize_f32(top) + numeric::isize_f32(bottom - top) * part;
                    (slack + numeric::f32_isize(shift.round())).cast_unsigned()
                };
                let sum: f32 = lines.iter().zip(&alike).map(|(&y, line)| line[at(y)]).sum();
                // Without an end in sight, the guard tells where it lies.
                let away = numeric::isize_f32(top.abs() + bottom.abs());
                let alike = sum / numeric::usize_f32(lines.len()) - away / far * AWAY;
                let score = alike.max(0.) + COUNTED * left.columns[columns - 1];
                if (alike < LEAST_END && away > 0.)
                    || score < LEAST_END
                    || found.as_ref().is_some_and(|best| score <= best.0)
                {
                    continue;
                }
                let slope = (right(last, bottom) - right(first, top)) / distance;
                let start = right(first, top) - slope * numeric::usize_f32(first);
                let layout = Layout {
                    left: self.left,
                    right: Edge(start, slope),
                    length,
                    columns,
                    full,
                };
                found = Some((score, layout));
            }
        }
        found
    }
}

/// The end of a symbol, seen from two modules after it back to before its last bars.
struct End {
    /// Darkness every half module, around its mean and of length one.
    profile: Vec<f32>,
}

impl End {
    fn new(bars: &[u8], blur: f32) -> Self {
        let modules: f32 = bars.iter().copied().map(f32::from).sum();
        let codeword = if bars.len() == 1 { 12 } else { 0 };
        let count = numeric::f32_usize(modules * 2.) + 10 + codeword;
        let mut profile: Vec<f32> = (0..count)
            .map(|i| {
                let place = Self::place(i);
                let mut end = -modules;
                // The codeword before the bars, half dark but for the space at its end.
                let mut darkness =
                    0.5 * (phi((place - end + 16.) / blur) - phi((place - end + 1.5) / blur));
                for (k, &width) in bars.iter().enumerate() {
                    let from = end;
                    end += f32::from(width);
                    if k % 2 == 0 {
                        darkness += phi((place - from) / blur) - phi((place - end) / blur);
                    }
                }
                darkness
            })
            .collect();
        let length = center(&mut profile);
        for value in &mut profile {
            *value /= length;
        }
        Self { profile }
    }
    /// Modules from the right edge of the symbol.
    fn place(i: usize) -> f32 {
        3.25 - numeric::usize_f32(i) / 2.
    }
    fn alike(&self, level: impl Fn(f32) -> f32) -> f32 {
        let mut darkness: Vec<f32> = (0..self.profile.len())
            .map(|i| -level(Self::place(i)))
            .collect();
        let contrast = center(&mut darkness);
        let count = numeric::usize_f32(darkness.len());
        dot(&self.profile, &darkness) / contrast.max(LEAST_DEVIATION * count.sqrt())
    }
}

/// The codewords after correction, and how many were wrong.
fn correct(cells: &[Option<Match>], ecc: usize) -> Option<(Vec<usize>, usize)> {
    let count = cells.len();
    let erased: Vec<usize> = (0..count).filter(|&i| cells[i].is_none()).collect();
    let code: Vec<usize> = cells.iter().map(|m| m.map_or(0, |m| m.value)).collect();
    // Garbage can be corrected too: with one more codeword to choose per error, but
    // against one equation per check codeword, and one for the length in front.
    let trusted = |corrected: usize, erased: usize, tries: usize| {
        let errors = corrected.saturating_sub(erased);
        let places: f32 = (0..errors)
            .map(|i| (numeric::usize_f32(count - i) / numeric::usize_f32(i + 1)).ln())
            .sum();
        let free = numeric::usize_f32((ecc + 1).saturating_sub(errors + erased));
        places + numeric::usize_f32(tries).ln() - free * 929_f32.ln() <= MOST_CHANCE
    };
    let mut order: Vec<(f32, usize)> = cells
        .iter()
        .enumerate()
        .filter_map(|(i, m)| m.map(|m| (m.margin, i)))
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut tries = 0;
    let mut attempt = |mut code: Vec<usize>, erased: &[usize]| {
        tries += 1;
        let n = reed_prime::correct(&mut code, ecc, erased)?;
        (trusted(n, erased.len(), tries) && code[0] == count - ecc).then_some((code, n))
    };
    // The second best codewords of the least certain cells, in the order of their sums.
    let unsure = &order[..order.len().min(8)];
    let mut swaps: Vec<(f32, usize)> = (0..1usize << unsure.len())
        .filter(|set| set.count_ones() <= 3)
        .map(|set| {
            let chosen = unsure.iter().enumerate().filter(|(i, _)| set >> i & 1 == 1);
            (chosen.map(|(_, m)| m.0).sum(), set)
        })
        .collect();
    swaps.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Beside many check codewords, one better codeword hardly counts.
    let most = if ecc > 16 { 1 } else { 48 };
    for (_, set) in swaps.into_iter().take(most) {
        let mut code = code.clone();
        for (_, &(_, i)) in unsure.iter().enumerate().filter(|(i, _)| set >> i & 1 == 1) {
            code[i] = cells[i].map_or(0, |m| m.other);
        }
        if let Some(read) = attempt(code, &erased) {
            return Some(read);
        }
    }
    let room = ecc.saturating_sub(erased.len());
    for extra in (1..=12)
        .map(|i| (room * i / 12).max(1))
        .filter(|&n| n <= room)
    {
        let mut all = erased.clone();
        all.extend(order.iter().take(extra).map(|m| m.1));
        let mut code = code.clone();
        for &i in &all {
            code[i] = 0;
        }
        if let Some(read) = attempt(code, &all) {
            return Some(read);
        }
    }
    None
}

/// An unread symbol that shows its row indicators, but not all of itself, with its corners in
/// the crop.
pub(super) enum Partial {
    /// The crop cuts off rows.
    CutOff(Quad),
    /// The image shows too few codewords: the check codewords cannot replace the others.
    Incomplete(Quad),
}

/// Template-matched read of a rectified crop whose rows run from left to right, or from right
/// to left if `mirrored`; the image has the places of the crop that are `shown`. Crops with
/// the row indicators of a symbol count against the reads `allowed`. The symbol may end beyond
/// an `open` crop.
pub(super) fn read(
    gray: &[u8],
    (w, h): (usize, usize),
    [mirrored, open]: [bool; 2],
    shown: impl Fn([f32; 2]) -> bool,
    allowed: &mut usize,
) -> Option<Result<Detection, Partial>> {
    if *allowed == 0 {
        return None;
    }
    let mut crop = Crop::new(gray, w, h, mirrored)?;
    crop.open = open;
    let lines = crop.indicators()?;
    let left = Indicators::new(&lines)?;
    *allowed -= 1;
    let mut layout = crop.layout(&left)?;
    let wider = layout.module(h / 2) / crop.module - 1.;
    if wider.abs() > SLACK {
        crop = crop.even(layout.length, wider);
        layout = crop.layout(&left)?;
    }
    let rows = Rows::new(&crop, &layout, &left)?;
    let place = |at: [f32; 2]| {
        let [x, y] = crop.before(at);
        let turned = numeric::usize_f32(w) - x;
        [if mirrored { turned } else { x }, y]
    };
    let mut polygon = rows.outline(&layout).map(place);
    if mirrored {
        polygon = [1, 0, 3, 2].map(|corner| polygon[corner]);
    }
    let all = (0..rows.count).flat_map(|row| (1..=layout.columns).map(move |cell| (row, cell)));
    // A strip of a row tells its codewords.
    let missing = all.filter(|&at| {
        let [x, y] = rows.middle(&layout, at);
        let half = rows.height(at.0) / 2.;
        ![y - half, y + half].iter().any(|&y| shown(place([x, y])))
    });
    if let Some(columns) = left.agreed()
        && stating_rows(&lines, [left.upper, left.lower, columns - 1]) >= STATING_ROWS
        && missing.count() > rows.checks
    {
        return Some(Err(Partial::Incomplete(polygon)));
    }
    let cells = read_cells(&crop, &layout, &rows);
    let read = correct(&cells, rows.checks).and_then(|(code, corrected)| {
        let read = super::parse_payload(&code)?;
        super::reported(Format::Pdf417, Payload { corrected, ..read })
    });
    let Some((format, read)) = read else {
        let most = rows.height(0) * MISPLACED;
        let bottom = numeric::usize_f32(h);
        let cut = polygon.iter().any(|&[_, y]| y < -most || y > bottom + most);
        let margin = crop.module * 2.;
        for (corner, margin) in polygon.iter_mut().zip([-margin, margin, margin, -margin]) {
            corner[0] += margin;
        }
        return cut.then_some(Err(Partial::CutOff(polygon)));
    };
    let support = rows.count * 2;
    Some(Ok(Detection::from_payload(format, read, polygon, support)))
}

#[cfg(test)]
pub(super) mod tests {
    use super::{Edge, MIN_LINES, Match, Middle, correct};
    use crate::multiformat::blur::phi;
    use crate::multiformat::numeric::{f32_u8, f32_usize, usize_f32};
    use crate::multiformat::pdf417::Row;
    use crate::multiformat::pdf417_tables::CODES;
    use crate::multiformat::reed_prime;

    const ROWS: usize = 9;
    const COLUMNS: usize = 4;
    const LEVEL: usize = 1;
    pub(in crate::multiformat::pdf417) const TEXT: &str = "TAPIRSCAN GRID TESTS";

    /// Data codewords of `TEXT` in text compaction, padded, followed by the check codewords.
    fn codewords() -> Vec<usize> {
        let checks = 2 << LEVEL;
        let letters: Vec<usize> = TEXT
            .bytes()
            .map(|b| if b == b' ' { 26 } else { usize::from(b - b'A') })
            .collect();
        let mut code = vec![0];
        code.extend(letters.chunks(2).map(|pair| pair[0] * 30 + pair[1]));
        code.resize(ROWS * COLUMNS - checks, 900);
        code[0] = code.len();
        // Remainder of the data polynomial modulo the product of (x - 3^i).
        let mut generator = vec![1usize];
        let mut root = 1;
        for _ in 0..checks {
            root = root * 3 % 929;
            let mut next = vec![0; generator.len() + 1];
            for (i, &c) in generator.iter().enumerate() {
                next[i] = (next[i] + c) % 929;
                next[i + 1] = (next[i + 1] + 929 - c * root % 929) % 929;
            }
            generator = next;
        }
        let mut remainder = vec![0usize; checks];
        for &d in &code {
            let factor = (d + remainder[0]) % 929;
            remainder.rotate_left(1);
            remainder[checks - 1] = 0;
            for (r, &g) in remainder.iter_mut().zip(&generator[1..]) {
                *r = (*r + 929 - factor * g % 929) % 929;
            }
        }
        code.extend(remainder.iter().map(|&r| (929 - r) % 929));
        code
    }

    /// The left and right row indicators of a row of a symbol with `columns`.
    fn indicators(row: usize, columns: usize) -> (usize, usize) {
        let last = ROWS * COLUMNS / columns - 1;
        let base = row / 3 * 30;
        let upper = last / 3;
        let lower = LEVEL * 3 + last % 3;
        match row % 3 {
            0 => (base + upper, base + columns - 1),
            1 => (base + lower, base + upper),
            _ => (base + columns - 1, base + lower),
        }
    }

    /// The rows of the symbol as lines that show all of them.
    pub(in crate::multiformat::pdf417) fn symbol_rows() -> Vec<Row> {
        let code = codewords();
        let rows = code.chunks(COLUMNS).enumerate();
        rows.map(|(row, values)| Row {
            left: Some(indicators(row, COLUMNS).0),
            right: Some(indicators(row, COLUMNS).1),
            cluster: row % 3,
            values: values.iter().copied().map(Some).collect(),
            x0: 0.,
            x1: 100.,
            y: usize_f32(row),
        })
        .collect()
    }

    /// Dark and light run widths, in modules, of every row.
    fn rows(full: bool, columns: usize) -> Vec<Vec<usize>> {
        let code = codewords();
        let rows = code.chunks(columns).enumerate();
        rows.map(|(row, code)| {
            let cluster = row % 3;
            let (left, right) = indicators(row, columns);
            let mut values = vec![left];
            values.extend_from_slice(code);
            if full {
                values.push(right);
            }
            let mut runs = vec![8, 1, 1, 1, 1, 1, 1, 3];
            for value in values {
                let pattern = CODES[cluster][value];
                let mut previous = true;
                let mut width = 0;
                for bit in (0..17).rev().map(|shift| (pattern >> shift) & 1 == 1) {
                    if bit == previous {
                        width += 1;
                    } else {
                        runs.push(width);
                        previous = bit;
                        width = 1;
                    }
                }
                runs.push(width);
            }
            runs.extend_from_slice(if full {
                &[7, 1, 1, 3, 1, 1, 1, 2, 1]
            } else {
                &[1]
            });
            runs
        })
        .collect()
    }

    /// Blurred rendering at `module` pixels per module and eight lines per row.
    pub(in crate::multiformat::pdf417) fn render(
        full: bool,
        module: f32,
        blur: f32,
    ) -> (Vec<u8>, usize, usize) {
        render_wide(full, COLUMNS, module, blur)
    }

    /// The same codewords in rows of `columns`.
    pub(in crate::multiformat::pdf417) fn render_wide(
        full: bool,
        columns: usize,
        module: f32,
        blur: f32,
    ) -> (Vec<u8>, usize, usize) {
        let quiet = 10. * module;
        let rows = rows(full, columns);
        let modules: usize = rows[0].iter().sum();
        let width = f32_usize((quiet * 2. + module * usize_f32(modules)).ceil());
        let lines = 8 * ROWS / rows.len();
        let height = 8 * ROWS + 16;
        let mut pixels = vec![255u8; width * height];
        for (row, runs) in rows.iter().enumerate() {
            let mut edges = vec![quiet];
            for &run in runs {
                edges.push(edges.last().unwrap() + module * usize_f32(run));
            }
            let line: Vec<u8> = (0..width)
                .map(|x| {
                    let center = usize_f32(x) + 0.5;
                    let dark: f32 = edges
                        .chunks(2)
                        .filter(|pair| pair.len() == 2)
                        .map(|pair| phi((center - pair[0]) / blur) - phi((center - pair[1]) / blur))
                        .sum();
                    f32_u8(255. - 200. * dark.clamp(0., 1.))
                })
                .collect();
            for y in 0..lines {
                let at = (8 + row * lines + y) * width;
                pixels[at..at + width].copy_from_slice(&line);
            }
        }
        (pixels, width, height)
    }

    /// The text read from a crop.
    fn read(pixels: &[u8], width: usize, height: usize) -> Option<String> {
        let found = super::read(pixels, (width, height), [false; 2], |_| true, &mut 9)?;
        found.ok().map(|read| read.text)
    }

    #[test]
    fn the_test_symbol_is_a_valid_codeword_set() {
        let mut code = codewords();
        assert_eq!(reed_prime::correct(&mut code, 2 << LEVEL, &[]), Some(0));
    }

    #[test]
    fn blurred_compact_and_full_symbols_are_matched_cell_by_cell() {
        for full in [false, true] {
            for module in [2.5, 3.8] {
                let (pixels, width, height) = render(full, module, module * 0.45);
                let text = read(&pixels, width, height);
                assert_eq!(text.as_deref(), Some(TEXT), "full {full} module {module}");
            }
        }
    }

    #[test]
    fn a_mirrored_crop_reads_the_same_symbol() {
        let (mut pixels, width, height) = render(false, 3.8, 1.7);
        for line in pixels.chunks_mut(width) {
            line.reverse();
        }
        let read = super::read(&pixels, (width, height), [true, false], |_| true, &mut 9);
        assert_eq!(read.unwrap().ok().unwrap().text, TEXT);
    }

    #[test]
    fn cells_are_followed_through_a_bend_between_the_straight_ends_of_the_rows() {
        let (pixels, width, height) = render(true, 3., 1.8);
        let turn = std::f32::consts::PI / usize_f32(width);
        let bent: Vec<u8> = (0..width * height)
            .map(|i| {
                let x = usize_f32(i % width);
                let from = f32_usize((x + 0.5 + 3. * (x * turn).sin()).max(0.));
                pixels[i / width * width + from.min(width - 1)]
            })
            .collect();
        assert_eq!(read(&bent, width, height).as_deref(), Some(TEXT));
    }

    /// The `pixels` of a line or column at the places that `from` gives.
    fn moved(pixels: &[u8], width: usize, count: usize, from: impl Fn(f32) -> f32) -> Vec<u8> {
        let places: Vec<usize> = (0..count)
            .map(|x| f32_usize(from(usize_f32(x) + 0.5).max(0.)))
            .collect();
        let line = |line: &[u8]| -> Vec<u8> {
            places
                .iter()
                .map(|&x| line.get(x).copied().unwrap_or(255))
                .collect()
        };
        pixels.chunks(width).flat_map(line).collect()
    }

    #[test]
    fn modules_that_grow_or_shrink_along_the_rows_are_made_even() {
        for (full, columns, share) in [
            (true, COLUMNS, -0.1),
            (true, COLUMNS, 0.15),
            (false, 12, -0.15),
            (true, 12, -0.12),
            (true, 12, 0.2),
        ] {
            let (pixels, width, height) = render_wide(full, columns, 3., 1.2);
            let length = usize_f32(width) - 60.;
            // The last column is `share` further from the first than the start guard tells.
            let count = f32_usize(length * (1. + share)) + 60;
            let from = |x: f32| {
                let along = ((x - 30.) / length).max(0.);
                x + length * (((1. + 4. * share * along).sqrt() - 1.) / (2. * share) - along)
            };
            let bent = moved(&pixels, width, count, from);
            let read = super::read(&bent, (count, height), [false; 2], |_| true, &mut 1)
                .unwrap()
                .ok()
                .unwrap();
            assert_eq!(read.text, TEXT);
            let right = read.polygon[1][0] - usize_f32(count - 30);
            assert!(right.abs() < 4., "{columns} {share} {right}");
        }
    }

    #[test]
    fn a_symbol_whose_end_is_cut_off_is_read_as_long_as_its_guard_tells() {
        let (pixels, width, height) = render_wide(true, 6, 3., 1.2);
        // Without the stop pattern, then without half of the row indicators before it.
        for lost in [18, 28] {
            let cut = width - 30 - lost * 3;
            let line = |line: &[u8]| line[..cut].to_vec();
            let pixels: Vec<u8> = pixels.chunks(width).flat_map(line).collect();
            let read =
                super::read(&pixels, (cut, height), [false, true], |_| true, &mut 1).unwrap();
            assert_eq!(read.ok().unwrap().text, TEXT);
        }
    }

    #[test]
    fn low_rows_are_read_without_the_light_of_the_rows_beside_them() {
        let (pixels, width, height) = render(true, 3., 1.8);
        // Rows of four lines, each line blurred with those within a row of it.
        let low: Vec<&[u8]> = pixels.chunks(width).step_by(2).collect();
        let weights: Vec<f32> = (0..9)
            .map(|i| phi((usize_f32(i) - 3.5) / 1.9) - phi((usize_f32(i) - 4.5) / 1.9))
            .collect();
        let line = |y: usize| {
            let low = &low;
            let weights = &weights;
            (0..width).map(move |x| {
                let level = |(i, weight): (usize, &f32)| {
                    let line = low.get((y + i).wrapping_sub(4));
                    weight * line.map_or(255., |line| f32::from(line[x]))
                };
                f32_u8(weights.iter().enumerate().map(level).sum())
            })
        };
        let height = height / 2;
        let blurred: Vec<u8> = (0..height).flat_map(line).collect();
        assert_eq!(read(&blurred, width, height).as_deref(), Some(TEXT));
    }

    #[test]
    fn cells_under_glare_are_missing_not_wrong() {
        // Four check codewords repair two missing cells, but guesses with two wrong ones
        // could be an accident.
        let (mut pixels, width, height) = render(true, 3., 1.);
        for (row, cell) in [(3, 1), (6, 2)] {
            let left = 30 + 3 * 17 * (cell + 1);
            for line in pixels.chunks_mut(width).skip(8 + row * 8).take(8) {
                line[left - 3..left + 54].fill(255);
            }
        }
        assert_eq!(read(&pixels, width, height).as_deref(), Some(TEXT));
    }

    #[test]
    fn a_blank_crop_reads_nothing_and_does_not_count() {
        let mut allowed = 1;
        let blank = vec![200; 300 * 60];
        assert!(super::read(&blank, (300, 60), [false; 2], |_| true, &mut allowed).is_none());
        assert_eq!(allowed, 1);
    }

    #[test]
    fn a_symbol_that_leaves_the_image_is_as_wide_as_its_row_indicators_tell() {
        let (pixels, width, height) = render(true, 3., 1.);
        // Without the last two columns of data, the right row indicators and the stop pattern.
        let cut = width - 30 - (17 * 3 + 18) * 3;
        let line = |line: &[u8]| line[..cut].to_vec();
        let pixels: Vec<u8> = pixels.chunks(width).flat_map(line).collect();
        let shown = |[x, _]: [f32; 2]| x < usize_f32(cut);
        let read = super::read(&pixels, (cut, height), [false, true], shown, &mut 1);
        let Some(Err(super::Partial::Incomplete(outline))) = read else {
            panic!("two columns are missing");
        };
        let right = outline[1][0] - usize_f32(width - 30);
        assert!(right.abs() < 6., "{right}");
    }

    #[test]
    fn a_symbol_lacking_more_codewords_than_its_check_codewords_replace_is_not_matched() {
        // Rows of eight lines with four codewords, from line 8 on, and four check codewords.
        let (mut pixels, width, height) = render(true, 3., 1.);
        for mirrored in [false, true] {
            let read = |lines: f32| {
                let shown = |[_, y]: [f32; 2]| y > 8. + lines;
                super::read(&pixels, (width, height), [mirrored, false], shown, &mut 9).unwrap()
            };
            assert_eq!(read(15.).ok().unwrap().text, TEXT);
            let Err(super::Partial::Incomplete(outline)) = read(17.) else {
                panic!("two rows are missing");
            };
            let corners = [[30., 8.], [usize_f32(width) - 30., 8.]];
            for (corner, expected) in outline.iter().zip(corners) {
                assert!(
                    (0..2).all(|i| (corner[i] - expected[i]).abs() < 3.),
                    "{outline:?}"
                );
            }
            pixels.chunks_mut(width).for_each(<[u8]>::reverse);
        }
    }

    #[test]
    fn codewords_are_not_counted_if_only_two_rows_state_the_size() {
        // Six rows, so two for each value; the crop shows more than the image is said to.
        let (pixels, width, height) = render_wide(true, 6, 3., 1.);
        let read = super::read(&pixels, (width, height), [false; 2], |_| false, &mut 1);
        assert_eq!(read.unwrap().ok().unwrap().text, TEXT);
    }

    #[test]
    fn the_lines_of_a_row_read_together_through_grain() {
        let (pixels, width, height) = render(true, 3., 1.5);
        let mut state = 1u32;
        let grainy: Vec<u8> = pixels
            .iter()
            .map(|&level| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                level.saturating_sub((state >> 26) as u8)
            })
            .collect();
        assert_eq!(read(&grainy, width, height).as_deref(), Some(TEXT));
    }

    /// The cells of the symbol, each with an unlikely second best value.
    fn matches() -> Vec<Option<Match>> {
        let one = |value| Match {
            error: 0.1,
            cluster: 0,
            value,
            other: (value + 5) % 929,
            margin: 100.,
        };
        codewords().into_iter().map(|v| Some(one(v))).collect()
    }

    #[test]
    fn wrong_cells_are_corrected_only_where_chance_cannot_explain_it() {
        // Four check codewords and one for the length.
        for (wrong, read) in [(0, true), (1, true), (2, false)] {
            let mut cells = matches();
            for cell in cells.iter_mut().skip(3).take(wrong).flatten() {
                cell.value = (cell.value + 1) % 929;
            }
            let found = correct(&cells, 2 << LEVEL).map(|(code, _)| code);
            assert_eq!(found, read.then(codewords), "{wrong}");
        }
    }

    #[test]
    fn the_second_best_values_of_unsure_cells_are_tried() {
        let mut cells = matches();
        for cell in cells.iter_mut().skip(3).take(3).flatten() {
            (cell.value, cell.other) = (cell.other, cell.value);
            cell.margin = 1.;
        }
        let found = correct(&cells, 2 << LEVEL).map(|(code, _)| code);
        assert_eq!(found, Some(codewords()));
    }

    #[test]
    fn rows_lie_in_even_steps_whatever_some_lines_tell() {
        // Rows of six lines from line 13 on, and every fifth line tells some other row.
        let line = |i: usize| usize_f32(i);
        let points: Vec<(usize, f32, f32)> = (0..90)
            .map(|y| {
                (
                    if y % 5 == 0 { y * 7 % 15 } else { y / 6 },
                    line(y) + 10.5,
                    1.,
                )
            })
            .collect();
        let (_, middle) = Middle::fit(&points, 15, 90.).unwrap();
        for row in 0..15 {
            assert!((middle.at(row) - 13. - 6. * line(row)).abs() < 1., "{row}");
        }
        let some = &points[..12];
        assert!(Middle::fit(some, 15, 12.).is_none());
    }

    #[test]
    fn an_edge_fit_ignores_a_stray_point() {
        let mut points: Vec<(usize, f32)> = (0..10).map(|y| (y, 5. + 0.1 * usize_f32(y))).collect();
        points.push((4, 9.));
        let edge = Edge::fit(&points, 0.5).unwrap();
        assert!((edge.at(0) - 5.).abs() < 1e-3 && (edge.at(10) - 6.).abs() < 1e-3);
        assert!(Edge::fit(&points[..MIN_LINES - 1], 0.5).is_none());
    }
}
