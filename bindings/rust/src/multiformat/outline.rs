//! Outlines of regions that may hold a barcode.
#![forbid(unsafe_code)]
pub type Quad = [[f64; 2]; 4];

/// A localized region, not a confirmed barcode instance.
#[derive(Clone, Copy, Debug)]
pub struct Proposal {
    pub polygon: Quad,
    pub score: f64,
}

/// Whether `quad` is a convex quadrilateral with an area, in either winding direction.
pub(crate) fn is_convex(quad: &Quad) -> bool {
    let mut sign = 0.;
    (0..4).all(|i| {
        let (a, b, c) = (quad[i], quad[(i + 1) % 4], quad[(i + 2) % 4]);
        let cross = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
        let same = cross * sign >= 0.;
        sign = cross;
        cross.is_finite() && cross.abs() >= 1e-9 && same
    })
}

/// The area of a polygon, positive when its corners turn from x to y.
pub(crate) fn signed_area(points: &[[f64; 2]]) -> f64 {
    let cross = |p: [f64; 2], q: [f64; 2]| p[0] * q[1] - q[0] * p[1];
    let sides = points.windows(2).map(|side| cross(side[0], side[1]));
    let last = points.len().wrapping_sub(1);
    let closing = points.get(last).map_or(0., |&end| cross(end, points[0]));
    sides.chain([closing]).sum::<f64>() / 2.
}

/// The mean of the corners.
pub(crate) fn middle(q: &Quad) -> [f64; 2] {
    [0, 1].map(|axis| q.iter().map(|p| p[axis]).sum::<f64>() / 4.)
}

/// The area common to two convex quadrilaterals, as shares of the smaller one's area and of
/// the first one's.
pub(crate) fn overlap_quads(first: &Quad, second: &Quad) -> (f64, f64) {
    // Most pairs lie apart, which their upright boxes show at once.
    let is_apart = |axis: usize| {
        let ends = |q: &Quad| {
            let along = q.map(|p| p[axis]);
            let low = along.into_iter().fold(f64::INFINITY, f64::min);
            [low, along.into_iter().fold(f64::NEG_INFINITY, f64::max)]
        };
        let [first, second] = [first, second].map(ends);
        first[1] < second[0] || second[1] < first[0]
    };
    if is_apart(0) || is_apart(1) {
        return (0., 0.);
    }
    let first_area = signed_area(first).abs();
    let second_area = signed_area(second).abs();
    if first_area.min(second_area) < 1e-6 {
        return (0., 0.);
    }
    let winding = signed_area(second).signum();
    // Clip the first by each side of the second in turn.
    let mut points = first.to_vec();
    for i in 0..4 {
        let (from, to) = (second[i], second[(i + 1) % 4]);
        let side = |point: [f64; 2]| {
            winding
                * ((to[0] - from[0]) * (point[1] - from[1])
                    - (to[1] - from[1]) * (point[0] - from[0]))
        };
        let mut clipped = Vec::with_capacity(points.len() + 1);
        for j in 0..points.len() {
            let (here, next) = (points[j], points[(j + 1) % points.len()]);
            let (here_side, next_side) = (side(here), side(next));
            if here_side >= 0. {
                clipped.push(here);
            }
            if (here_side >= 0.) != (next_side >= 0.) {
                let share = here_side / (here_side - next_side);
                clipped.push([
                    here[0] + share * (next[0] - here[0]),
                    here[1] + share * (next[1] - here[1]),
                ]);
            }
        }
        points = clipped;
    }
    let common = first_area.min(second_area).min(signed_area(&points).abs());
    (common / first_area.min(second_area), common / first_area)
}

#[cfg(test)]
mod tests {
    use super::is_convex;

    #[test]
    fn crossed_flat_and_infinite_outlines_are_not_convex() {
        let quad = [[20., 30.], [220., 30.], [180., 130.], [60., 130.]];
        assert!(is_convex(&quad));
        assert!(is_convex(&[quad[3], quad[2], quad[1], quad[0]]));
        assert!(!is_convex(&[quad[0], quad[2], quad[1], quad[3]]));
        assert!(!is_convex(&[[0., 0.], [1., 0.], [2., 0.], [3., 0.]]));
        assert!(!is_convex(&[[f64::NAN; 2]; 4]));
    }
}
