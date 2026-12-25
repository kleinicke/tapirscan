//! Where the parts of stacked `DataBar` symbols lie on the scan lines.

use crate::multiformat::numeric::usize_f32;
use crate::multiformat::regions::bounds;

/// The runs on one scan line.
#[derive(Clone, Copy)]
pub struct ScanLine<'a> {
    pub runs: &'a [f32],
    pub offsets: &'a [usize],
    pub first_black: bool,
    /// Whether half a stacked symbol may be light on dark, too: read backwards with its colours
    /// swapped, a half is one of the other side, which only its margins tell apart.
    pub light: bool,
    /// Whether the runs are listed from the end of the line on.
    pub reverse: bool,
    pub length: usize,
    /// The place of the line's first pixel along it, and of the line across.
    pub start: f32,
    pub cross: f32,
    pub line: usize,
    /// The distance to the next line.
    pub step: f32,
}

/// Where neighbouring lines read the same part of a symbol: `along` the lines and across them.
#[derive(Clone, Copy)]
pub(crate) struct Place {
    /// Its ends on the first and on the last of the lines.
    pub first: [f32; 2],
    pub last: [f32; 2],
    /// The least start and the greatest end on all of them.
    pub lo: f32,
    pub hi: f32,
    /// The first and the last line.
    pub top: f32,
    pub bottom: f32,
    /// Read right to left: the symbol lies upside down along the scan angle.
    pub reverse: bool,
    pub support: usize,
    pub line: usize,
}

impl Place {
    /// The place of the runs `from..to` of `line`.
    pub(crate) fn new(line: &ScanLine<'_>, from: usize, to: usize) -> Self {
        let (from, to) = (line.offsets[from], line.offsets[to]);
        let ends = if line.reverse {
            [line.length - to, line.length - from]
        } else {
            [from, to]
        };
        let ends = ends.map(|end| usize_f32(end) + line.start);
        Self {
            line: line.line,
            ..Self::upright(ends, [line.cross; 2], 1, line.reverse)
        }
    }

    pub(crate) fn upright(
        ends: [f32; 2],
        [top, bottom]: [f32; 2],
        support: usize,
        reverse: bool,
    ) -> Self {
        Self {
            first: ends,
            last: ends,
            lo: ends[0],
            hi: ends[1],
            top,
            bottom,
            reverse,
            support,
            line: 0,
        }
    }

    /// Takes in the place `next`, if it lies on one of the next lines, up to `reach` further
    /// across, and its ends are those of this one but for a fifth of its width.
    pub(crate) fn join(&mut self, next: &Self, reach: f32) -> bool {
        let slack = (next.hi - next.lo) * 0.2;
        if self.reverse != next.reverse
            || (self.lo - next.lo).abs() >= slack
            || (self.hi - next.hi).abs() >= slack
            || next.top - self.bottom > reach
        {
            return false;
        }
        if self.line != next.line {
            self.support += 1;
            self.line = next.line;
            self.bottom = next.bottom;
            self.lo = self.lo.min(next.lo);
            self.hi = self.hi.max(next.hi);
            self.last = next.last;
        }
        true
    }

    /// How far its ends move along the lines from the first line to the last.
    fn shift(&self) -> f32 {
        (self.last[0] - self.first[0] + self.last[1] - self.first[1]) / 2.
    }

    /// How far its ends move along the lines per pixel across: zero upright, the tangent of its
    /// tilt against the lines.
    fn slant(&self) -> f32 {
        if self.bottom > self.top {
            self.shift() / (self.bottom - self.top)
        } else {
            0.
        }
    }

    pub(crate) fn corners(&self) -> [[f32; 2]; 4] {
        let ([a, b], [d, c]) = (self.first, self.last);
        [
            [a, self.top],
            [b, self.top],
            [c, self.bottom],
            [d, self.bottom],
        ]
    }

    /// Its middle along and across the lines.
    pub(crate) fn middle(&self) -> [f32; 2] {
        [
            f32::midpoint(self.lo, self.hi),
            f32::midpoint(self.top, self.bottom),
        ]
    }

    /// The middles of its ends on the first and on the last line.
    pub(crate) fn middles(&self) -> [[f32; 2]; 2] {
        let middle = |[a, b]: [f32; 2]| f32::midpoint(a, b);
        [
            [middle(self.first), self.top],
            [middle(self.last), self.bottom],
        ]
    }
}

/// The slant of the taller of two places.
pub(crate) fn taller_slant(a: &Place, b: &Place) -> f32 {
    if a.bottom - a.top >= b.bottom - b.top {
        a.slant()
    } else {
        b.slant()
    }
}

/// The common slant of `places`.
pub(crate) fn common_slant(places: &[Place]) -> f32 {
    let shift: f32 = places.iter().map(Place::shift).sum();
    let height: f32 = places.iter().map(|place| place.bottom - place.top).sum();
    // The ends sit on whole pixels, so a shift of a pixel or two over a short
    // span, as on the low rows of truncated stacked symbols, is mostly noise:
    // shrink it toward upright.
    let noise = 4. * usize_f32(places.len());
    if height > 0. {
        shift / height * (shift * shift / (shift * shift + noise))
    } else {
        0.
    }
}

/// The point `x` along the lines and `y` across them, given across and along bars at `slant`
/// to the lines.
fn on_bars([x, y]: [f32; 2], slant: f32) -> [f32; 2] {
    let norm = slant.hypot(1.);
    [(x - slant * y) / norm, (slant * x + y) / norm]
}

/// The least and the greatest place of `points` across and along bars at `slant` to the lines.
pub(crate) fn bar_bounds(points: &[[f32; 2]], slant: f32) -> [[f32; 2]; 2] {
    let points: Vec<_> = points.iter().map(|&point| on_bars(point, slant)).collect();
    bounds(&points)
}

/// The smallest box along the bars that holds every place, padded by half a line `step` along
/// them. Lines at a slant to the bars see it tilted by the common slant of the places.
pub(crate) fn outline(places: &[Place], step: f32) -> [[f32; 2]; 4] {
    let slant = common_slant(places);
    let corners: Vec<_> = places.iter().flat_map(Place::corners).collect();
    let [[left, top], [right, bottom]] = bar_bounds(&corners, slant);
    let (top, bottom) = (top - step / 2., bottom + step / 2.);
    [[left, top], [right, top], [right, bottom], [left, bottom]].map(|point| on_bars(point, -slant))
}
