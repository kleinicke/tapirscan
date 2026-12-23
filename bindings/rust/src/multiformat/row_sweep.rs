//! The rows and columns of a whole frame, read as run lengths by the linear readers.

use crate::multiformat::numeric::{f32_isize, f32_usize, usize_f32};
use crate::multiformat::regions::Regions;
use crate::multiformat::{Detection, databar, expanded, linear, linear_geometry};

/// Equal reads on neighbouring lines.
#[expect(
    clippy::struct_excessive_bools,
    reason = "Direction, decode, GS1, reader-initialization and linkage flags are independent."
)]
struct Group {
    /// The lines are columns; `top` and `bottom` count from the right side of the frame.
    vertical: bool,
    decoded: bool,
    codabar_start_stop: Option<&'static str>,
    format: &'static str,
    text: String,
    lo: f32,
    hi: f32,
    top: f32,
    bottom: f32,
    support: usize,
    error: f32,
    gs1: bool,
    reader_initialization: bool,
    linked: bool,
    last_line: usize,
}

impl Group {
    /// Whether the brightness changes along the lines, as across bars. A line through the
    /// ends of the bars can satisfy the guards and check of another format.
    fn crosses_bars(&self, image: &[u8], width: usize, height: usize) -> bool {
        let mut xx = 0f64;
        let mut yy = 0f64;
        let mut xy = 0f64;
        for j in 0_u8..5 {
            for i in 0_u8..64 {
                let along = self.lo + (self.hi - self.lo) * (f32::from(i) + 0.5) / 64.;
                let cross = self.top + (self.bottom - self.top) * (f32::from(j) + 0.5) / 5.;
                let [x, y] = on_frame(self.vertical, [along, cross]).map(|v| f32_isize(v.round()));
                if x < 1 || y < 1 || x >= width.cast_signed() - 1 || y >= height.cast_signed() - 1 {
                    continue;
                }
                let at = y.cast_unsigned() * width + x.cast_unsigned();
                let dx = f64::from(image[at + 1]) - f64::from(image[at - 1]);
                let dy = f64::from(image[at + width]) - f64::from(image[at - width]);
                xx += dx * dx;
                yy += dy * dy;
                xy += dx * dy;
            }
        }
        let anisotropy = (xx - yy).hypot(2. * xy);
        let along = if self.vertical { yy - xx } else { xx - yy };
        anisotropy < (xx + yy) * 0.35 || anisotropy < 100. || along >= anisotropy * 0.55
    }
}

/// `DataBar` symbols of several rows, put together from the lines of one direction.
#[derive(Default)]
struct Stacked {
    omni: databar::Stacked,
    expanded: expanded::Stacked,
}

impl Stacked {
    fn observe(&mut self, mask: u64, line: databar::ScanLine<'_>) {
        if mask & linear::DATABAR != 0 {
            self.omni.observe(line);
        }
        if mask & linear::DATABAR_EXPANDED != 0 {
            self.expanded.observe(line);
        }
    }

    fn finish(self, vertical: bool, step: f32) -> impl Iterator<Item = Detection> {
        let found = self.omni.finish(step).into_iter();
        found
            .chain(self.expanded.finish(step))
            .map(move |mut read| {
                read.polygon = read.polygon.map(|place| on_frame(vertical, place));
                read
            })
    }
}

/// The frame position `along` and `cross` lines that are columns if `vertical`.
fn on_frame(vertical: bool, [along, cross]: [f32; 2]) -> [f32; 2] {
    if vertical {
        [-cross, along]
    } else {
        [along, cross]
    }
}

/// Buffers of one line.
#[derive(Default)]
struct Line {
    row: Vec<u8>,
    bits: Vec<bool>,
    offsets: Vec<usize>,
    /// Run lengths with their edges placed between pixels.
    refined: Vec<f32>,
    /// Whole-pixel run lengths, for Codabar.
    whole: Vec<f32>,
    whole_offsets: Vec<usize>,
}

impl Line {
    /// The reads of line `line`, at `cross`, in both directions with their pixel intervals.
    fn read(
        &mut self,
        mask: u64,
        (line, cross, step): (usize, f32, f32),
        stacked: &mut Stacked,
        limited: &mut bool,
    ) -> Vec<(linear::Read, usize, usize)> {
        let length = self.row.len();
        crate::multiformat::threshold_into(&self.row, 0, &mut self.bits);
        crate::multiformat::run_offsets_into(&self.bits, &mut self.offsets);
        crate::multiformat::refine_run_offsets_into(
            &self.offsets,
            &self.row,
            false,
            &mut self.refined,
        );
        let codabar = mask & linear::CODABAR;
        if codabar != 0 {
            crate::multiformat::runs_into(&self.bits, &mut self.whole, &mut self.whole_offsets);
        }
        let mut found = Vec::new();
        for reverse in [false, true] {
            let mut selected = mask;
            let mut first_black = self.bits[0];
            if reverse {
                // A Pharmacode value depends on the reading direction.
                selected &= !linear::PHARMACODE;
                first_black = self.bits[length - 1];
                crate::multiformat::reverse_runs(&mut self.refined, &mut self.offsets, length);
                self.whole.reverse();
            }
            stacked.observe(
                mask,
                databar::ScanLine {
                    runs: &self.refined,
                    offsets: &self.offsets,
                    first_black,
                    reverse,
                    length,
                    start: 0.,
                    cross,
                    line,
                    step,
                },
            );
            let mut reads =
                linear::decode_candidates(&self.refined, first_black, selected, limited);
            if codabar != 0 {
                reads.extend(linear::decode_candidates(
                    &self.whole,
                    first_black,
                    codabar,
                    limited,
                ));
            }
            found.extend(reads.into_iter().map(|read| {
                let [start, end] = [self.offsets[read.start], self.offsets[read.end]];
                if reverse {
                    (read, length - end, length - start)
                } else {
                    (read, start, end)
                }
            }));
        }
        found
    }
}

/// Read `image` along its rows and columns with the linear readers of `mask`. Unread
/// symbols go to `regions`. Returns the reads and the number of lines.
pub(crate) fn read(
    image: &[u8],
    [width, height]: [usize; 2],
    mask: u64,
    regions: &mut Regions,
) -> (Vec<Detection>, usize) {
    let step = usize_f32((width.min(height) / 64).clamp(2, 16));
    let mut groups: Vec<Group> = Vec::new();
    let mut line = Line::default();
    let mut lines = 0;
    let mut assembled = Vec::new();
    for vertical in [false, true] {
        let [first, last] = if vertical {
            [1. - usize_f32(width), 0.]
        } else {
            [0., usize_f32(height) - 1.]
        };
        let mut stacked = Stacked::default();
        let mut cross = first + (step * 0.5).min((last - first) * 0.5);
        while cross <= last {
            line.row.clear();
            if vertical {
                let column = f32_usize((-cross).round());
                let pixels = image[column..].iter().step_by(width).take(height);
                line.row.extend(pixels);
            } else {
                let start = f32_usize(cross.round()) * width;
                line.row.extend_from_slice(&image[start..start + width]);
            }
            lines += 1;
            if line.row.len() >= 40 && line.row.iter().any(|&v| v != line.row[0]) {
                let reads = line.read(
                    mask,
                    (lines, cross, step),
                    &mut stacked,
                    &mut regions.limited,
                );
                for (read, left, right) in reads {
                    let span = [usize_f32(left), usize_f32(right)];
                    add(&mut groups, read, span, vertical, cross, step, lines);
                }
            }
            cross += step;
        }
        assembled.extend(stacked.finish(vertical, step));
    }
    let mut reads = detections(groups, image, [width, height], step, regions);
    reads.append(&mut assembled);
    (reads, lines)
}

/// Join `read` on the line `cross` to the group of the same symbol, or start one.
fn add(
    groups: &mut Vec<Group>,
    read: linear::Read,
    [lo, hi]: [f32; 2],
    vertical: bool,
    cross: f32,
    step: f32,
    line: usize,
) {
    let slack = (hi - lo) * 0.25;
    let same = groups.iter_mut().find(|g| {
        g.format == read.format
            && g.decoded == read.decoded
            && g.text == read.text
            && g.reader_initialization == read.reader_initialization
            && g.linked == read.linked
            && g.vertical == vertical
            && (g.lo - lo).abs() < slack
            && (g.hi - hi).abs() < slack
            && cross - g.bottom <= step * 3.
    });
    if let Some(g) = same {
        // The first read keeps its start and stop letters.
        if g.last_line != line {
            g.support += 1;
            g.last_line = line;
            g.bottom = cross;
            g.lo = g.lo.min(lo);
            g.hi = g.hi.max(hi);
            g.error = g.error.min(read.error);
        }
        return;
    }
    groups.push(Group {
        vertical,
        decoded: read.decoded,
        codabar_start_stop: read.codabar_start_stop,
        format: read.format,
        text: read.text,
        lo,
        hi,
        top: cross,
        bottom: cross,
        support: 1,
        error: read.error,
        gs1: read.gs1,
        reader_initialization: read.reader_initialization,
        linked: read.linked,
        last_line: line,
    });
}

/// The symbols that enough lines agree on, strongest first.
fn detections(
    mut groups: Vec<Group>,
    image: &[u8],
    [width, height]: [usize; 2],
    step: f32,
    regions: &mut Regions,
) -> Vec<Detection> {
    let mut results: Vec<Detection> = Vec::new();
    groups.sort_by_key(|g| std::cmp::Reverse(g.support));
    for g in groups {
        // The unchecked opt-in bar codes and MSI Plessey, whose check digit is
        // optional, need a third agreeing line, as in the localized recovery.
        let weak = linear::is_unchecked_opt_in(g.format) || g.format == "MSIPlessey";
        let needed = if weak || !g.decoded {
            3
        } else if width.min(height) > 4 {
            2
        } else {
            1
        };
        if g.support < needed
            || (!g.decoded && g.error > 0.08)
            || !g.crosses_bars(image, width, height)
        {
            continue;
        }
        let [top, bottom] = [g.top - step * 0.5, g.bottom + step * 0.5];
        let polygon = [[g.lo, top], [g.hi, top], [g.hi, bottom], [g.lo, bottom]]
            .map(|place| on_frame(g.vertical, place));
        let refine = if g.format == "EAN8" {
            linear_geometry::refine_retail
        } else {
            linear_geometry::refine
        };
        let polygon = refine(image, width, height, polygon);
        if !g.decoded {
            regions.add(g.format, polygon, 1. - g.error, g.support);
            continue;
        }
        let center = polygon
            .iter()
            .fold([0., 0.], |p, q| [p[0] + q[0] / 4., p[1] + q[1] / 4.]);
        let duplicate = results.iter().any(|r| {
            r.format == g.format
                && r.text == g.text
                && [0, 1].iter().all(|&axis| {
                    let side = r.polygon.map(|p| p[axis]);
                    center[axis] >= side.into_iter().fold(f32::INFINITY, f32::min) - step
                        && center[axis] <= side.into_iter().fold(f32::NEG_INFINITY, f32::max) + step
                })
        });
        if !duplicate {
            results.push(Detection {
                reader_initialization: g.reader_initialization,
                linked: g.linked,
                codabar_start_stop: g.codabar_start_stop,
                format: g.format.into(),
                text: g.text,
                polygon,
                support: g.support,
                error: g.error,
                gs1: g.gs1,
                ..Detection::default()
            });
        }
    }
    results
}
