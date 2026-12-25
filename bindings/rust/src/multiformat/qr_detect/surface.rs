//! Sampling of QR symbols on curved, creased or slanted surfaces.
//!
//! A flat grid through the finder centres misses the middle of a symbol on a bottle or
//! on crumpled paper by a module or more. A finder pattern is seven modules wide, so it
//! also shows the size and slant of the modules around it. This retry measures that
//! frame at each of the three finders and samples the symbol on the smooth surface
//! through all three, then on one that also passes its alignment patterns, then on one
//! moved to the edges between its modules. It only proposes a grid; the QR payload and
//! error correction validate it.
use super::{Finder, Grid, View, likeness, map, outline, quad_axes};
use crate::multiformat::numeric::{f32_isize, f32_usize, f64_f32, i32_f32, isize_f32, usize_f32};
use crate::multiformat::qr;

/// Degrees of the terms of a [`Surface`]: every power of the two symbol coordinates up
/// to the third degree, see [`terms`].
const DEGREES: [usize; 10] = [0, 1, 1, 2, 2, 2, 3, 3, 3, 3];
const TERMS: usize = DEGREES.len();

/// Weights by degree that keep a surface through the finders flat where nothing bends it,
/// divided by the symbol's area in modules: the same curve takes a large symbol farther out
/// of its plane, while its finders are placed as well as those of a small one. Its place
/// and slant are free: a single finder gives them for the whole symbol.
const FLATNESS: [f64; 4] = [1e-9, 1e-9, 60., 200.];

/// Weight that keeps the plane of a surface from a perspective its finders do not show.
const PERSPECTIVE: f64 = 1e-3;

/// Weights by degree against moving a surface to the edges between its modules.
const STIFFNESS: [f64; 4] = [0.05, 0.05, 0.2, 1.];

/// Weight of an alignment pattern, as much as the nine points of a finder.
const ALIGNMENT_WEIGHT: f32 = 9.;

/// Modules that may differ in a usable frame, of the 33 that a finder pattern of circles
/// shares with one of squares.
const MAX_FINDER_ERRORS: usize = 6;

/// Rounds of [`Surface::follow_edges`], the last ones over the whole symbol.
const ROUNDS: usize = 8;

/// Rows and columns of modules whose edges it looks at, evenly spaced.
const EDGE_ROWS: usize = 45;

/// Largest shift, in modules, of a round after which it looks at the whole symbol, or
/// ends if it did.
const SETTLED: f32 = 1. / 6.;

/// How [`Surface::grow`] goes on: modules to each side of the middle that its first round looks
/// at, their growth from round to round, the rounds over the whole symbol, and the most rows
/// and columns of modules whose edges it looks at.
const GROWN_FROM: f32 = 8.;
const GROWTH: f32 = 1.12;
const GROWN_ROUNDS: usize = 3;
const GROWN_ROWS: f32 = 31.;
/// Modules to each side of the middle from which on it checks where it is.
const CHECKED_REACH: f32 = 20.;

/// Modules around the known patterns that its first round looks at.
const FIRST_REACH: f32 = 10.;

/// Search radius around a predicted alignment centre, in modules.
const SEARCH_MODULES: f32 = 2.5;

/// Mismatches of the 5 x 5 alignment pattern accepted at a found centre.
const MAX_ALIGNMENT_ERRORS: usize = 3;

/// Work of fitting a surface and checking its header, in modules sampled.
const FIT_WORK: usize = 150;

/// A finder pattern's centre and the pixel steps of one module along its two axes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    pub(super) centre: [f32; 2],
    pub(super) axes: [[f32; 2]; 2],
    /// Modules that differ, of those that patterns of squares and circles share.
    pub(super) errors: usize,
    /// Whether the pattern consists of circles, which do not show the way its axes turn.
    round: bool,
}

/// A decoded symbol and its corners.
pub(super) type Read = (qr::Payload, [[f32; 2]; 4]);

/// Whether the module `(x, y)` from the centre of a finder pattern is dark.
fn finder_dark(x: i32, y: i32) -> bool {
    matches!(x.abs().max(y.abs()), 0 | 1 | 3)
}

impl Frame {
    fn at(&self, x: f32, y: f32) -> [f32; 2] {
        let [a, b] = self.axes;
        [0, 1].map(|i| self.centre[i] + x * a[i] + y * b[i])
    }

    /// The frame of `finder`, moved from its central square to the edges between the
    /// rings of its pattern, the inner ones first.
    pub(super) fn of(view: &View<'_>, finder: &Finder) -> Option<Self> {
        let mut frame = Self {
            centre: [finder.x, finder.y],
            axes: quad_axes(finder.quad?).map(|a| a.map(|v| v / 6.)),
            errors: 0,
            round: false,
        };
        for reach in [1.6, 1.6, 2.6, 2.6, 3.6, 3.6, 3.6] {
            let [u, v] = [
                frame.shift(view, [1, 0], reach)?,
                frame.shift(view, [0, 1], reach)?,
            ];
            let [a, b] = frame.axes;
            frame = Self {
                centre: frame.at(u[0], v[0]),
                axes: [
                    [0, 1].map(|i| a[i] * (1. + u[1]) + b[i] * v[1]),
                    [0, 1].map(|i| a[i] * u[2] + b[i] * (1. + v[2])),
                ],
                ..frame
            };
        }
        let mut errors = [0; 2];
        for (x, y) in (0..49_i32).map(|i| (i % 7 - 3, i / 7 - 3)) {
            let corner = x.abs().min(y.abs()) >= 2;
            errors[usize::from(corner)] += usize::from(
                view.pixel(frame.at(i32_f32(x), i32_f32(y))) != Some(finder_dark(x, y)),
            );
        }
        // Circles differ from squares in the 16 modules of the corners.
        frame.errors = errors[0];
        frame.round = errors[1] > 5;
        (frame.errors <= MAX_FINDER_ERRORS).then_some(frame)
    }

    /// How far the pattern's edges between modules one `step` apart lie from this frame,
    /// in modules along the step: at the centre, and its growth along both axes.
    fn shift(&self, view: &View<'_>, step: [i32; 2], reach: f32) -> Option<[f32; 3]> {
        let mut equations = [[0.; 4]; 3];
        for (i, weight) in [0.1, 1., 1.].into_iter().enumerate() {
            equations[i][i] = weight;
        }
        for y in -4..=4 - step[1] {
            for x in -4..=4 - step[0] {
                let dark = finder_dark(x, y);
                let next = [x + step[0], y + step[1]];
                let edge = [i32_f32(x + next[0]) / 2., i32_f32(y + next[1]) / 2.];
                if dark == finder_dark(next[0], next[1]) || edge[0].abs().max(edge[1].abs()) > reach
                {
                    continue;
                }
                let from = self.at(i32_f32(x), i32_f32(y));
                let to = self.at(i32_f32(next[0]), i32_f32(next[1]));
                if view.pixel(from) == Some(dark)
                    && let Some(offset) = edge_offset(view, from, to, 9)
                {
                    accumulate(&mut equations, &[1., edge[0], edge[1]], [offset], 1.);
                }
            }
        }
        solve(equations).map(|[shift]| shift)
    }

    /// This frame with its axes named and turned so that they point along `ex` and `ey`.
    pub(super) fn along(&self, ex: [f32; 2], ey: [f32; 2]) -> Self {
        let [mut a, mut b] = self.axes;
        if self.round {
            // The turn of the circle that points its first axis along `ex`.
            let cross = |p: [f32; 2], q: [f32; 2]| p[0] * q[1] - p[1] * q[0];
            let turn = [cross(ex, b), cross(a, ex)];
            let [cos, sin] = turn.map(|c| c / turn[0].hypot(turn[1]).max(1e-6));
            [a, b] = [
                [0, 1].map(|i| cos * a[i] + sin * b[i]),
                [0, 1].map(|i| cos * b[i] - sin * a[i]),
            ];
        }
        let dot = |p: [f32; 2], q: [f32; 2]| p[0] * q[0] + p[1] * q[1];
        let cosine = |p: [f32; 2], q: [f32; 2]| {
            dot(p, q).abs() / (p[0].hypot(p[1]) * q[0].hypot(q[1])).max(1e-6)
        };
        // The finder pattern looks the same in all four quarter turns.
        let (a, b) = if cosine(a, ex) + cosine(b, ey) >= cosine(b, ex) + cosine(a, ey) {
            (a, b)
        } else {
            (b, a)
        };
        let turned = |v: [f32; 2], e| if dot(v, e) < 0. { v.map(|c| -c) } else { v };
        Self {
            axes: [turned(a, ex), turned(b, ey)],
            ..*self
        }
    }
}

/// How far the colour change between the module centres `p` and `q` lies from the middle
/// between them, in parts of their distance, looking at `points` pixels; `None` where
/// both have the same colour.
pub(crate) fn edge_offset(view: &View<'_>, p: [f32; 2], q: [f32; 2], points: usize) -> Option<f32> {
    let colour = view.pixel(p)?;
    if view.pixel(q)? == colour {
        return None;
    }
    let parts = usize_f32(points + 1);
    let same = (1..=points)
        .filter(|&j| {
            let t = usize_f32(j) / parts;
            view.pixel([0, 1].map(|i| p[i] + t * (q[i] - p[i]))) == Some(colour)
        })
        .count();
    Some((usize_f32(same) + 0.5) / parts - 0.5)
}

/// Adds the weighted equations `row * k = value`, one for each of `values`, to normal
/// equations, whose last columns are the right sides.
fn accumulate<const N: usize, const M: usize, const R: usize>(
    equations: &mut [[f64; M]; N],
    row: &[f32; N],
    values: [f32; R],
    weight: f32,
) {
    for (line, &factor) in equations.iter_mut().zip(row) {
        let factor = f64::from(factor * weight);
        for (cell, &value) in line.iter_mut().zip(row.iter().chain(&values)) {
            *cell += factor * f64::from(value);
        }
    }
}

/// Solves normal equations for each of their right sides.
fn solve<const N: usize, const M: usize, const R: usize>(
    mut equations: [[f64; M]; N],
) -> Option<[[f32; N]; R]> {
    for column in 0..N {
        let pivot = equations[column];
        if pivot[column].abs() < 1e-12 {
            return None;
        }
        for (i, line) in equations.iter_mut().enumerate() {
            if i != column {
                let factor = line[column] / pivot[column];
                for (cell, p) in line.iter_mut().zip(&pivot) {
                    *cell -= factor * p;
                }
            }
        }
    }
    Some(std::array::from_fn(|r| {
        std::array::from_fn(|i| f64_f32(equations[i][N + r] / equations[i][i]))
    }))
}

/// The terms of a [`Surface`] at module coordinates of a symbol of `size` modules.
fn terms(size: usize, [x, y]: [f32; 2]) -> [f32; TERMS] {
    let half = usize_f32(size) / 2.;
    let (u, v) = (x / half - 1., y / half - 1.);
    let (uu, uv, vv) = (u * u, u * v, v * v);
    [1., u, v, uu, uv, vv, uu * u, uu * v, u * vv, vv * v]
}

/// Normal equations of the terms with `weights` by degree on their own size.
fn damped<const M: usize>(weights: [f64; 4]) -> [[f64; M]; TERMS] {
    let mut equations = [[0.; M]; TERMS];
    for (i, degree) in DEGREES.into_iter().enumerate() {
        equations[i][i] = weights[degree];
    }
    equations
}

/// A module position of a symbol seen at a pixel.
struct Pin {
    module: [f32; 2],
    pixel: [f32; 2],
    weight: f32,
}

/// The smooth surface of a symbol of `n` modules: a plane seen in perspective and
/// polynomials of the module coordinates that bend it.
pub(crate) struct Surface {
    n: usize,
    /// What it was fitted to.
    pins: Vec<Pin>,
    /// The plane: a homography from the terms of degree 1 to pixels.
    plane: [f32; 8],
    /// The pixels from the plane to the surface.
    bend: [[f32; TERMS]; 2],
    /// Correction of the module coordinates, in modules.
    modules: [[f32; TERMS]; 2],
}

fn polynomials(k: &[[f32; TERMS]; 2], terms: &[f32; TERMS]) -> [f32; 2] {
    k.map(|k| k.iter().zip(terms).map(|(a, b)| a * b).sum::<f32>())
}

impl Surface {
    /// The flattest surface that passes the finders at the top-left, top-right and
    /// bottom-left corners in their frames.
    fn through(corners: &[Option<Frame>; 3], n: usize) -> Option<Self> {
        let far = usize_f32(n) - 3.5;
        let corners = corners.iter().zip([[3.5, 3.5], [far, 3.5], [3.5, far]]);
        let pins = corners
            .filter_map(|(frame, corner)| Some((frame.as_ref()?, corner)))
            .flat_map(|(frame, [x, y])| {
                (0..9).map(move |i| {
                    let [i, j] = [i % 3, i / 3].map(|k| i32_f32(k - 1) * 3.);
                    Pin {
                        module: [x + i, y + j],
                        pixel: frame.at(i, j),
                        weight: 1.,
                    }
                })
            })
            .collect();
        let mut surface = Self {
            n,
            pins,
            plane: [0.; 8],
            bend: [[0.; TERMS]; 2],
            modules: [[0.; TERMS]; 2],
        };
        surface.fit().then_some(surface)
    }

    /// The flat surface of a symbol of `n` modules that `t` maps from modules to pixels.
    pub(crate) fn flat(t: &[f32; 8], n: usize) -> Self {
        let half = usize_f32(n) / 2.;
        let depth = 1. + half * (t[6] + t[7]);
        // Counted from the middle in halves of the symbol.
        let plane = std::array::from_fn(|i| {
            if i % 3 == 2 {
                (t[i] + half * (t[i - 2] + t[i - 1])) / depth
            } else {
                t[i] * half / depth
            }
        });
        Self {
            n,
            pins: Vec::new(),
            plane,
            bend: [[0.; TERMS]; 2],
            modules: [[0.; TERMS]; 2],
        }
    }

    /// Moves a surface that is right in the middle of the symbol to the edges between the
    /// modules in ever larger squares around the middle. Stops if it no longer `fits` the
    /// modules up to those the square reached, which it checks once, from [`CHECKED_REACH`]
    /// on. Whether it reached the whole symbol.
    pub(crate) fn grow(
        &mut self,
        view: &View<'_>,
        fits: impl FnOnce(&Self, usize) -> bool,
    ) -> bool {
        let half = usize_f32(self.n) / 2.;
        let mut fits = Some(fits);
        let mut reach = GROWN_FROM;
        let mut left = GROWN_ROUNDS;
        while left > 0 {
            let whole = reach.min(half).floor();
            let rows = GROWN_ROWS.min(2. * whole + 1.);
            let step = 2. * whole / (rows - 1.);
            // The terms are parts of the symbol's size: those of a small square weigh as
            // much against bending it as those of the whole symbol.
            let share = f64::from(whole / half);
            let mut part = 1.;
            let stiffness = STIFFNESS.map(|weight| {
                let weight = weight * part;
                part *= share * share;
                weight
            });
            let count = f32_usize(rows);
            let places = (0..count * count).map(|i| {
                [i % count, i / count].map(|i| half + (usize_f32(i) * step - whole).round())
            });
            if self.follow(view, stiffness, places).is_none() {
                return false;
            }
            if whole >= CHECKED_REACH
                && let Some(fits) = fits.take()
                && !fits(self, f32_usize(whole))
            {
                return false;
            }
            left -= usize::from(reach >= half);
            reach *= GROWTH;
        }
        true
    }

    /// Moves the surface to the edges to the right of and below the modules at `places`, and
    /// returns by how many modules at most.
    fn follow(
        &mut self,
        view: &View<'_>,
        stiffness: [f64; 4],
        places: impl Iterator<Item = [f32; 2]>,
    ) -> Option<f32> {
        let nf = usize_f32(self.n);
        let mut equations: [[[f64; TERMS + 1]; TERMS]; 2] = [damped(stiffness); 2];
        for [x, y] in places {
            let centre = self.at(x, y);
            for (axis, equations) in equations.iter_mut().enumerate() {
                let next = if axis == 0 { [x + 1., y] } else { [x, y + 1.] };
                if next[axis] < nf
                    && let Some(offset) = edge_offset(view, centre, self.at(next[0], next[1]), 5)
                {
                    let edge = [f32::midpoint(x, next[0]), f32::midpoint(y, next[1])];
                    accumulate(equations, &terms(self.n, edge), [offset], 1.);
                }
            }
        }
        let mut most = 0_f32;
        for (modules, equations) in self.modules.iter_mut().zip(equations) {
            let [shift] = solve(equations)?;
            most = most.max(shift.iter().map(|k| k.abs()).sum());
            for (k, shift) in modules.iter_mut().zip(shift) {
                *k += shift;
            }
        }
        Some(most)
    }

    /// Fits the plane to the pins, then its bend to what is left. Whether that worked.
    fn fit(&mut self) -> bool {
        // Distances from the first pin in parts of the symbol's size keep the numbers small.
        let [origin, across] = [0, 8].map(|i| self.pins[i].pixel);
        let size = (across[0] - origin[0]).hypot(across[1] - origin[1]) * usize_f32(self.n) / 8.5;
        let mut plane = [[0.; 9]; 8];
        for (i, line) in plane.iter_mut().enumerate() {
            line[i] = if i < 6 { FLATNESS[0] } else { PERSPECTIVE };
        }
        for pin in &self.pins {
            let [_, u, v, ..] = terms(self.n, pin.module);
            let [x, y] = [0, 1].map(|i| (pin.pixel[i] - origin[i]) / size);
            let row = [u, v, 1., 0., 0., 0., -u * x, -v * x];
            accumulate(&mut plane, &row, [x], pin.weight);
            let row = [0., 0., 0., u, v, 1., -u * y, -v * y];
            accumulate(&mut plane, &row, [y], pin.weight);
        }
        let Some([k]) = solve(plane) else {
            return false;
        };
        self.plane = std::array::from_fn(|i| match i {
            0..6 => k[i] * size + origin[i / 3] * [k[6], k[7], 1.][i % 3],
            _ => k[i],
        });
        let area = f64::from(usize_f32(self.n * self.n));
        let mut bend: [[f64; TERMS + 2]; TERMS] = damped(FLATNESS.map(|weight| weight / area));
        for pin in &self.pins {
            let terms = terms(self.n, pin.module);
            let flat = map(&self.plane, terms[1], terms[2]);
            let left = [0, 1].map(|i| pin.pixel[i] - flat[i]);
            accumulate(&mut bend, &terms, left, pin.weight);
        }
        solve(bend).is_some_and(|bend| {
            self.bend = bend;
            true
        })
    }

    /// The pixel position of module coordinates.
    pub(crate) fn at(&self, x: f32, y: f32) -> [f32; 2] {
        let [dx, dy] = polynomials(&self.modules, &terms(self.n, [x, y]));
        let terms = terms(self.n, [x + dx, y + dy]);
        let flat = map(&self.plane, terms[1], terms[2]);
        let bend = polynomials(&self.bend, &terms);
        [flat[0] + bend[0], flat[1] + bend[1]]
    }

    /// Fits the surface to the symbol's alignment patterns too, those nearest the known
    /// finders first: each one found predicts the next ones better. Whether one was found
    /// beside the place where the surface already had it.
    fn follow_alignment(&mut self, view: &View<'_>) -> bool {
        let mut moved = false;
        let centres = qr::alignment_positions((self.n - 17) / 4);
        let last = centres.len().saturating_sub(1);
        let mut order: Vec<[f32; 2]> = (0..=last)
            .flat_map(|j| (0..=last).map(move |i| [i, j]))
            .filter(|at| ![[0, 0], [last, 0], [0, last]].contains(at))
            .map(|at| at.map(|i| usize_f32(centres[i]) + 0.5))
            .collect();
        order.sort_by_cached_key(|at| {
            let away = |pin: &Pin| f32_isize(distance_along(*at, pin.module));
            self.pins.iter().map(away).min()
        });
        for [x, y] in order {
            let guess = self.at(x, y);
            let [ex, ey] = [self.at(x + 1., y), self.at(x, y + 1.)]
                .map(|p| [p[0] - guess[0], p[1] - guess[1]]);
            if let Some(pixel) = alignment_pattern(view, guess, ex, ey) {
                moved |= distance_along(pixel, guess) > 0.;
                self.pins.push(Pin {
                    module: [x, y],
                    pixel,
                    weight: ALIGNMENT_WEIGHT,
                });
                if !self.fit() {
                    return false;
                }
            }
        }
        moved
    }

    /// Moves the surface to the edges between the modules, first of those near the known
    /// patterns, where it is right, then farther out. Whether that moved it.
    fn follow_edges(&mut self, view: &View<'_>, work: &mut usize) -> bool {
        let n = self.n;
        let nf = usize_f32(n);
        let step = n.div_ceil(EDGE_ROWS);
        let rows = n.div_ceil(step);
        let mut moved = false;
        let mut settled = false;
        for round in 0..ROUNDS {
            let reach = if settled {
                nf
            } else {
                FIRST_REACH + (nf - FIRST_REACH) * usize_f32(round) / usize_f32(ROUNDS - 2)
            };
            *work += 3 * rows * rows;
            let near = |place: [f32; 2]| {
                let near = |pin: &Pin| distance_along(place, pin.module) <= reach;
                reach >= nf || self.pins.iter().any(near)
            };
            let places: Vec<[f32; 2]> = (0..rows * rows)
                .map(|i| [i % rows, i / rows].map(|i| usize_f32(i * step) + 0.5))
                .filter(|&place| near(place))
                .collect();
            let Some(most) = self.follow(view, STIFFNESS, places.into_iter()) else {
                return false;
            };
            settled = most <= SETTLED;
            if settled && reach >= nf {
                break;
            }
            moved |= !settled;
        }
        moved
    }
}

/// The larger of the distances between two places along the two axes.
fn distance_along(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).abs().max((a[1] - b[1]).abs())
}

/// The alignment centre nearest `guess` with the fewest pattern mismatches, within
/// [`SEARCH_MODULES`] so that a similar pattern in the data area nearby does not win.
fn alignment_pattern(
    view: &View<'_>,
    guess: [f32; 2],
    ex: [f32; 2],
    ey: [f32; 2],
) -> Option<[f32; 2]> {
    let module = f32::midpoint(ex[0].hypot(ex[1]), ey[0].hypot(ey[1]));
    let step = (module / 3.).max(1.);
    let reach = SEARCH_MODULES * module;
    let steps = f32_isize((reach / step).ceil());
    let mut best: Option<(f32, [f32; 2])> = None;
    for sy in -steps..=steps {
        for sx in -steps..=steps {
            let (dx, dy) = (isize_f32(sx) * step, isize_f32(sy) * step);
            let distance = dx.hypot(dy);
            if distance > reach {
                continue;
            }
            let centre = [guess[0] + dx, guess[1] + dy];
            let errors = (0..25_u8)
                .map(|i| (i32::from(i % 5) - 2, i32::from(i / 5) - 2))
                .filter(|&(x, y)| {
                    let (fx, fy) = (i32_f32(x), i32_f32(y));
                    let p = [0, 1].map(|i| centre[i] + fx * ex[i] + fy * ey[i]);
                    view.pixel(p) != Some(x.abs().max(y.abs()) != 1)
                })
                .take(MAX_ALIGNMENT_ERRORS + 1)
                .count();
            let score = usize_f32(errors) * 3. + distance / module;
            if errors <= MAX_ALIGNMENT_ERRORS && best.is_none_or(|(s, _)| score < s) {
                best = Some((score, centre));
            }
        }
    }
    best.map(|(_, centre)| centre)
}

/// What [`recover`] found.
pub(super) enum Found {
    Read(Read),
    /// The modules of a symbol that does not decode.
    Unread,
    Nothing,
}
impl Found {
    pub(super) fn read(self) -> Option<Read> {
        match self {
            Self::Read(read) => Some(read),
            _ => None,
        }
    }
}

/// Work of a detection, over all its threshold images, that ends its search for surfaces.
pub(super) const WORK: usize = 200_000;

/// Decodes the symbol of `n` modules on the surface through the frames of the finders at
/// its top-left, top-right and bottom-left corners, in both orientations. Adds the
/// modules it sampled to `work`.
pub(super) fn recover(
    view: &View<'_>,
    n: usize,
    corners: &[Option<Frame>; 3],
    work: &mut usize,
) -> Found {
    *work += FIT_WORK;
    let Some(mut surface) = Surface::through(corners, n) else {
        return Found::Nothing;
    };
    // One finder shows the slant of the symbol but not its perspective.
    let mut slant_only = corners.iter().flatten().count() == 1;
    let mut found = Found::Nothing;
    let steps: [fn(&mut Surface, &View<'_>, &mut usize) -> bool; 3] = [
        |_, _, _| true,
        |surface, view, _| surface.follow_alignment(view),
        Surface::follow_edges,
    ];
    for step in steps {
        if !step(&mut surface, view, work) {
            continue;
        }
        let at = |x, y| surface.at(x, y);
        match view.read(n, at) {
            Grid::Read(read) => return Found::Read((read, outline(n, at))),
            Grid::Unread { clean: true, bits } => {
                *work += n * n;
                if likeness(&bits, n).is_some() {
                    found = Found::Unread;
                }
            }
            _ if slant_only => {}
            _ => break,
        }
        slant_only = false;
    }
    found
}

#[cfg(test)]
pub(super) mod tests {
    use super::{FIT_WORK, Found, Frame, View, recover};
    use crate::multiformat::numeric::{f32_usize, usize_f32};
    use crate::multiformat::qr;
    use crate::multiformat::qr_detect::{Grid, Pass, Policy, detect};
    use crate::multiformat::{binarization::Images, regions::Regions};

    pub const TEXT: &str = "TAPIRSCAN ALIGNMENT GRID TEST: VERSION SEVEN";
    /// Version 7-M `TEXT`, one row of 45 modules per entry, left-aligned in 48 bits.
    const SEVEN: [&str; 45] = [
        "fe386b380bf8",
        "829da0939208",
        "ba0c8bca92e8",
        "ba59a1e8dae8",
        "ba86afc23ae8",
        "823d48c88208",
        "feaaaaaaabf8",
        "005f18823000",
        "aa7abff8a890",
        "840e935a2c28",
        "2f24e96a8488",
        "94b88bc52a38",
        "83dbe36f18a8",
        "806f0c45b240",
        "7a39deef3ae8",
        "5046f436d540",
        "e64ede91e768",
        "c4a6533bcdb0",
        "c6572f366710",
        "8c488dc23a38",
        "cfbeafe88fb0",
        "38ca88c238f0",
        "5aeadaeabaa8",
        "f8c2e88568b0",
        "6fbccfdf0f88",
        "24ed50c5cf40",
        "ab8cd5cf75f8",
        "b5fb27325558",
        "4f64a590e7f8",
        "98cd95ba54b0",
        "aa7ba3b2ea10",
        "8007d1463e38",
        "f75c0bef1ab0",
        "fd48794728c0",
        "0a0f9cec3268",
        "79df0eb540c0",
        "9a491f976fe8",
        "00ea68bdc8b8",
        "fe21aab77ac0",
        "825fd8ea48c0",
        "ba908ff8bfc8",
        "ba6823fa6220",
        "ba8a0b128888",
        "82286c452238",
        "fe88b4ef0aa8",
    ];
    pub const SCALE: usize = 6;
    const QUIET: usize = 4;

    fn dark(x: usize, y: usize) -> bool {
        u64::from_str_radix(SEVEN[y], 16).unwrap() >> (47 - x) & 1 == 1
    }

    /// The symbol with `SCALE`-pixel modules in a square gray frame. `source` gives the
    /// module coordinates seen at a point of the flat symbol; `mirror` draws the symbol
    /// transposed, as seen through the back of a label.
    pub fn draw(source: impl Fn(f32, f32) -> [f32; 2], mirror: bool) -> (Vec<u8>, usize) {
        draw_modules(45, dark, source, mirror)
    }

    fn draw_modules(
        n: usize,
        dark: impl Fn(usize, usize) -> bool,
        source: impl Fn(f32, f32) -> [f32; 2],
        mirror: bool,
    ) -> (Vec<u8>, usize) {
        let size = (n + 2 * QUIET + 4) * SCALE;
        let module = |pixel: usize| (usize_f32(pixel) + 0.5) / usize_f32(SCALE) - usize_f32(QUIET);
        let gray = (0..size * size)
            .map(|i| {
                let mut place = source(module(i % size), module(i / size));
                if mirror {
                    place.reverse();
                }
                let within = place.iter().all(|m| (0. ..usize_f32(n)).contains(m));
                let [x, y] = place.map(|m| f32_usize(m.max(0.)));
                if within && dark(x, y) { 30 } else { 220 }
            })
            .collect();
        (gray, size)
    }

    pub fn medium_reads(gray: &[u8], size: usize) -> Vec<String> {
        let mut images = Images::new(gray, size, size);
        let mut regions = Regions::default();
        let (policy, pass) = (Policy::for_mode(1), Pass::standard());
        detect(&mut images, &mut regions, policy, pass)
            .0
            .into_iter()
            .map(|read| read.text)
            .collect()
    }

    #[test]
    fn symbols_on_surfaces_that_are_not_flat_read() {
        // Paper pushed down by one and a half modules inside the lower right quarter; the finders,
        // timing patterns and format information stay in place.
        let bump = |u: f32, v: f32| {
            let (a, b) = (u / 45. - 0.62, v / 45. - 0.62);
            [u, v - 1.5 * (-(a * a + b * b) / 0.045).exp()]
        };
        // A bottle: a cylinder that shows the symbol over 120 degrees.
        let bottle = |u: f32, v: f32| {
            let across = (u / 45. - 0.5) * 2. * 60_f32.to_radians().sin();
            let turn = across.clamp(-1., 1.).asin().to_degrees() / 60.;
            [22.5 * (1. + turn), v - 3. * (1. - turn * turn)]
        };
        for mirror in [false, true] {
            for (gray, size) in [draw(bump, mirror), draw(bottle, mirror)] {
                let bits: Vec<bool> = gray.iter().map(|&v| v < 128).collect();
                let view = View {
                    image: &bits,
                    gray: &gray,
                    size: [size, size],
                };
                let flat = |x: f32, y: f32| [x, y].map(|m| (m + usize_f32(QUIET)) * 6.);
                assert!(!matches!(view.read(45, flat), Grid::Read(_)));
                assert_eq!(medium_reads(&gray, size), [TEXT], "mirror {mirror}");
            }
        }
    }

    #[test]
    fn symbols_cut_by_the_frame_read() {
        // The frame shows the modules from -4 to 53 in both directions.
        for cut in [1.5, 4.] {
            let (low, high) = (4. + cut, 8. + cut);
            for [x, y] in [[low, 0.], [0., low], [-high, 0.], [0., -high]] {
                for mirror in [false, true] {
                    let (gray, size) = draw(|u, v| [u + x, v + y], mirror);
                    let case = format!("cut {cut}, moved by {x} and {y}, mirror {mirror}");
                    assert_eq!(medium_reads(&gray, size), [TEXT], "{case}");
                }
            }
        }
    }

    #[test]
    fn round_finders_place_a_tilted_symbol() {
        // Finders of circles, whose axes point anywhere; the symbol leans over a corner by 25
        // degrees, seen from two and a half times its size.
        let round = |u: f32, v: f32| {
            let near = |m: f32| [3.5, 41.5].into_iter().find(|c| (m - c).abs() < 4.);
            match (near(u), near(v)) {
                (Some(x), Some(y)) if x + y < 80. => [3.5 + (u - x).hypot(v - y).min(4.), 3.5],
                _ => [u, v],
            }
        };
        let lean = |u: f32, v: f32| {
            let (sin, cos) = 25_f32.to_radians().sin_cos();
            let half = std::f32::consts::FRAC_1_SQRT_2;
            let (along, across) = ((u + v - 45.) * half, (v - u) * half);
            let away = along / (cos - along * sin / 112.5);
            let across = across * (1. + away * sin / 112.5);
            round((away - across) * half + 22.5, (away + across) * half + 22.5)
        };
        let (gray, size) = draw(lean, false);
        assert_eq!(medium_reads(&gray, size), [TEXT]);
    }

    #[test]
    fn a_large_symbol_that_does_not_decode_costs_a_few_samplings() {
        // Finders, format information and timing and alignment patterns of version 40 around
        // random data.
        let n = 177;
        let centres = qr::alignment_positions(40);
        let near = |m: usize| match m {
            0..9 => Some(m),
            169..177 => Some(m + 45 - 177),
            _ => None,
        };
        let module = |x: usize, y: usize| {
            let aligned = |m: usize| centres.iter().map(|c| c.abs_diff(m)).min().unwrap();
            match (near(x), near(y)) {
                (Some(a), Some(b)) if a < 9 || b < 9 => dark(a, b),
                _ if x == 6 || y == 6 => (x + y).is_multiple_of(2),
                _ if aligned(x) < 3 && aligned(y) < 3 => aligned(x).max(aligned(y)) != 1,
                _ => ((x * 7919) ^ (y * 104_729) ^ (x * y * 31))
                    .count_ones()
                    .is_multiple_of(2),
            }
        };
        let (gray, size) = draw_modules(n, module, |u, v| [u, v].map(|m| m * 1.04), false);
        let pitch = usize_f32(SCALE) / 1.04;
        let bits: Vec<bool> = gray.iter().map(|&v| v < 128).collect();
        let view = View {
            image: &bits,
            gray: &gray,
            size: [size, size],
        };
        let frame = |x: f32, y: f32| {
            Some(Frame {
                centre: [x, y].map(|m| m * pitch + usize_f32(QUIET * SCALE)),
                axes: [[pitch, 0.], [0., pitch]],
                errors: 0,
                round: false,
            })
        };
        let corners = [frame(3.5, 3.5), frame(173.5, 3.5), frame(3.5, 173.5)];
        let mut work = 0;
        let found = recover(&view, n, &corners, &mut work);
        assert!(matches!(found, Found::Unread));
        assert!(work < 3 * n * n, "{work}");
    }

    #[test]
    fn finders_without_a_symbol_cost_one_fit_per_size() {
        // The three finders of the symbol around an empty area.
        let (gray, size) = draw(
            |u, v| {
                let corner = |m: f32| !(8. ..37.).contains(&m);
                if corner(u) && corner(v) && (u < 37. || v < 37.) {
                    [u, v]
                } else {
                    [-1.; 2]
                }
            },
            false,
        );
        let mut images = Images::new(&gray, size, size);
        let finders = images.finders(0).0.clone();
        assert_eq!(finders.len(), 3);
        let view = View {
            image: images.get(0),
            gray: &gray,
            size: [size, size],
        };
        let mut frames: Vec<Frame> = finders
            .iter()
            .map(|finder| Frame::of(&view, finder).unwrap())
            .collect();
        frames.sort_by(|a, b| {
            (a.centre[0] + 2. * a.centre[1]).total_cmp(&(b.centre[0] + 2. * b.centre[1]))
        });
        let frames = [frames[0], frames[1], frames[2]];
        for frame in &frames {
            for axis in frame.axes {
                assert!(
                    (axis[0].hypot(axis[1]) - usize_f32(SCALE)).abs() < 0.2,
                    "{frame:?}"
                );
            }
        }
        let mut work = 0;
        for n in [37, 41, 45, 49, 53] {
            assert!(matches!(
                recover(&view, n, &frames.map(Some), &mut work),
                Found::Nothing
            ));
        }
        assert_eq!(work, 5 * FIT_WORK);
    }
}
