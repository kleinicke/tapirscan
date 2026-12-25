//! The rows and columns of a whole frame, read as run lengths by the linear readers.

use crate::Format;
use crate::multiformat::numeric::{f32_isize, f32_u8, f32_usize, usize_f32};
use crate::multiformat::regions::{Regions, box_holds, center};
use crate::multiformat::sampling::Gray;
use crate::multiformat::{
    Detection, databar, expanded, linear, linear_geometry, paper, refine_run_offsets_into,
    reverse_runs, run_offsets_into, runs_into, threshold_into,
};
use std::ops::Range;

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

    fn finish(&self, vertical: bool, step: f32) -> impl Iterator<Item = Detection> {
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

/// Where a row or a part of one lies.
#[derive(Clone, Copy)]
struct Place {
    /// Its number, counted across the frame.
    line: usize,
    cross: f32,
    /// How far apart the lines are.
    step: f32,
    /// Where it starts along the line.
    start: f32,
}

impl Line {
    /// Loads the pixels of `image`, `width` wide, `along` the line at `cross`.
    fn load(
        &mut self,
        image: &[u8],
        width: usize,
        vertical: bool,
        along: Range<usize>,
        cross: f32,
    ) {
        self.row.clear();
        let line = f32_usize(cross.abs().round());
        if vertical {
            let pixels = image[along.start * width + line..].iter().step_by(width);
            self.row.extend(pixels.take(along.len()));
        } else {
            let start = line * width;
            self.row
                .extend_from_slice(&image[start + along.start..start + along.end]);
        }
    }

    /// Whether the row, turned if `reverse`, starts with a bar.
    fn first_black(&self, reverse: bool) -> bool {
        let first = if reverse {
            self.bits.last()
        } else {
            self.bits.first()
        };
        *first.expect("a row has pixels")
    }

    /// Shows the row to `stacked` in the direction in which its runs lie, `reverse` if turned.
    fn show(&self, mask: u64, place: Place, reverse: bool, stacked: &mut Stacked) {
        let scan = databar::ScanLine {
            runs: &self.refined,
            offsets: &self.offsets,
            first_black: self.first_black(reverse),
            light: true,
            reverse,
            length: *self.offsets.last().expect("a row ends"),
            start: place.start,
            cross: place.cross,
            line: place.line,
            step: place.step,
        };
        stacked.observe(mask, scan);
    }

    /// Makes one pixel, their mean, of every `N`.
    fn shrink<const N: u16>(&mut self) {
        let mean = |pixels: &[u8]| pixels.iter().map(|&v| u16::from(v)).sum::<u16>() / N;
        let groups = self.row.chunks_exact(usize::from(N));
        // The mean of bytes fits into the low one.
        self.row = groups.map(|group| mean(group).to_le_bytes()[0]).collect();
    }

    fn split(&mut self) {
        threshold_into(&self.row, 0, &mut self.bits);
        run_offsets_into(&self.bits, &mut self.offsets);
        refine_run_offsets_into(&self.offsets, &self.row, false, &mut self.refined);
    }

    /// Shows the row to `stacked` in both directions.
    fn observe(&mut self, mask: u64, place: Place, stacked: &mut Stacked) {
        self.split();
        self.show_both(mask, place, stacked);
    }

    /// Shows the runs of the row to `stacked` in both directions.
    fn show_both(&mut self, mask: u64, place: Place, stacked: &mut Stacked) {
        self.show(mask, place, false, stacked);
        let length = *self.offsets.last().expect("a row ends");
        reverse_runs(&mut self.refined, &mut self.offsets, length);
        self.show(mask, place, true, stacked);
    }

    /// Shows a row in uneven light to `stacked` in both directions, as if its paper were equally
    /// light all along.
    fn observe_levelled(&mut self, mask: u64, place: Place, stacked: &mut Stacked) {
        const BLOCK: usize = 8;
        // Rows of modules that two lines cross are at least `2 / 7` lines wide per module.
        let shrunk = (f32_usize(place.step) / 5).max(1);
        match shrunk {
            1 => {}
            2 => self.shrink::<2>(),
            _ => self.shrink::<3>(),
        }
        let Some(gains) = paper::gains(&self.row, BLOCK, BLOCK) else {
            return;
        };
        for (light, gain) in self.row.iter_mut().zip(gains) {
            *light = f32_u8(f32::from(*light) * gain);
        }
        self.split();
        for offset in &mut self.offsets {
            *offset *= shrunk;
        }
        for run in &mut self.refined {
            *run *= usize_f32(shrunk);
        }
        self.show_both(mask, place, stacked);
    }

    /// The reads of line `line`, at `cross`, in both directions with their pixel intervals.
    fn read(
        &mut self,
        mask: u64,
        place: Place,
        stacked: &mut Stacked,
        limited: &mut bool,
    ) -> Vec<(linear::Read, usize, usize)> {
        let length = self.row.len();
        self.split();
        let codabar = mask & linear::CODABAR;
        if codabar != 0 {
            runs_into(&self.bits, &mut self.whole, &mut self.whole_offsets);
        }
        let mut found = Vec::new();
        for reverse in [false, true] {
            let mut selected = mask;
            let first_black = self.first_black(reverse);
            if reverse {
                // A Pharmacode value depends on the reading direction.
                selected &= !linear::PHARMACODE;
                reverse_runs(&mut self.refined, &mut self.offsets, length);
                self.whole.reverse();
            }
            self.show(mask, place, reverse, stacked);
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
    // Every how many lines a row is also read as if its light were even: that costs most in a large
    // frame, but the lines of half a symbol lie at most three steps apart.
    let every = (width.min(height) / 700).clamp(1, 3);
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
        let length = if vertical { height } else { width };
        let mut stacked = Stacked::default();
        let mut cross = first + (step * 0.5).min((last - first) * 0.5);
        while cross <= last {
            line.load(image, width, vertical, 0..length, cross);
            lines += 1;
            if line.row.len() >= 40 && line.row.iter().any(|&v| v != line.row[0]) {
                let place = Place {
                    line: lines,
                    cross,
                    step,
                    start: 0.,
                };
                let reads = line.read(mask, place, &mut stacked, &mut regions.limited);
                // The low rows of stacked symbols often have no box that is read again.
                let low = mask & (linear::DATA_BAR | linear::DATA_BAR_EXPANDED);
                if low != 0 && lines % every == 0 {
                    line.observe_levelled(low, place, &mut stacked);
                }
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
        let apart = step;
        let mut found: Vec<Detection> = stacked.finish(vertical, step).collect();
        let is_known = |found: &[Detection], place| {
            let mut found = found.iter();
            found.any(|read| box_holds(&read.polygon, place, 0.))
        };
        let is_read = |place| is_known(&found, on_frame(vertical, place));
        for half in stacked.omni.alone(is_read) {
            let databar::Place {
                lo,
                hi,
                top,
                bottom,
                ..
            } = half;
            // Two rows of a symbol lie at most nine modules apart, and a half is 46 wide.
            let module = (hi - lo) / 46.;
            let [top, bottom] = [top - 9. * module, bottom + 9. * module];
            let step = (1.5 * module).max((bottom - top) / 64.).max(1.);
            if step >= apart || is_known(&found, on_frame(vertical, half.middle())) {
                continue;
            }
            let [from, to] = [lo - 4. * module, hi + 4. * module];
            let along = f32_usize(from.max(0.))..f32_usize(to).min(length);
            let mut beside = Stacked::default();
            let mut cross = top.max(first);
            while cross <= bottom.min(last) {
                line.load(image, width, vertical, along.clone(), cross);
                lines += 1;
                let place = Place {
                    line: lines,
                    cross,
                    step,
                    start: usize_f32(along.start),
                };
                line.observe(linear::DATA_BAR, place, &mut beside);
                line.observe_levelled(linear::DATA_BAR, place, &mut beside);
                cross += step;
            }
            for read in beside.finish(vertical, step) {
                if !is_known(&found, center(&read.polygon)) {
                    found.push(read);
                }
            }
        }
        assembled.append(&mut found);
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
    use crate::multiformat::databar::tests::{finders_of, halves_of};
    use crate::multiformat::formats::{CODE39, DATA_BAR};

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

    /// Whether the module at `[x, y]` of a stacked symbol with rows of 5 and 7 modules is a bar.
    fn symbol(characters: [usize; 4]) -> impl Fn([usize; 2]) -> bool {
        let [above, below] = halves_of(characters).map(|widths| {
            let bars = widths.iter().zip([true, false].into_iter().cycle());
            let modules = bars.flat_map(|(&width, bar)| std::iter::repeat_n(bar, width.into()));
            modules.collect::<Vec<bool>>()
        });
        move |[x, y]| {
            // The row above starts with a space.
            let module = match y {
                0..5 => x.checked_sub(1).and_then(|x| above.get(x)),
                5..12 => below.get(x),
                _ => None,
            };
            module == Some(&true)
        }
    }

    /// The texts read in a square frame of `side` pixels.
    fn texts(side: usize, pixel: impl Fn([usize; 2]) -> f32) -> Vec<String> {
        let pixels = (0..side * side).map(|i| f32_u8(pixel([i % side, i / side])));
        let image: Vec<u8> = pixels.collect();
        let reads = read(&image, [side; 2], DATA_BAR, &mut Regions::default());
        reads.into_iter().map(|read| read.text).collect()
    }

    /// The reads of a stacked symbol in the middle of a square frame of `side` pixels, with
    /// modules of `module` pixels under light of the lightness `light` of the column.
    fn stacked(side: usize, module: usize, light: impl Fn(usize) -> f32, inverse: bool) -> usize {
        let symbol = symbol([100, 200, 300, 400]);
        let from = [side / 2 - 25 * module, side / 2 - 6 * module];
        let reads = texts(side, |[x, y]| {
            let within = x.checked_sub(from[0]).zip(y.checked_sub(from[1]));
            let bar = within.is_some_and(|(x, y)| symbol([x / module, y / module]));
            light(x) * if bar == inverse { 1. } else { 0.1 }
        });
        reads.len()
    }

    #[test]
    fn stacked_symbols_are_read_light_on_dark_and_in_a_shadow() {
        assert_eq!(stacked(400, 3, |_| 220., false), 1);
        assert_eq!(stacked(400, 3, |_| 220., true), 1);
        let shadow = |x: usize| if x < 200 { 220. } else { 45. };
        assert_eq!(stacked(400, 3, shadow, false), 1);
    }

    /// Lines 16 pixels apart cross each row once.
    #[test]
    fn rows_beside_half_a_stacked_symbol_are_read_closer() {
        assert_eq!(stacked(1080, 4, |_| 220., false), 1);
    }

    /// Read backwards with their colours swapped, the halves of this symbol make up another one.
    #[test]
    fn a_dark_symbol_on_dark_ground_is_not_read_as_a_light_one() {
        let swapped = |&[a, b, c, d]: &[usize; 4]| {
            let finders = finders_of([a, b, c, d]);
            finders_of([c, d, a, b]) == finders % 9 * 9 + finders / 9
        };
        let mut values = (0..161).map(|a| [a, 200, 30, 80]);
        let symbol = symbol(values.find(swapped).expect("one in 79 does"));
        let on = |ground: f32| {
            texts(240, |place| {
                // A margin of a pixel lies around the symbol.
                let Some(place) = place[0].checked_sub(40).zip(place[1].checked_sub(40)) else {
                    return ground;
                };
                match place {
                    (0..152, 0..38) if symbol([place.0.wrapping_sub(1) / 3, place.1 / 3]) => 30.,
                    (0..152, 0..38) => 220.,
                    _ => ground,
                }
            })
        };
        assert_eq!(on(220.).len(), 1);
        assert_eq!(on(30.), on(220.));
    }

    #[test]
    fn low_equal_labels_below_each_other_are_all_read() {
        let symbol = symbol([100, 200, 300, 400]);
        let reads = texts(400, |[x, y]| {
            let bar = x >= 100 && y < 384 && symbol([(x - 100) / 3, y / 3 % 16]);
            if bar { 20. } else { 220. }
        });
        assert_eq!(reads.len(), 8);
    }
}
