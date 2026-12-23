//! GS1 Composite: pair each 2D component with the linear GS1 symbol below it.
//!
//! The readers report a CC-A, CC-B or CC-C component on its own, as format
//! `GS1Composite` with the component's element string. A component is only
//! half of the data, so this stage joins it with the linear read it sits on
//! into one result with the combined element string and both outlines, and
//! drops the components it cannot pair. A selection with `GS1Composite` scans
//! the linear GS1 formats too; the linear reads that were not asked for and
//! not consumed are dropped afterwards.
//!
//! Components are searched only beside the linear reads that can carry one:
//! print is followed from the read's long edges until it ends, and the
//! stacked readers scan an upright copy of that space at a few pixels per
//! module. A read with blank space on both sides costs a few sampled lines, a
//! rotated symbol reads like an upright one, and a small one is enlarged.

use crate::multiformat::composite::{combine, linear_element_string};
use crate::multiformat::formats::{
    CODE128, DATA_BAR, DATA_BAR_EXPANDED, DATA_BAR_LIMITED, EAN8, EAN13, GS1_COMPOSITE, UPCA, UPCE,
};
use crate::multiformat::numeric::{f64_f32, f64_usize, usize_f64};
use crate::types::Format;
use crate::types::{Barcode, Composite, EngineScan, UndecodedRegion};

use crate::multiformat::matrix_readers::{self, Reader, Stacked};
use crate::multiformat::{Detection, binarization, regions};

use super::gray_image;
use crate::scanner::geometry::overlap_quads;
use crate::scanner::{Effort, Error, Image};

/// Linear formats that carry a composite component.
pub(super) const LINEAR: u64 =
    EAN13 | EAN8 | UPCA | UPCE | DATA_BAR | DATA_BAR_LIMITED | DATA_BAR_EXPANDED | CODE128;

/// The mask to scan for the selection `mask`: a composite needs its linear part.
pub(super) const fn scan_mask(mask: u64) -> u64 {
    if mask & GS1_COMPOSITE == 0 {
        mask
    } else {
        (mask | LINEAR) & !GS1_COMPOSITE
    }
}

/// A component's outline in the frame of a linear read: `u` along its bars'
/// scan axis from corner 0 to corner 1, `v` across from corner 0 to corner 3.
struct Frame {
    origin: [f64; 2],
    u: [f64; 2],
    v: [f64; 2],
    length: f64,
    height: f64,
}

impl Frame {
    fn new(polygon: &[[f64; 2]; 4]) -> Option<Self> {
        let along = [polygon[1][0] - polygon[0][0], polygon[1][1] - polygon[0][1]];
        let across = [polygon[3][0] - polygon[0][0], polygon[3][1] - polygon[0][1]];
        let length = along[0].hypot(along[1]);
        let height = across[0].hypot(across[1]);
        if length < 1. {
            return None;
        }
        let u = [along[0] / length, along[1] / length];
        // Across is perpendicular to the scan axis, on the side of corner 3.
        let side = (u[0] * across[1] - u[1] * across[0]).signum();
        let v = [-u[1] * side, u[0] * side];
        Some(Self {
            origin: polygon[0],
            u,
            v,
            length,
            height: height.max(1.),
        })
    }

    fn project(&self, point: [f64; 2]) -> [f64; 2] {
        let d = [point[0] - self.origin[0], point[1] - self.origin[1]];
        [
            d[0] * self.u[0] + d[1] * self.u[1],
            d[0] * self.v[0] + d[1] * self.v[1],
        ]
    }

    fn point(&self, [a, b]: [f64; 2]) -> [f64; 2] {
        [
            self.origin[0] + a * self.u[0] + b * self.v[0],
            self.origin[1] + a * self.u[1] + b * self.v[1],
        ]
    }

    /// Ranges of `polygon` along and across the frame.
    fn extent(&self, polygon: &[[f64; 2]; 4]) -> [[f64; 2]; 2] {
        let mut out = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
        for &point in polygon {
            let p = self.project(point);
            for k in 0..2 {
                out[k][0] = out[k][0].min(p[k]);
                out[k][1] = out[k][1].max(p[k]);
            }
        }
        out
    }

    /// Whether the symbol lies below `component` as the component reads, with
    /// corner 3 under corner 0: where the linear part of a composite is.
    fn under(&self, component: &[[f64; 2]; 4]) -> bool {
        let [a, b, c, d] = *component;
        let down = [d[0] - a[0] + c[0] - b[0], d[1] - a[1] + c[1] - b[1]];
        let own = self.point([self.length * 0.5, self.height * 0.5]);
        let to = [
            own[0] - (a[0] + b[0] + c[0] + d[0]) * 0.25,
            own[1] - (a[1] + b[1] + c[1] + d[1]) * 0.25,
        ];
        down[0] * to[0] + down[1] * to[1] > 0.
    }

    /// The gap between a component and the linear symbol across the bars, in
    /// pixels, or `None` unless the component lies over the symbol's length,
    /// beside one of its long edges and above the symbol as it reads itself.
    fn gap(&self, component: &[[f64; 2]; 4]) -> Option<f64> {
        if !self.under(component) {
            return None;
        }
        let [[u0, u1], [v0, v1]] = self.extent(component);
        let overlap = u1.min(self.length) - u0.max(0.);
        if overlap < (u1 - u0).min(self.length) * 0.6 {
            return None;
        }
        // The component sits above corner 0's edge or, upside down, below
        // corner 3's; the gap holds the separator pattern and some slack.
        let gap = if v1 <= self.height * 0.5 {
            -v1
        } else if v0 >= self.height * 0.5 {
            v0 - self.height
        } else {
            return None;
        };
        let slack = (v1 - v0).max(self.height).max(self.length * 0.1);
        (-slack * 0.5..=slack * 0.5).contains(&gap).then_some(gap)
    }
}

/// Pixels per module of the upright copy that the stacked readers scan.
const MODULE_PIXELS: f64 = 4.;
/// Most that a copy enlarges a small symbol.
const MAX_ENLARGEMENT: f64 = 2.;
/// Most that the bars of a linear read lean against its outline: the shift
/// along the scan axis for a step across.
const MAX_TILT: f64 = 0.15;
/// Least half height of an outline whose lean is measured, in pixels.
const LEAST_HALF_HEIGHT: f64 = 4.;
/// Most samples along a line that measures the lean.
const TILT_SAMPLES: usize = 384;
/// Least correlation of two lines through the same bars.
const LIKE_BARS: f64 = 0.7;
/// Space searched beyond either end of a linear read, in its lengths and at
/// least in modules: the narrow retail symbols carry components wider than
/// themselves.
const ALONG: f64 = 0.2;
const ALONG_MODULES: f64 = 20.;
/// Most space searched across a linear read on either side, in its modules:
/// the tallest CC-B and CC-C, with room for a read whose outline stops short
/// of its bars.
const ACROSS: f64 = 110.;
/// Blank modules that end the print beside a linear read.
const QUIET: f64 = 4.;
/// Least print beside a linear read that can be a component, in modules: the
/// separator and three rows.
const LEAST: f64 = 5.;
/// Least range of a line of print, in the range of the bars themselves.
const CONTRAST: f64 = 0.4;
/// Samples along one line of the search for print.
const SAMPLES: usize = 64;
/// Pixels of one copy; a larger one is scanned at a smaller scale.
const MAX_COPY_PIXELS: f64 = 786_432.;

/// Modules along the linear symbol of `barcode`, estimated from its text
/// where the symbology has no fixed width.
fn modules(barcode: &Barcode, element_string: &str) -> f64 {
    let count = |test: fn(&u8) -> bool| usize_f64(element_string.bytes().filter(test).count());
    let digits = count(u8::is_ascii_digit);
    let others = usize_f64(element_string.len()) - digits;
    match barcode.format {
        Format::Ean8 => 67.,
        Format::Upce => 51.,
        Format::DataBarLimited => 74.,
        // Start, FNC1, check and stop around digit pairs and single characters.
        Format::Code128 => 11. * ((digits / 2.).ceil() + others + 3.) + 13.,
        // Twelve bits a character, a finder between every two of them.
        Format::DataBarExpanded => {
            let characters = ((digits * 3.5 + others * 6.5 + 10.) / 12.).ceil() + 1.;
            characters * 17. + (characters / 2.).ceil() * 15. + 4.
        }
        _ => 95.,
    }
}

/// Modules of one element of a `DataBar` symbol, on average.
const ELEMENT_MODULES: f64 = 2.4;
/// Fewest modules of a row of a stacked `DataBar`.
const ROW_MODULES: f64 = 50.;
/// Most samples along a line that counts elements.
const ROW_SAMPLES: usize = 1024;
/// Heights of the lines that count elements, in half heights from the middle:
/// clear of the separator in the middle of a stacked symbol.
const ROW_LINES: [f64; 5] = [-0.8, -0.6, -0.4, 0.5, 0.7];

/// Modules along the outline of a `DataBar` read. A stacked symbol is outlined
/// one row wide, far narrower than its text suggests, so count the elements
/// that cross the outline. A line may run over a shorter row, so the line that
/// crosses most elements counts; `most` is the estimate for a single row.
fn row_modules(
    image: Image<'_>,
    centre: [f64; 2],
    u: [f64; 2],
    [length, height]: [f64; 2],
    most: f64,
) -> f64 {
    let samples = f64_usize((4. * length).ceil()).clamp(64, ROW_SAMPLES);
    let step = 2. * length / usize_f64(samples);
    let mut line = vec![0.; samples];
    let counts = ROW_LINES.map(|level| {
        let offset = level * height;
        for (i, value) in line.iter_mut().enumerate() {
            let a = (usize_f64(i) + 0.5) * step - length;
            *value = image.bilinear_luminance(
                centre[0] + a * u[0] - offset * u[1] - 0.5,
                centre[1] + a * u[1] + offset * u[0] - 0.5,
            );
        }
        elements(&line)
    });
    (usize_f64(counts.into_iter().max().unwrap_or(0)) * ELEMENT_MODULES)
        .clamp(ROW_MODULES.min(most), most)
}

/// Changes between dark and light along `line`.
fn elements(line: &[f64]) -> usize {
    let (low, high) = line
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), &value| {
            (low.min(value), high.max(value))
        });
    let [dark, light] = [0.4, 0.6].map(|part| low + (high - low) * part);
    let (mut state, mut changes) = (None, 0);
    for &value in line {
        let now = if value < dark {
            true
        } else if value > light {
            false
        } else {
            continue;
        };
        changes += usize::from(state.is_some_and(|before| before != now));
        state = Some(now);
    }
    changes
}

/// An upright copy of the space around a linear read: copy pixel `(x, y)` is
/// the frame point `origin + x * step_x + y * step_y`.
struct Copy {
    origin: [f64; 2],
    step_x: [f64; 2],
    step_y: [f64; 2],
    size: [usize; 2],
}

/// How far the bars of a linear symbol lean from the perpendicular of its
/// scan axis `u`, as the shift along `u` for a step across: the shift that
/// best matches two lines along `u`, a quarter of its height inside either
/// long edge. Zero where no shift within `MAX_TILT` matches them well.
fn tilt(image: Image<'_>, centre: [f64; 2], u: [f64; 2], [length, height]: [f64; 2]) -> f64 {
    // `length` and `height` are halves; the lines lie `height` apart.
    let samples = f64_usize((2. * length).ceil()).clamp(32, TILT_SAMPLES);
    let step = 2. * length / usize_f64(samples);
    let most = f64_usize((MAX_TILT * height / step).ceil());
    // The lines of a lower outline lie too close to measure a lean.
    if height < LEAST_HALF_HEIGHT || most == 0 || most >= samples / 4 {
        return 0.;
    }
    let line = |offset: f64| -> Vec<f64> {
        (0..samples)
            .map(|i| {
                let a = (usize_f64(i) + 0.5) * step - length;
                image.bilinear_luminance(
                    centre[0] + a * u[0] - offset * u[1] - 0.5,
                    centre[1] + a * u[1] + offset * u[0] - 0.5,
                )
            })
            .collect()
    };
    let (first, second) = (line(-0.5 * height), line(0.5 * height));
    let matches: Vec<f64> = (0..=2 * most)
        .map(|k| {
            // `second[i + k - most]` against `first[i]`, where both exist.
            let from = most.saturating_sub(k);
            let to = samples - k.saturating_sub(most);
            correlation(&first[from..to], &second[from + k - most..to + k - most])
        })
        .collect();
    let mut best = 0;
    for (k, &value) in matches.iter().enumerate() {
        if value > matches[best] {
            best = k;
        }
    }
    if best == 0 || best == 2 * most || matches[best] < LIKE_BARS {
        return 0.;
    }
    let [before, peak, after] = [matches[best - 1], matches[best], matches[best + 1]];
    let curve = before - 2. * peak + after;
    let fraction = if curve < 0. {
        0.5 * (before - after) / curve
    } else {
        0.
    };
    let lean = (usize_f64(best) + fraction - usize_f64(most)) * step / height;
    if lean.abs() > MAX_TILT { 0. } else { lean }
}

/// The correlation of two equally long lines, zero for a blank one.
fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let mean = |line: &[f64]| line.iter().sum::<f64>() / usize_f64(line.len());
    let (mean_a, mean_b) = (mean(a), mean(b));
    let (mut both, mut square_a, mut square_b) = (0., 0., 0.);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (x - mean_a, y - mean_b);
        both += x * y;
        square_a += x * x;
        square_b += y * y;
    }
    let scale = (square_a * square_b).sqrt();
    if scale > 0. { both / scale } else { 0. }
}

/// How far print reaches from `start` in the direction `across`, in pixels:
/// lines of `SAMPLES` points along `run` are followed until `QUIET` modules
/// of them are blank or `ACROSS` modules have passed. A line is blank when
/// its range stays below `contrast`.
fn reach(
    image: Image<'_>,
    start: [f64; 2],
    run: [f64; 2],
    across: [f64; 2],
    module: f64,
    contrast: f64,
) -> f64 {
    // Half-module lines, at least a pixel apart.
    let step = (module * 0.5).max(1.);
    let lines = f64_usize((ACROSS * module / step).ceil());
    let quiet = f64_usize((QUIET * module / step).ceil()).max(2);
    let (mut last, mut blank) = (0, 0);
    for line in 1..=lines {
        let offset = usize_f64(line) * step;
        let at = [start[0] + across[0] * offset, start[1] + across[1] * offset];
        match range(image, at, run) {
            Some(value) if value >= contrast => (last, blank) = (line, 0),
            Some(_) => blank += 1,
            // Off the frame.
            None => break,
        }
        if blank >= quiet {
            break;
        }
    }
    usize_f64(last) * step
}

/// The luminance range of `SAMPLES` points from `start` along `run`, or
/// `None` when most of the line lies outside the frame.
fn range(image: Image<'_>, start: [f64; 2], run: [f64; 2]) -> Option<f64> {
    let (mut low, mut high, mut inside) = (f64::INFINITY, f64::NEG_INFINITY, 0);
    for sample in 0..SAMPLES {
        let t = (usize_f64(sample) + 0.5) / usize_f64(SAMPLES);
        let (x, y) = (start[0] + run[0] * t, start[1] + run[1] * t);
        if x < 0. || y < 0. || x >= usize_f64(image.width) || y >= usize_f64(image.height) {
            continue;
        }
        let value =
            image.fixed_luminance(f64_usize(y) * image.stride + f64_usize(x) * image.channels);
        low = low.min(value);
        high = high.max(value);
        inside += 1;
    }
    (inside * 2 > SAMPLES).then_some(high - low)
}

impl Copy {
    /// The copy for the linear read of outline `polygon` and `modules`
    /// modules, or `None` when no print that can be a component lies beside it.
    /// `rows` marks a format whose outline may be one row of a stacked symbol.
    fn new(image: Image<'_>, polygon: &[[f64; 2]; 4], modules: f64, rows: bool) -> Option<Self> {
        let frame = Frame::new(polygon)?;
        // A rotation, never a mirror image: across is the scan axis turned.
        let across = [-frame.u[1], frame.u[0]];
        let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for point in polygon {
            let d = [point[0] - frame.origin[0], point[1] - frame.origin[1]];
            let at = [
                d[0] * frame.u[0] + d[1] * frame.u[1],
                d[0] * across[0] + d[1] * across[1],
            ];
            for k in 0..2 {
                low[k] = low[k].min(at[k]);
                high[k] = high[k].max(at[k]);
            }
        }
        let middle = [0, 1].map(|k| f64::midpoint(low[k], high[k]));
        let half = [0, 1].map(|k| (high[k] - low[k]) * 0.5);
        let centre =
            [0, 1].map(|k| frame.origin[k] + middle[0] * frame.u[k] + middle[1] * across[k]);
        // The rows of a component are too low to be read askew, and a linear
        // outline can be some degrees off: turn the copy until the bars stand.
        let tilt = tilt(image, centre, frame.u, half);
        let norm = tilt.hypot(1.);
        let across = [0, 1].map(|k| (across[k] + tilt * frame.u[k]) / norm);
        let u = [across[1], -across[0]];
        let modules = if rows {
            row_modules(image, centre, u, half, modules)
        } else {
            modules
        };
        let length = 2. * half[0];
        let module = length / modules;
        let place = |a: f64, b: f64| [0, 1].map(|k| centre[k] + a * u[k] + b * across[k]);
        let run = u.map(|value| value * length);
        let contrast = range(image, place(-half[0], 0.), run)? * CONTRAST;
        if contrast <= 0. {
            return None;
        }
        let before = reach(
            image,
            place(-half[0], -half[1]),
            run,
            across.map(|value| -value),
            module,
            contrast,
        );
        let after = reach(
            image,
            place(-half[0], half[1]),
            run,
            across,
            module,
            contrast,
        );
        let pad = |print: f64| {
            if print < LEAST * module {
                0.
            } else {
                print + QUIET * module
            }
        };
        let (before, after) = (pad(before), pad(after));
        if before + after == 0. {
            return None;
        }
        let along = (length * ALONG).max(module * ALONG_MODULES);
        let extent = [length + 2. * along, 2. * half[1] + before + after];
        let mut scale = (MODULE_PIXELS * modules / length).min(MAX_ENLARGEMENT);
        let pixels = extent[0] * extent[1] * scale * scale;
        if pixels > MAX_COPY_PIXELS {
            scale *= (MAX_COPY_PIXELS / pixels).sqrt();
        }
        let size = extent.map(|side| f64_usize((side * scale).ceil()));
        if size[0] < 8 || size[1] < 8 {
            return None;
        }
        Some(Self {
            origin: place(-half[0] - along, -half[1] - before),
            step_x: u.map(|value| value / scale),
            step_y: across.map(|value| value / scale),
            size,
        })
    }

    fn point(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        [
            self.origin[0] + x * self.step_x[0] + y * self.step_y[0],
            self.origin[1] + x * self.step_x[1] + y * self.step_y[1],
        ]
    }

    /// Frame pixels to a copy pixel, along one side.
    fn reduction(&self) -> f64 {
        self.step_x[0].hypot(self.step_x[1])
    }

    /// The frame rectangle `[x0, y0, x1, y1]` that the copy reads.
    fn bounds(&self, width: usize, height: usize) -> [usize; 4] {
        let [w, h] = self.size.map(usize_f64);
        let corners = [[0., 0.], [w, 0.], [w, h], [0., h]].map(|corner| self.point(corner));
        let range = |k: usize, limit: usize| {
            let low = corners.iter().map(|c| c[k]).fold(f64::INFINITY, f64::min);
            let high = corners
                .iter()
                .map(|c| c[k])
                .fold(f64::NEG_INFINITY, f64::max);
            let clamp = |value: f64| f64_usize(value.clamp(0., usize_f64(limit)));
            (clamp(low.floor() - 1.), clamp(high.ceil() + 2.))
        };
        let ((x0, x1), (y0, y1)) = (range(0, width), range(1, height));
        [x0, y0, x1, y1]
    }

    /// Bilinear samples of `source`, the frame rectangle from `corner` on
    /// reduced by `factor`; white outside it.
    fn render(
        &self,
        source: &[u8],
        [width, height]: [usize; 2],
        corner: [usize; 2],
        factor: usize,
        out: &mut Vec<u8>,
    ) {
        out.clear();
        out.reserve(self.size[0] * self.size[1]);
        if width < 2 || height < 2 {
            out.resize(self.size[0] * self.size[1], 255);
            return;
        }
        let per = 1. / usize_f64(factor);
        // Source coordinates of copy pixel centres, whose own centres are at
        // half a reduced pixel.
        let to_source = |k: usize, value: f64| (value - usize_f64(corner[k])) * per - 0.5;
        let limit = [
            f64_f32(usize_f64(width - 1)),
            f64_f32(usize_f64(height - 1)),
        ];
        let step = self.step_x.map(|value| f64_f32(value * per));
        for y in 0..self.size[1] {
            let first = self.point([0.5, usize_f64(y) + 0.5]);
            let mut at = [
                f64_f32(to_source(0, first[0])),
                f64_f32(to_source(1, first[1])),
            ];
            for _ in 0..self.size[0] {
                let [x, y] = at;
                at = [x + step[0], y + step[1]];
                if x < 0. || y < 0. || x >= limit[0] || y >= limit[1] {
                    out.push(255);
                    continue;
                }
                // In range, so the casts neither wrap nor truncate a sign.
                #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let (column, row) = (x as usize, y as usize);
                #[expect(clippy::cast_precision_loss)]
                let (fx, fy) = (x - column as f32, y - row as f32);
                let top = &source[row * width + column..];
                let bottom = &source[(row + 1) * width + column..];
                let upper = f32::from(top[0]) + (f32::from(top[1]) - f32::from(top[0])) * fx;
                let lower =
                    f32::from(bottom[0]) + (f32::from(bottom[1]) - f32::from(bottom[0])) * fx;
                #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                out.push((upper + (lower - upper) * fy + 0.5) as u8);
            }
        }
    }
}

/// `source` reduced by `factor` along both sides: the mean of each block.
fn reduce(source: &[u8], [width, height]: [usize; 2], factor: usize) -> (Vec<u8>, [usize; 2]) {
    let size = [width / factor, height / factor];
    let mut out = Vec::with_capacity(size[0] * size[1]);
    let area = u32::try_from(factor * factor).unwrap_or(u32::MAX);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let mut sum = 0u32;
            for row in 0..factor {
                let start = (y * factor + row) * width + x * factor;
                sum += source[start..start + factor]
                    .iter()
                    .map(|&value| u32::from(value))
                    .sum::<u32>();
            }
            out.push(u8::try_from((sum + area / 2) / area).unwrap_or(u8::MAX));
        }
    }
    (out, size)
}

/// The component reads of `pixels`. Only GS1-128 carries a CC-C, so only
/// `wide` symbols run the PDF417 reader.
fn components(
    pixels: &[u8],
    [width, height]: [usize; 2],
    wide: bool,
    effort: Effort,
) -> Vec<Detection> {
    const ONLY: Stacked = Stacked {
        plain: false,
        composite: true,
    };
    let mut regions = regions::Regions::default();
    let mut reads = Vec::new();
    for reader in [Reader::MicroPdf417(ONLY), Reader::Pdf417(ONLY)] {
        if !wide && reader == Reader::Pdf417(ONLY) {
            continue;
        }
        // The PDF417 reader thresholds for itself, as it does in a frame scan.
        let mut binary_images = binarization::Images::new(pixels, width, height);
        let (found, _) = matrix_readers::read(
            reader,
            pixels,
            [width, height],
            1,
            effort.detector(),
            &mut regions,
            &mut binary_images,
        );
        reads.extend(found);
    }
    reads
}

/// Add the components beside the linear reads of `scan` that can carry one,
/// as `GS1Composite` reads for [`pair`].
pub(super) fn locate(
    image: Image<'_>,
    effort: Effort,
    scan: &mut EngineScan,
    gray: &mut Vec<u8>,
) -> Result<(), Error> {
    let copies: Vec<(Copy, bool)> = scan
        .barcodes
        .iter()
        .filter_map(|barcode| {
            let element_string = linear_text(barcode)?;
            let copy = Copy::new(
                image,
                &barcode.polygon,
                modules(barcode, &element_string),
                matches!(barcode.format, Format::DataBar | Format::DataBarExpanded),
            )?;
            Some((copy, barcode.format == Format::Code128))
        })
        .collect();
    let mut found: Vec<Barcode> = Vec::new();
    let mut add = |reads: Vec<Detection>, place: &dyn Fn([f64; 2]) -> [f64; 2]| {
        for detection in reads {
            let mut read = crate::scanner::read::Read::additional(detection);
            read.polygon = read.polygon.map(place);
            let Ok(barcode) = read.into_public() else {
                continue;
            };
            // Neighbouring linear reads search overlapping space.
            if !found.iter().any(|other| {
                other.text == barcode.text
                    && overlap_quads(&other.polygon, &barcode.polygon).0 >= 0.5
            }) {
                found.push(barcode);
            }
        }
    };
    let pixels: usize = copies
        .iter()
        .map(|(copy, _)| copy.size[0] * copy.size[1])
        .sum();
    if copies.len() > 1 && pixels > (image.width * image.height).max(f64_usize(MAX_COPY_PIXELS)) {
        // So many candidates that one pass over the frame is cheaper.
        gray_image(image, gray)?;
        let wide = copies.iter().any(|&(_, wide)| wide);
        add(
            components(gray, [image.width, image.height], wide, effort),
            &|point| point,
        );
    } else {
        let mut pixels = Vec::new();
        for (copy, wide) in &copies {
            let [x0, y0, x1, y1] = copy.bounds(image.width, image.height);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let crop = Image {
                data: &image.data[y0 * image.stride + x0 * image.channels..],
                width: x1 - x0,
                height: y1 - y0,
                ..image
            };
            gray_image(crop, gray)?;
            // Reduce a much larger source first, so that bilinear samples see
            // all of its pixels.
            let factor = f64_usize((copy.reduction() / 2.).round()).max(1);
            if factor > 1 {
                let (reduced, size) = reduce(gray, [crop.width, crop.height], factor);
                copy.render(&reduced, size, [x0, y0], factor, &mut pixels);
            } else {
                copy.render(gray, [crop.width, crop.height], [x0, y0], 1, &mut pixels);
            }
            add(components(&pixels, copy.size, *wide, effort), &|point| {
                copy.point(point)
            });
        }
    }
    scan.barcodes.extend(found);
    Ok(())
}

/// The element string of a linear read that can carry a component. `DataBar`
/// and GS1-128 symbols carry a linkage flag and take a component only when it
/// is set; EAN/UPC symbols have none.
fn linear_text(barcode: &Barcode) -> Option<String> {
    let flagged = matches!(
        barcode.format,
        Format::DataBar | Format::DataBarLimited | Format::DataBarExpanded | Format::Code128
    );
    if flagged && !barcode.linked || barcode.format == Format::Code128 && barcode.gs1 != Some(true)
    {
        return None;
    }
    linear_element_string(barcode.format.as_str(), &barcode.text)
}

/// Which component each linear read of `linear` takes, by index into
/// `barcodes`, and the components left over. The closest pairs on either side
/// join first, so that of two composites close together neither takes the
/// other's part, and each read is used once.
fn matches(
    barcodes: &[Barcode],
    linear: &[(usize, String, Frame)],
) -> (Vec<Option<usize>>, Vec<usize>) {
    let components = || {
        barcodes
            .iter()
            .enumerate()
            .filter(|(_, barcode)| barcode.format == Format::Gs1Composite)
    };
    let mut candidates: Vec<(f64, usize, usize)> = components()
        .flat_map(|(c, component)| {
            linear.iter().filter_map(move |(i, _, frame)| {
                Some((frame.gap(&component.polygon)?.abs(), c, *i))
            })
        })
        .collect();
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut joined: Vec<Option<usize>> = vec![None; barcodes.len()];
    let mut taken = vec![false; barcodes.len()];
    for (_, c, i) in candidates {
        if joined[i].is_none() && !taken[c] {
            joined[i] = Some(c);
            taken[c] = true;
        }
    }
    let unpaired = components()
        .map(|(c, _)| c)
        .filter(|&c| !taken[c])
        .collect();
    (joined, unpaired)
}

/// Join every component of `scan` with the linear read it sits on, then keep
/// the reads of the selection `mask`. Unpaired components become undecoded
/// regions when `include_regions` asks for them.
pub(super) fn pair(scan: &mut EngineScan, mask: u64, include_regions: bool) {
    if mask & GS1_COMPOSITE == 0 {
        return;
    }
    let barcodes = std::mem::take(&mut scan.barcodes);
    let mut linear: Vec<(usize, String, Frame)> = barcodes
        .iter()
        .enumerate()
        .filter_map(|(i, b)| Some((i, linear_text(b)?, Frame::new(&b.polygon)?)))
        .collect();
    let (joined, unpaired) = matches(&barcodes, &linear);
    let mut out = Vec::with_capacity(barcodes.len());
    for (i, barcode) in barcodes.iter().enumerate() {
        if let Some(c) = joined[i] {
            let k = linear.iter().position(|(j, _, _)| *j == i).unwrap_or(0);
            let (_, element_string, frame) = linear.swap_remove(k);
            let component = &barcodes[c];
            let [[u0, u1], [v0, v1]] = {
                let [cu, cv] = frame.extent(&component.polygon);
                let [lu, lv] = frame.extent(&barcode.polygon);
                [
                    [cu[0].min(lu[0]), cu[1].max(lu[1])],
                    [cv[0].min(lv[0]), cv[1].max(lv[1])],
                ]
            };
            out.push(Barcode {
                text: combine(&element_string, &component.text),
                format: Format::Gs1Composite,
                composite: Some(Composite {
                    linear_format: barcode.format,
                    linear_length: element_string.len(),
                }),
                linked: false,
                polygon: [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(|p| frame.point(p)),
                support: barcode.support + component.support,
                payload_bytes: None,
                gs1: Some(true),
                ..barcode.clone()
            });
        } else if barcode.format != Format::Gs1Composite && (barcode.format as u64) & mask != 0 {
            out.push(barcode.clone());
        }
    }
    // A joined read has the support of both parts; reads stay best first.
    if joined.iter().any(Option::is_some) {
        out.sort_by_key(|barcode| std::cmp::Reverse(barcode.support));
    }
    // The linear formats scanned for pairing alone leave no regions either.
    scan.undecoded.retain(|region| {
        region
            .format
            .is_none_or(|format| (format as u64) & mask != 0)
    });
    if include_regions {
        scan.undecoded
            .extend(unpaired.into_iter().map(|c| UndecodedRegion {
                format: Some(Format::Gs1Composite),
                polygon: barcodes[c].polygon,
            }));
    }
    scan.barcodes = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(format: Format, text: &str, polygon: [[f64; 2]; 4]) -> Barcode {
        Barcode {
            text: text.into(),
            format,
            polygon,
            support: 1,
            payload_bytes: None,
            ean_add_on: None,
            codabar_start_stop: None,
            gs1: Some(format == Format::Gs1Composite),
            reader_initialization: None,
            structured_append: None,
            composite: None,
            linked: false,
        }
    }

    fn scan(barcodes: Vec<Barcode>) -> EngineScan {
        EngineScan {
            barcodes,
            undecoded: Vec::new(),
            diagnostics: None,
        }
    }

    const EAN: [[f64; 2]; 4] = [[100., 200.], [290., 200.], [290., 300.], [100., 300.]];
    const CC: [[f64; 2]; 4] = [[110., 150.], [250., 150.], [250., 195.], [110., 195.]];

    #[test]
    fn measures_the_lean_of_bars() {
        const SIZE: usize = 200;
        // Bars of uneven widths, shifted by `lean` along x for each row down.
        let drawn = |lean: f64| -> Vec<u8> {
            (0..SIZE * SIZE)
                .map(|i| {
                    let (x, y) = (usize_f64(i % SIZE), usize_f64(i / SIZE));
                    let at = x - lean * (y - 100.);
                    let bar = (at / 7.).sin() + (at / 3.1).sin() > 0.3;
                    if bar { 0 } else { 255 }
                })
                .collect()
        };
        for lean in [-0.1, -0.04, 0., 0.04, 0.1] {
            let data = drawn(lean);
            let image = Image {
                data: &data,
                width: SIZE,
                height: SIZE,
                stride: SIZE,
                channels: 1,
            };
            let measured = tilt(image, [100., 100.], [1., 0.], [80., 60.]);
            assert!((measured - lean).abs() < 0.01, "{lean}: {measured}");
        }
    }

    #[test]
    fn joins_a_component_with_the_symbol_below() {
        let mut result = scan(vec![
            read(Format::Ean13, "3312345678903", EAN),
            read(Format::Gs1Composite, "10ABC", CC),
        ]);
        pair(&mut result, GS1_COMPOSITE, false);
        assert_eq!(result.barcodes.len(), 1);
        let joined = &result.barcodes[0];
        assert_eq!(joined.format, Format::Gs1Composite);
        assert_eq!(joined.text, "010331234567890310ABC");
        assert_eq!(
            joined.composite,
            Some(Composite {
                linear_format: Format::Ean13,
                linear_length: 16,
            })
        );
        assert_eq!(
            joined.polygon,
            [[100., 150.], [290., 150.], [290., 300.], [100., 300.]]
        );
    }

    #[test]
    fn upside_down_and_unpaired() {
        // Rotated 180°: corner 0 is bottom right, the component lies below.
        let ean = [[290., 300.], [100., 300.], [100., 200.], [290., 200.]];
        let below = [[250., 350.], [110., 350.], [110., 305.], [250., 305.]];
        let far = [[600., 150.], [700., 150.], [700., 195.], [600., 195.]];
        let mut result = scan(vec![
            read(Format::Ean13, "3312345678903", ean),
            read(Format::Gs1Composite, "10ABC", below),
            read(Format::Gs1Composite, "21X", far),
            read(Format::QrCode, "x", far),
        ]);
        pair(&mut result, GS1_COMPOSITE | Format::QrCode as u64, true);
        let texts: Vec<_> = result.barcodes.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(texts, ["010331234567890310ABC", "x"]);
        assert_eq!(result.undecoded.len(), 1);
    }

    #[test]
    fn a_component_under_a_symbol_belongs_to_another_one() {
        // Upright print below an upright symbol: the top of the next composite.
        let next = CC.map(|[x, y]| [x, y + 155.]);
        let mut result = scan(vec![
            read(Format::Ean13, "3312345678903", EAN),
            read(Format::Gs1Composite, "21NEXT", next),
        ]);
        pair(&mut result, GS1_COMPOSITE, true);
        assert_eq!(result.barcodes.len(), 0);
        assert_eq!(result.undecoded.len(), 1);
    }

    #[test]
    fn stacked_composites_keep_their_own_parts() {
        // The component of the lower symbol is reported first and lies within
        // reach of both; the upper symbol has its own, closer to it.
        let lower = EAN.map(|[x, y]| [x, y + 170.]);
        let own = CC.map(|[x, y]| [x, y + 170.]);
        let mut result = scan(vec![
            read(Format::Gs1Composite, "21LOWER", own),
            read(Format::Gs1Composite, "21UPPER", CC),
            read(Format::Ean13, "3312345678903", EAN),
            read(Format::Ean13, "5012345678900", lower),
        ]);
        pair(&mut result, GS1_COMPOSITE, false);
        let texts: Vec<_> = result.barcodes.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(
            texts,
            ["010331234567890321UPPER", "010501234567890021LOWER"]
        );
    }

    #[test]
    fn a_databar_symbol_takes_a_component_only_when_linked() {
        let databar = |linked| Barcode {
            linked,
            gs1: Some(true),
            ..read(Format::DataBar, "0100012345678905", EAN)
        };
        let mut result = scan(vec![
            databar(false),
            read(Format::Gs1Composite, "10ABC", CC),
        ]);
        pair(&mut result, GS1_COMPOSITE | Format::DataBar as u64, true);
        assert_eq!(result.barcodes.len(), 1);
        assert_eq!(result.barcodes[0].format, Format::DataBar);
        assert_eq!(result.undecoded.len(), 1);

        let mut result = scan(vec![databar(true), read(Format::Gs1Composite, "10ABC", CC)]);
        pair(&mut result, GS1_COMPOSITE, false);
        assert_eq!(result.barcodes.len(), 1);
        // The GTIN field has a predefined length: no GS follows it.
        assert_eq!(result.barcodes[0].text, "010001234567890510ABC");
        assert_eq!(
            result.barcodes[0].composite,
            Some(Composite {
                linear_format: Format::DataBar,
                linear_length: 16,
            })
        );
    }

    #[test]
    fn keeps_selected_linear_reads_and_needs_gs1_128() {
        let mut result = scan(vec![
            read(Format::Code128, "10ABC", EAN),
            read(Format::Gs1Composite, "21X", CC),
            read(
                Format::Ean8,
                "12345670",
                [[0., 0.], [60., 0.], [60., 40.], [0., 40.]],
            ),
        ]);
        pair(&mut result, GS1_COMPOSITE | Format::Code128 as u64, false);
        let formats: Vec<_> = result.barcodes.iter().map(|b| b.format).collect();
        assert_eq!(formats, [Format::Code128]);
    }

    /// A grey frame of bars two pixels wide over the rows `bars`, with more
    /// print over the rows `print`.
    fn frame(bars: [usize; 2], print: Option<[usize; 2]>) -> Vec<u8> {
        let mut data = vec![255u8; 400 * 400];
        for rows in std::iter::once(bars).chain(print) {
            for y in rows[0]..rows[1] {
                for x in (100..290).filter(|x| x / 2 % 2 == 0) {
                    data[y * 400 + x] = 0;
                }
            }
        }
        data
    }

    fn copy(data: &[u8]) -> Option<Copy> {
        let image = Image {
            data,
            width: 400,
            height: 400,
            channels: 1,
            stride: 400,
        };
        // 95 modules of two pixels.
        Copy::new(image, &EAN, 95., false)
    }

    #[test]
    fn no_copy_without_print_beside_the_symbol() {
        assert!(copy(&frame([200, 300], None)).is_none());
        // Less than a component: two modules of print right above.
        assert!(copy(&frame([196, 300], None)).is_none());
        // Print beyond the quiet space does not count.
        assert!(copy(&frame([200, 300], Some([150, 180]))).is_none());
        assert!(copy(&vec![255; 400 * 400]).is_none());
    }

    #[test]
    fn copy_covers_the_print_on_its_side_only() {
        let copy = copy(&frame([200, 300], Some([150, 198]))).expect("print above");
        // Twice enlarged: 4 pixels a module.
        assert!((copy.reduction() - 0.5).abs() < 1e-9);
        let top = copy.point([0., 0.]);
        let bottom = copy.point(copy.size.map(usize_f64));
        // Fifty pixels of print and four modules of quiet space above.
        assert!((top[1] - 142.).abs() <= 2., "{top:?}");
        assert!((bottom[1] - 300.).abs() <= 2., "{bottom:?}");
        // Twenty modules beyond either end.
        assert!((top[0] - 60.).abs() <= 2. && (bottom[0] - 330.).abs() <= 2.);
        // The same symbol upside down has the print after its far edge.
        let image = frame([200, 300], Some([302, 350]));
        let copy = self::copy(&image).expect("print below");
        assert!((copy.point([0., 0.])[1] - 200.).abs() <= 2.);
        let bottom = copy.point(copy.size.map(usize_f64));
        assert!((bottom[1] - 358.).abs() <= 2., "{bottom:?}");
    }
}
