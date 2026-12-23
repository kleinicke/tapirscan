//! A second look at a row of bars that goes on beyond an end, as where the edge of a cast
//! shadow merges bars: a straight copy of the row and of what lies beyond that end, cut
//! halfway between the paper and the ink right there.
//! And a look at the paper beyond both ends of a row that nothing else shows to be whole.
use crate::multiformat::four_state::{self, Row};
use crate::multiformat::gray_sample::bilinear;
use crate::multiformat::numeric::{f32_usize, usize_f32};
use crate::multiformat::qr_detect::{homography, map};
use std::collections::VecDeque;

/// Samples along the copy from bar to bar.
const PER_BAR: usize = 8;
/// Bars that a copy has room for: a little more than the longest symbols have.
const BARS: usize = 90;
/// Bars that would fit beyond an end where the row stops.
const QUIET: f32 = 3.;
/// Paper above and below the bars, in shares of their height.
const MARGIN: f32 = 0.4;
/// Most samples across the bars; those of a row are at most 14 pitches tall.
const MAX_HEIGHT: usize = 2 * 14 * PER_BAR;
/// Light of the ink as a share of that of the paper from which on it is no print.
const FAINT: f32 = 0.75;
/// Light of the place of a faint bar as a share of that of the paper.
const FAINT_BAR: f32 = 0.97;
/// The same of a dark object. Shadows are lighter.
const COVER: f32 = 0.35;

/// The rows found in the copy around `row`, or `None` where that is too faint for bars.
pub(crate) fn rows(gray: &[u8], [width, height]: [usize; 2], row: &Row) -> Option<Vec<Row>> {
    // From bar numbers and shares of the height to the image.
    let count = usize_f32(row.bars.len());
    let corners = [[0., 0.], [count, 0.], [count, 1.], [0., 1.]];
    let to_image = homography(corners, row.polygon)?;
    // As far as the row neither shrinks nor grows more than twice.
    let divisor = |bar: f32| 1. + to_image[6] * bar + to_image[7] / 2.;
    let fits = |bar: f32| (0.5..2.).contains(&(divisor(bar) / divisor(count / 2.)));
    let more = BARS.saturating_sub(row.bars.len());
    let reach = |open: bool, side: f32| {
        let end = |bars: f32| count / 2. + side * (count / 2. + bars);
        let bars = (0..=more).map(usize_f32).take_while(|&k| fits(end(k)));
        let far = bars.last().unwrap_or(0.);
        if open { far } else { far.min(QUIET) }
    };
    let (before, after) = (reach(row.open[0], -1.), reach(row.open[1], 1.));
    let at = |bar: f32, y: f32| map(&to_image, count / 2. + bar, y);
    let length = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let per_bar = usize_f32(PER_BAR);
    let tall = per_bar * length(at(0., 0.), at(0., 1.)) / length(at(-0.5, 0.5), at(0.5, 0.5));
    let across = f32_usize((before + count + after) * per_bar);
    let down = f32_usize((1. + 2. * MARGIN) * tall);
    if down > MAX_HEIGHT {
        return None;
    }
    let bar_at = |x: f32| x / per_bar - before;
    let height_at = |y: f32| y / tall - MARGIN;
    let line = |y: f32| -> Vec<f32> {
        let bars = (0..across).map(|x| bar_at(usize_f32(x) + 0.5));
        // Dark beyond the frame, which looks like the edge of a label.
        bars.map(|bar| bilinear(gray, width, height, &to_image, bar, y).unwrap_or(0.))
            .collect()
    };
    // Short bars cross only one of these lines.
    let crossed = [0.25, 0.5, 0.75].map(|y| {
        let line = line(y);
        let [_, paper] = levels(&line);
        let shares = line.iter().zip(paper);
        shares.map(|(light, paper)| light / paper.max(1.)).collect()
    });
    let darkest = |bar: usize| {
        let start = f32_usize((before + usize_f32(bar)) * per_bar);
        let near = |line: &Vec<f32>| {
            line[start..]
                .iter()
                .take(PER_BAR)
                .copied()
                .fold(1., f32::min)
        };
        crossed.iter().map(near).fold(1., f32::min)
    };
    let mut inks: Vec<f32> = (0..row.bars.len()).map(darkest).collect();
    let half = inks.len() / 2;
    let ink = *inks.select_nth_unstable_by(half, f32::total_cmp).1;
    if ink > FAINT {
        return None;
    }
    let mut bits = Vec::with_capacity(across * down);
    for y in 0..down {
        let line = line(height_at(usize_f32(y) + 0.5));
        let [lightest, paper] = levels(&line);
        // Beside the edge of a shadow the bars can be as light as in full light.
        let cuts = paper.iter().zip(&lightest);
        let cuts = cuts.map(|(paper, light)| (paper + ink * light) / 2.);
        bits.extend(line.iter().zip(cuts).map(|(&light, cut)| light < cut));
    }
    let (mut rows, _) = four_state::rows(&bits, across, down, row.two_state);
    for corner in rows.iter_mut().flat_map(|row| &mut row.polygon) {
        *corner = map(&to_image, bar_at(corner[0]), height_at(corner[1]));
    }
    Some(rows)
}

/// Whether `row` may go on beyond its start or its end: the frame ends before the next bar,
/// the place of that bar is darker than the paper above and below it, or a dark object can
/// cover it.
pub(crate) fn goes_on(gray: &[u8], [width, height]: [usize; 2], row: &Row) -> bool {
    // From bar numbers and shares of the height to the image.
    let count = usize_f32(row.bars.len());
    let corners = [[0., 0.], [count, 0.], [count, 1.], [0., 1.]];
    let Some(to_image) = homography(corners, row.polygon) else {
        return true;
    };
    [(0., -1.), (count, 1.)].iter().any(|&(end, outwards)| {
        let light =
            |bars: f32, y: f32| bilinear(gray, width, height, &to_image, end + outwards * bars, y);
        // For the length of a bar.
        let mean = |from: f32, middle: f32| {
            let steps = (0..32_u8).map(|i| [i % 8, i / 8].map(f32::from));
            let places = steps.map(|[i, k]| (from + 0.125 * i, middle - 0.09 + 0.06 * k));
            let (sum, count) = places
                .filter_map(|(bars, y)| light(bars, y))
                .fold((0., 0.), |(sum, count), light| (sum + light, count + 1.));
            (count > 0.).then(|| sum / count)
        };
        let paper = |from: f32| [-0.25, 1.25].map(|y| mean(from, y)).into_iter().flatten();
        // Blur of the outer bar ends before the middle of the next one. Every bar crosses the
        // middle.
        let (next, own) = (paper(0.6).reduce(f32::min), paper(-1.5).reduce(f32::max));
        match (next, own, mean(0.6, 0.5)) {
            (Some(next), Some(own), Some(bar)) => bar < (FAINT_BAR * next).max(COVER * own),
            _ => true,
        }
    })
}

/// The lightest within a bar's distance of each sample of `line`, and the paper there: the
/// darkest of those within that distance, which leaves out bars but keeps the steps of a shadow.
fn levels(line: &[f32]) -> [Vec<f32>; 2] {
    let lightest = extremes(line, PER_BAR, |new, old| new >= old);
    let paper = extremes(&lightest, PER_BAR, |new, old| new <= old);
    [lightest, paper]
}

/// For each sample the one within `reach` that `beats` the others.
fn extremes(line: &[f32], reach: usize, beats: impl Fn(f32, f32) -> bool) -> Vec<f32> {
    let mut best: VecDeque<usize> = VecDeque::new();
    let mut out = Vec::with_capacity(line.len());
    for i in 0..line.len() + reach {
        if let Some(&new) = line.get(i) {
            while best.back().is_some_and(|&old| beats(new, line[old])) {
                best.pop_back();
            }
            best.push_back(i);
        }
        if i >= reach {
            if best[0] + reach < i - reach {
                best.pop_front();
            }
            out.push(line[best[0]]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::four_state::Bar;

    #[test]
    fn levels_leave_out_bars_but_keep_the_edge_of_a_shadow() {
        let paper = |x: usize| if x < 62 { 200. } else { 80. };
        let bar = |x: usize| x % PER_BAR < 4 && (20..100).contains(&x);
        let ink = |x: usize| if bar(x) { 0.2 } else { 1. };
        let line: Vec<f32> = (0..120).map(|x| ink(x) * paper(x)).collect();
        let expected: Vec<f32> = (0..120).map(paper).collect();
        assert_eq!(levels(&line)[1], expected);
    }

    #[test]
    fn faint_and_very_tall_rows_have_no_copy() {
        let size = [400, 240];
        let row = |tall: f32| Row {
            bars: vec![Bar::Full; 20],
            polygon: [
                [100., 20.],
                [260., 20.],
                [260., 20. + tall],
                [100., 20. + tall],
            ],
            open: [false, true],
            two_state: false,
        };
        let gray = |ink: u8| -> Vec<u8> {
            let bar = |i: usize| (100..260).contains(&(i % 400)) && i % 8 < 4;
            (0..400 * 240)
                .map(|i| if bar(i) { ink } else { 200 })
                .collect()
        };
        assert!(rows(&gray(140), size, &row(40.)).is_some());
        assert!(rows(&gray(160), size, &row(40.)).is_none());
        assert!(rows(&gray(140), size, &row(180.)).is_none());
    }
}
