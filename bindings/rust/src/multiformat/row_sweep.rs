//! The rows and columns of a whole frame, read as run lengths by the linear readers.

use crate::Format;
use crate::multiformat::numeric::{f32_isize, f32_usize, usize_f32};
use crate::multiformat::regions::{Regions, box_holds, center};
use crate::multiformat::sampling::Gray;
use crate::multiformat::{
    Detection, databar, expanded, linear, linear_geometry, refine_run_offsets_into, reverse_runs,
    run_offsets_into, runs_into, threshold_into,
};

/// Equal reads on neighbouring lines.
struct Group {
    /// The lines are columns; `top` and `bottom` count from the right side of the frame.
    vertical: bool,
    read: linear::Read,
    lo: f32,
    hi: f32,
    top: f32,
    bottom: f32,
    support: usize,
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

/// The variance of the brightness across the bars of `group` on the line `cross`.
fn variance(image: &[u8], width: usize, group: &Group, cross: f32) -> f32 {
    const SAMPLES: u8 = 64;
    let [sum, squares] = (0..SAMPLES).fold([0., 0.], |[sum, squares], i| {
        let share = (f32::from(i) + 0.5) / f32::from(SAMPLES);
        let along = group.lo + (group.hi - group.lo) * share;
        let [x, y] = on_frame(group.vertical, [along.floor(), cross]).map(|v| f32_usize(v.round()));
        let level = f32::from(image[y * width + x]);
        [sum + level, squares + level * level]
    });
    let mean = sum / f32::from(SAMPLES);
    squares / f32::from(SAMPLES) - mean * mean
}

/// `DataBar` symbols of several rows, put together from the lines of one direction.
#[derive(Default)]
struct Stacked {
    omni: databar::Stacked,
    expanded: expanded::Stacked,
}

impl Stacked {
    fn observe(&mut self, mask: u64, line: databar::ScanLine<'_>) {
        if mask & linear::DATA_BAR != 0 {
            self.omni.observe(line);
        }
        if mask & linear::DATA_BAR_EXPANDED != 0 {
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
        threshold_into(&self.row, 0, &mut self.bits);
        run_offsets_into(&self.bits, &mut self.offsets);
        refine_run_offsets_into(&self.offsets, &self.row, false, &mut self.refined);
        let codabar = mask & linear::CODABAR;
        if codabar != 0 {
            runs_into(&self.bits, &mut self.whole, &mut self.whole_offsets);
        }
        let mut found = Vec::new();
        for reverse in [false, true] {
            let mut selected = mask;
            let mut first_black = self.bits[0];
            if reverse {
                // A Pharmacode value depends on the reading direction.
                selected &= !linear::PHARMACODE;
                first_black = self.bits[length - 1];
                reverse_runs(&mut self.refined, &mut self.offsets, length);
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
/// symbols go to `regions`.
pub(crate) fn read(
    image: &[u8],
    [width, height]: [usize; 2],
    mask: u64,
    regions: &mut Regions,
) -> Vec<Detection> {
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
                    let new = Group {
                        vertical,
                        read,
                        lo: usize_f32(left),
                        hi: usize_f32(right),
                        top: cross,
                        bottom: cross,
                        support: 1,
                        last_line: lines,
                    };
                    add(&mut groups, new, image, width, step);
                }
            }
            cross += step;
        }
        assembled.extend(stacked.finish(vertical, step));
    }
    let mut reads = detections(groups, image, [width, height], step, regions);
    reads.append(&mut assembled);
    reads
}

/// Join the read of one line, `new`, to the group of the same symbol, or start one. A blank strip
/// between the lines parts equal labels.
fn add(groups: &mut Vec<Group>, new: Group, image: &[u8], width: usize, step: f32) {
    /// Least share of the variance on the lines that read, on one between that shows the bars.
    const FAINT: f32 = 0.1;
    let slack = (new.hi - new.lo) * 0.25;
    let same = groups.iter_mut().find(|g| {
        g.read.format == new.read.format
            && g.read.decoded == new.read.decoded
            && g.read.text == new.read.text
            && g.read.reader_initialization == new.read.reader_initialization
            && g.read.linked == new.read.linked
            && g.vertical == new.vertical
            && (g.lo - new.lo).abs() < slack
            && (g.hi - new.hi).abs() < slack
            && new.top - g.bottom <= step * 3.
            && {
                let least = variance(image, width, &new, new.top) * FAINT;
                let between = 1..f32_usize(new.top - g.bottom).max(1);
                between
                    .map(|i| g.bottom + usize_f32(i))
                    .all(|cross| variance(image, width, &new, cross) >= least)
            }
    });
    let Some(g) = same else {
        groups.push(new);
        return;
    };
    // The first read keeps its start and stop letters.
    if g.last_line != new.last_line {
        g.support += 1;
        g.last_line = new.last_line;
        g.bottom = new.bottom;
        g.lo = g.lo.min(new.lo);
        g.hi = g.hi.max(new.hi);
        g.read.error = g.read.error.min(new.read.error);
    }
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
        let linear::Read {
            format, decoded, ..
        } = g.read;
        let weak = linear::is_unchecked_opt_in(format) || format == Format::MsiPlessey;
        let needed = if weak || !decoded {
            3
        } else if width.min(height) > 4 {
            2
        } else {
            1
        };
        if g.support < needed
            || (!decoded && g.read.error > 0.08)
            || !g.crosses_bars(image, width, height)
        {
            continue;
        }
        let [top, bottom] = [g.top - step * 0.5, g.bottom + step * 0.5];
        let polygon = [[g.lo, top], [g.hi, top], [g.hi, bottom], [g.lo, bottom]]
            .map(|place| on_frame(g.vertical, place));
        let image = Gray::new(image, width, height);
        let polygon = linear_geometry::refine(image, polygon, format == Format::Ean8);
        if !decoded {
            regions.add(format, polygon, 1. - g.read.error, g.support);
            continue;
        }
        let middle = center(&polygon);
        let duplicate = results.iter().any(|r| {
            r.format == format && r.text == g.read.text && box_holds(&r.polygon, middle, step)
        });
        if !duplicate {
            results.push(Detection::from_linear(g.read, polygon, g.support));
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::formats::CODE39;

    /// The lines lie seven rows apart, halfway between two rows.
    #[test]
    fn labels_part_wherever_the_lines_cross_them() {
        /// `-02532876`.
        const BARS: &[u8] = b"1001011011010100101011011010100110110101011001010110110100110101011011001010101011001010110110100101101010100101101101011001101010100101101101";
        const SIZE: [usize; 2] = [480, 450];
        for top in 20..27 {
            let labels = [top..top + 60, top + 66..top + 126];
            let pixel = |i: usize| {
                let [x, y] = [i % SIZE[0], i / SIZE[0]];
                let bar = x.checked_sub(20).and_then(|x| BARS.get(x / 3)) == Some(&b'1');
                let is_dark = bar && labels.iter().any(|rows| rows.contains(&y));
                if is_dark { 20 } else { 230 }
            };
            let image: Vec<u8> = (0..SIZE[0] * SIZE[1]).map(pixel).collect();
            let reads = read(&image, SIZE, CODE39, &mut Regions::default());
            assert_eq!(reads.len(), 2, "from row {top}");
        }
    }
}
