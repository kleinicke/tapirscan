//! The dark ground on which a label is cut close beside its bars.
#![forbid(unsafe_code)]
use crate::multiformat::gray_ean::extremes;
use crate::multiformat::numeric::{f32_usize, usize_f32};
use std::ops::Range;

/// Darkness that counts, as a share of that of the bars, and the least width of ground as a
/// multiple of that of the widest bar.
const DARK: f32 = 0.5;
const WIDE: f32 = 2.5;

/// Paint the ground to either side of `dark`, a row that crosses bars between the samples
/// `inner`, like the lightest paper before it. Returns that paper, from the bars to the ground.
pub fn on_paper(dark: &mut [f32], inner: [f32; 2]) -> [Option<Range<usize>>; 2] {
    let n = dark.len();
    let [from, to] = inner.map(|x| f32_usize(x).min(n));
    let (quarter, center) = ((to - from) / 4, usize::midpoint(from, to));
    let (left, right) = dark.split_at_mut(center);
    // Both halves from the middle outwards.
    left.reverse();
    // Light may fall along the row: the limit is that of the outer bars of a half.
    let limits = [&*left, &*right].map(|half| {
        let [paper, ink] = extremes(&half[quarter..2 * quarter]);
        paper + DARK * (ink - paper)
    });
    let widest = [&*left, &*right].into_iter().zip(limits);
    let widest = widest.flat_map(|(half, least)| {
        half[quarter / 2..quarter + quarter / 2]
            .split(move |value| *value <= least)
            .map(<[f32]>::len)
    });
    let wide = f32_usize(WIDE * usize_f32(widest.max().unwrap_or(0)));
    let paint = |(half, least): (&mut [f32], f32)| {
        // Outwards from the last bars, as blurred ones can run together within the symbol.
        let from = (2 * quarter).saturating_sub(wide);
        let mut run = 0;
        let wide = half[from..].iter().position(|value| {
            run = if *value > least { run + 1 } else { 0 };
            run > wide
        });
        // The box of the symbol may already end within the ground.
        let edge = half[..from + wide?].iter().rposition(|v| *v <= least)? + 1;
        let strip = half[..edge]
            .iter()
            .rev()
            .take_while(|value| **value <= least);
        let strip = edge - strip.count()..edge;
        let lightest = strip.clone().min_by(|&a, &b| half[a].total_cmp(&half[b]))?;
        let level = half[lightest];
        half[lightest..].fill(level);
        Some(strip)
    };
    let papers = [(&mut *left, limits[0]), (right, limits[1])].map(paint);
    left.reverse();
    let [left, right] = papers;
    [
        left.map(|paper| center - paper.end..center - paper.start),
        right.map(|paper| center + paper.start..center + paper.end),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAPER: f32 = 20.;
    const INK: f32 = 100.;

    /// Ten bars of four samples, four apart, `margin` samples of paper to either side and
    /// `beside` 40 samples beyond them.
    fn row(margin: usize, beside: f32) -> (Vec<f32>, [f32; 2]) {
        let bars = [[INK; 4], [PAPER; 4]].concat().repeat(10);
        let bars = &bars[..bars.len() - 4];
        let paper = vec![PAPER; margin];
        let row = [&[beside; 40], &paper[..], bars, &paper, &[beside; 40]].concat();
        let from = 40 + margin;
        (row, [from, from + bars.len()].map(usize_f32))
    }

    #[test]
    fn dark_ground_becomes_paper() {
        for margin in [1, 6, 30] {
            let (mut dark, inner) = row(margin, 90.);
            let n = dark.len();
            let papers = on_paper(&mut dark, inner);
            let right = n - 40 - margin..n - 40;
            assert_eq!(papers, [Some(40..40 + margin), Some(right)]);
            assert_eq!(dark, row(margin, PAPER).0);
        }
    }

    #[test]
    fn ground_within_the_box_becomes_paper() {
        let (mut dark, [from, to]) = row(6, 90.);
        let papers = on_paper(&mut dark, [from - 26., to + 26.]);
        assert!(papers.iter().all(Option::is_some));
        assert_eq!(dark, row(6, PAPER).0);
    }

    #[test]
    fn a_row_on_paper_stays() {
        let (mut dark, inner) = row(6, PAPER);
        let papers = on_paper(&mut dark, inner);
        assert_eq!(papers, [None, None]);
        assert_eq!(dark, row(6, PAPER).0);
    }

    #[test]
    fn ground_in_falling_light_becomes_paper() {
        let (dark, inner) = row(6, 90.);
        let n = usize_f32(dark.len());
        let falling = |(x, v): (usize, &f32)| v * (1. - 0.6 * usize_f32(x) / n);
        let mut dark: Vec<f32> = dark.iter().enumerate().map(falling).collect();
        assert!(on_paper(&mut dark, inner).iter().all(Option::is_some));
    }
}
