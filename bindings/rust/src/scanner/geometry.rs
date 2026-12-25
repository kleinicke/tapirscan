pub(crate) use crate::multiformat::outline::{middle, overlap_quads, signed_area};
use crate::scanner::Quad;

pub(crate) fn lerp(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// `hypot` uses only magnitudes, so argument order does not change the result.
pub(crate) fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// What the `reads` on `quad` leave of it along its first side: the parts at least half as
/// long as the shortest read, or all of it without one. An end of `quad` may cut a symbol, so
/// a part goes on a quarter of the shortest read beyond it.
pub(crate) fn open_parts(quad: &Quad, reads: &[Quad]) -> Vec<Quad> {
    let [origin, right, far, down] = *quad;
    let u = [right[0] - origin[0], right[1] - origin[1]];
    let v = [down[0] - origin[0], down[1] - origin[1]];
    let turn = u[0] * v[1] - u[1] * v[0];
    let along = |p: [f64; 2]| ((p[0] - origin[0]) * v[1] - (p[1] - origin[1]) * v[0]) / turn;
    let mut taken: Vec<[f64; 2]> = reads
        .iter()
        .filter(|read| {
            let (a, b) = overlap_quads(quad, read);
            a.max(b) > 0.1
        })
        .map(|read| {
            let ends = read.map(along);
            let least = ends.into_iter().fold(f64::INFINITY, f64::min);
            [least, ends.into_iter().fold(f64::NEG_INFINITY, f64::max)]
        })
        .collect();
    let least = taken.iter().map(|[start, end]| (end - start) / 2.);
    let least = least.fold(1., f64::min);
    taken.sort_by(|a, b| a[0].total_cmp(&b[0]));
    taken.push([1., 1.]);
    let more = if taken.len() > 1 { least / 2. } else { 0. };
    let mut from = 0.;
    let mut parts = Vec::new();
    for [start, end] in taken {
        if start - from >= least {
            let from = if from <= 0. { -more } else { from };
            let start = if start >= 1. { 1. + more } else { start };
            let near = [from, start].map(|along| lerp(origin, right, along));
            let away = [start, from].map(|along| lerp(down, far, along));
            parts.push([near[0], near[1], away[0], away[1]]);
        }
        from = from.max(end);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_leave_the_open_parts_of_a_box() {
        // A box turned by 90 degrees, 100 pixels long and 20 wide, and reads on it.
        let part = |from: f64, to: f64| [[20., from], [20., to], [0., to], [0., from]];
        let quad = part(0., 100.);
        assert_eq!(open_parts(&quad, &[]), [quad]);
        let beside = [[60., 0.], [60., 100.], [40., 100.], [40., 0.]];
        assert_eq!(open_parts(&quad, &[beside]), [quad]);
        let parts = open_parts(&quad, &[part(75., 85.), part(20., 40.)]);
        assert_eq!(parts.len(), 3, "{parts:?}");
        // Those at its ends go on for a quarter of the shorter read.
        for (open, [from, to]) in parts.iter().zip([[-2.5, 20.], [40., 75.], [85., 102.5]]) {
            for (a, b) in open.iter().zip(part(from, to)) {
                assert!(distance(*a, b) < 1e-9, "{open:?}");
            }
        }
        // What is left beside a read as long as the box is too short for another.
        assert_eq!(open_parts(&quad, &[part(-5., 95.)]).len(), 0);
    }
}
