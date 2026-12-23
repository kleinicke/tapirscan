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
#[cfg(any(test, not(feature = "mode-low")))]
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
