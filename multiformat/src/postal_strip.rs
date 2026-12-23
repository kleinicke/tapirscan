//! A second look at a row of bars that goes on beyond an end, as where the edge of a cast
//! shadow merges bars: a straight copy of the row and of what lies beyond that end, cut
//! halfway between the paper and the ink right there.
use crate::four_state::{self, Row};
use crate::gray_sample::bilinear;
use crate::numeric::{f32_usize, usize_f32};
use crate::qr_detect::{homography, map};
use std::collections::VecDeque;

/// Samples along the copy from bar to bar.
const PER_BAR: usize = 8;
/// Bars that a copy has room for: a little more than the longest symbols have.
const BARS: usize = 90;
/// Bars that would fit beyond an end where the row stops.
const QUIET: f32 = 3.;
/// Paper above and below the bars, in shares of their height.
const MARGIN: f32 = 0.4;
/// Light of the ink as a share of that of the paper from which on it is no print.
const FAINT: f32 = 0.75;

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
    let bar_at = |x: f32| x / per_bar - before;
    let height_at = |y: f32| y / tall - MARGIN;
    let line = |y: f32| -> Vec<f32> {
        let bars = (0..across).map(|x| bar_at(usize_f32(x) + 0.5));
        // Beyond the frame the row may go on.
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

    #[test]
    fn levels_leave_out_bars_but_keep_the_edge_of_a_shadow() {
        let paper = |x: usize| if x < 62 { 200. } else { 80. };
        let bar = |x: usize| x % PER_BAR < 4 && (20..100).contains(&x);
        let ink = |x: usize| if bar(x) { 0.2 } else { 1. };
        let line: Vec<f32> = (0..120).map(|x| ink(x) * paper(x)).collect();
        let expected: Vec<f32> = (0..120).map(paper).collect();
        assert_eq!(levels(&line)[1], expected);
    }
}
