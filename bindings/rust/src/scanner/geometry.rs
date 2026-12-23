pub(crate) fn lerp(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// `hypot` uses only magnitudes, so argument order does not change the result.
pub(crate) fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub(crate) fn signed_area(points: &[[f64; 2]]) -> f64 {
    if points.is_empty() {
        return 0.0;
    }
    points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let q = points[(i + 1) % points.len()];
            p[0] * q[1] - q[0] * p[1]
        })
        .sum::<f64>()
        / 2.0
}

/// Whether two reads of one payload are adjacent strips of a single symbol: parallel scan axes
/// (longest edges within 5 degrees), sharing at least half the shorter read along that axis and
/// less than 5% of the longer read's length apart across the bars. Separately printed equal
/// symbols sit further apart than that.
pub(crate) fn adjacent_strips(a: &crate::scanner::Quad, b: &crate::scanner::Quad) -> bool {
    let axis = |q: &crate::scanner::Quad| {
        (0..4)
            .map(|k| [q[(k + 1) % 4][0] - q[k][0], q[(k + 1) % 4][1] - q[k][1]])
            .max_by(|x, y| x[0].hypot(x[1]).total_cmp(&y[0].hypot(y[1])))
            .unwrap_or([0., 0.])
    };
    let (ea, eb) = (axis(a), axis(b));
    let (la, lb) = (ea[0].hypot(ea[1]), eb[0].hypot(eb[1]));
    if la < 1e-6
        || lb < 1e-6
        || (ea[0] * eb[1] - ea[1] * eb[0]).abs() / (la * lb) > 5_f64.to_radians().sin()
    {
        return false;
    }
    let (u, n) = ([ea[0] / la, ea[1] / la], [-ea[1] / la, ea[0] / la]);
    let span = |q: &crate::scanner::Quad, d: [f64; 2]| {
        q.iter()
            .map(|p| p[0] * d[0] + p[1] * d[1])
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(v), hi.max(v))
            })
    };
    let ((a0, a1), (b0, b1)) = (span(a, u), span(b, u));
    let shared = a1.min(b1) - a0.max(b0);
    let ((c0, c1), (d0, d1)) = (span(a, n), span(b, n));
    let gap = (d0 - c1).max(c0 - d1);
    shared >= 0.5 * (a1 - a0).min(b1 - b0) && gap < 0.05 * la.max(lb)
}

/// What the `reads` on `quad` leave of it along its first side: the parts at least half as
/// long as the shortest read, or all of it without one. An end of `quad` may cut a symbol, so
/// a part goes on a quarter of the shortest read beyond it.
pub(crate) fn open_parts(
    quad: &crate::scanner::Quad,
    reads: &[crate::scanner::Quad],
) -> Vec<crate::scanner::Quad> {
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

/// The mean of the corners.
pub(crate) fn middle(q: &crate::scanner::Quad) -> [f64; 2] {
    [0, 1].map(|axis| q.iter().map(|p| p[axis]).sum::<f64>() / 4.)
}

/// Same convex clipping and 0.65 reconciliation basis as the research host.
pub(crate) fn overlap_quads(
    first_quad: &crate::scanner::Quad,
    second_quad: &crate::scanner::Quad,
) -> (f64, f64) {
    let first_area = signed_area(first_quad).abs();
    let second_area = signed_area(second_quad).abs();
    if first_area.min(second_area) < 1e-6 {
        return (0.0, 0.0);
    }
    let winding = signed_area(second_quad).signum();
    let mut points = first_quad.to_vec();
    for edge_index in 0..4 {
        if points.is_empty() {
            break;
        }
        let edge_start = second_quad[edge_index];
        let edge_end = second_quad[(edge_index + 1) % 4];
        let side = |point: [f64; 2]| {
            winding
                * ((edge_end[0] - edge_start[0]) * (point[1] - edge_start[1])
                    - (edge_end[1] - edge_start[1]) * (point[0] - edge_start[0]))
        };
        let mut clipped = Vec::new();
        for point_index in 0..points.len() {
            let current = points[point_index];
            let next = points[(point_index + 1) % points.len()];
            let current_side = side(current);
            let next_side = side(next);
            if current_side >= 0.0 {
                clipped.push(current);
            }
            if (current_side >= 0.0) != (next_side >= 0.0) {
                let fraction = current_side / (current_side - next_side);
                clipped.push([
                    current[0] + fraction * (next[0] - current[0]),
                    current[1] + fraction * (next[1] - current[1]),
                ]);
            }
        }
        points = clipped;
    }
    let intersection = first_area.min(second_area).min(signed_area(&points).abs());
    (
        intersection / first_area.min(second_area),
        intersection / first_area,
    )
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
