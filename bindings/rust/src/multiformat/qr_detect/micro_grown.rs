//! Micro QR symbols on bent, shaded or partly covered labels, followed from their finder.
//!
//! No flat grid through the finder meets the far modules there. The borders between dark and
//! light modules tell how the grid goes on: the modules one line further out are read where it
//! leads, each by the levels around it, and their borders correct it for the next line.
use super::map;
use super::micro_gray::{fixed, format, quarter_turn};
use crate::multiformat::blur::System;
use crate::multiformat::numeric::usize_f32;
use crate::multiformat::sampling::Gray;
use crate::multiformat::{micro_qr, qr};

/// Least contrast of a finder, and the share of it that the timing patterns must show.
const CONTRAST: f32 = 0.03;
const SHOWN: f32 = 0.3;
/// How many modules of a finder must look as they should.
const FINDER: f32 = 25.;
/// Share of the contrast of the finder from which the modules around tell dark and light apart.
const CLEAR: f32 = 0.5;
/// How sure both modules at a border must be.
const SURE: f32 = 0.35;
/// How much every term of the polynomials that bend a grid counts against the borders.
const STIFFNESS: [f32; 10] = [
    0.16, 0.06, 0.06, 0.015, 0.015, 0.015, 0.09, 0.09, 0.09, 0.09,
];
/// Largest side of a symbol.
const MOST: usize = 17;

#[derive(Clone, Copy, Default)]
struct Module {
    middle: [f32; 2],
    /// Gray level, or its negative in light print.
    level: f32,
    is_dark: bool,
    /// How sure that is, from 0 to 1.
    sure: f32,
}

/// The corner of a symbol at its finder, as far as its modules are known.
struct Grown<'a> {
    image: Gray<'a>,
    /// Contrast of the finder in parts of both its levels, negative in light print.
    contrast: f32,
    /// Maps places in modules, moved by `bend` along both axes, to the image.
    flat: [f32; 8],
    bend: [[f32; 10]; 2],
    /// What the borders of all known lines but the last ask of `bend`.
    borders: [System<10>; 2],
    /// Known rows and columns.
    side: usize,
    modules: [[Module; MOST]; MOST],
}

/// The terms of the polynomials that bend a grid.
fn terms(x: f32, y: f32) -> [f32; 10] {
    let [u, v] = [x, y].map(|v| (v - 3.5) / 8.);
    let (uu, uv, vv) = (u * u, u * v, v * v);
    [1., u, v, uu, uv, vv, uu * u, uu * v, u * vv, vv * v]
}

fn dot(a: &[f32; 10], b: &[f32; 10]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Columns and rows of the modules of a square.
fn places(side: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..side * side).map(move |i| (i % side, i / side))
}

/// Contrast between two gray levels in parts of both, which a shadow over them changes little.
fn step(dark: f32, light: f32) -> f32 {
    (light - dark) / (light.abs() + dark.abs() + 8.)
}

impl<'a> Grown<'a> {
    /// The finder on the grid `flat`, if it has one.
    fn new(image: Gray<'a>, flat: [f32; 8]) -> Option<Self> {
        let [dark, light] = [3.5, 5.5].map(|x| image.projected(&flat, x, 3.5));
        let mut borders = [System::EMPTY; 2];
        for system in &mut borders {
            for (i, stiffness) in STIFFNESS.into_iter().enumerate() {
                system.matrix[i][i] = stiffness;
            }
        }
        let mut grown = Self {
            image,
            contrast: step(dark?, light?),
            flat,
            bend: [[0.; 10]; 2],
            borders,
            side: 7,
            modules: [[Module::default(); MOST]; MOST],
        };
        if grown.contrast.abs() < CONTRAST {
            return None;
        }
        grown.settle(0);
        let sure = grown.modules.iter().flatten().map(|module| module.sure);
        if sure.sum::<f32>() < FINDER {
            return None;
        }
        grown.bend(0, 0)?;
        Some(grown)
    }

    /// Whether a timing pattern starts at the finder, seen in the given quarter `turn`.
    fn is_timed(&self, turn: usize) -> bool {
        let level = |x: f32, y: f32| {
            let [x, y] = (0..turn).fold([x, y], |[x, y], _| [7. - y, x]);
            self.level(self.place(x, y))
        };
        let right = step(level(8.5, 0.5), level(7.5, 0.5));
        let down = step(level(0.5, 8.5), level(0.5, 7.5));
        right.max(down) >= SHOWN * self.contrast.abs()
    }

    /// Read lines on until `side` are known, each twice with the one before it, as the first
    /// reading places it better.
    fn grow(&mut self, side: usize) -> Option<()> {
        while self.side < side {
            self.side += 1;
            let first = self.side - 2;
            for open in [first, first + 1] {
                self.settle(first);
                self.bend(first, open)?;
            }
        }
        Some(())
    }

    fn level(&self, [x, y]: [f32; 2]) -> f32 {
        let [right, bottom] = [self.image.width, self.image.height].map(|v| usize_f32(v) - 1.);
        let place = [(x - 0.5).clamp(0., right), (y - 0.5).clamp(0., bottom)];
        self.contrast.signum() * self.image.between(place)
    }

    fn place(&self, x: f32, y: f32) -> [f32; 2] {
        let terms = terms(x, y);
        let [right, down] = self.bend.map(|bend| dot(&bend, &terms));
        map(&self.flat, x + right, y + down)
    }

    /// The known modules at most two away along both axes, and how much each counts.
    fn near(&self, x: usize, y: usize) -> impl Iterator<Item = (&Module, f32)> {
        let around = |v: usize| v.saturating_sub(2)..(v + 3).min(self.side);
        around(y).flat_map(move |v| {
            let far = move |u: usize| usize_f32(x.abs_diff(u).pow(2) + y.abs_diff(v).pow(2));
            around(x).map(move |u| (&self.modules[v][u], 9. - far(u)))
        })
    }

    /// Read the known modules from row or column `first` on, each by the levels around it.
    fn settle(&mut self, first: usize) {
        for (x, y) in places(self.side).filter(|&(x, y)| x.max(y) >= first) {
            let middle = self.place(usize_f32(x) + 0.5, usize_f32(y) + 0.5);
            let level = self.level(middle);
            let module = &mut self.modules[y][x];
            (module.middle, module.level) = (middle, level);
        }
        let last = self.side - 1;
        for (x, y) in places(self.side).filter(|&(x, y)| x.max(y) == last) {
            let levels = self.near(x, y).map(|(module, _)| module.level);
            let (low, high) = levels.fold((f32::MAX, f32::MIN), |(low, high), level| {
                (low.min(level), high.max(level))
            });
            let module = &mut self.modules[y][x];
            module.is_dark = 2. * module.level < low + high;
        }
        for (x, y) in places(self.side).filter(|&(x, y)| x.max(y) >= first) {
            let mut sums = [[1e-6, 1e-6 * self.modules[y][x].level]; 2];
            for (module, weight) in self.near(x, y) {
                let [weights, levels] = &mut sums[usize::from(module.is_dark)];
                *weights += weight;
                *levels += weight * module.level;
            }
            let [light, dark] = sums.map(|[weights, levels]| levels / weights);
            let shown = step(dark, light) / self.contrast.abs();
            let module = &mut self.modules[y][x];
            // From -1 for the light level to 1 for the dark one.
            let darkness = (light + dark - 2. * module.level) / (light - dark).max(4.);
            module.is_dark = fixed(x, y).unwrap_or(darkness > 0.);
            let agreement = if module.is_dark { darkness } else { -darkness };
            module.sure = agreement.clamp(0., 1.) * (shown / CLEAR).clamp(0., 1.);
        }
    }

    /// Bend the grid to the borders of the known modules: to the `borders` kept, which are
    /// those before row or column `first`, and to all others. Those before `open` are kept too.
    fn bend(&mut self, first: usize, open: usize) -> Option<()> {
        let mut borders = self.borders.clone();
        for (x, y) in places(self.side) {
            for (axis, (u, v)) in [(x + 1, y), (x, y + 1)].into_iter().enumerate() {
                if !(first..self.side).contains(&u.max(v)) {
                    continue;
                }
                let [a, b] = [self.modules[y][x], self.modules[v][u]];
                if a.is_dark == b.is_dark || a.sure.min(b.sure) < SURE {
                    continue;
                }
                let shares = [0.125, 0.375, 0.625, 0.875].map(|t| {
                    let place = [0, 1].map(|i| a.middle[i] + t * (b.middle[i] - a.middle[i]));
                    ((b.level - self.level(place)) / (b.level - a.level)).clamp(0., 1.)
                });
                let off = shares.iter().sum::<f32>() / 4. - 0.5;
                let row = terms(usize_f32(x + u + 1) / 2., usize_f32(y + v + 1) / 2.);
                let place = off + dot(&self.bend[axis], &row);
                borders[axis].add(&row, place);
                if u.max(v) < open {
                    self.borders[axis].add(&row, place);
                }
            }
        }
        let [across, down] = borders;
        self.bend = [across.solve(0., 0.)?, down.solve(0., 0.)?];
        Some(())
    }

    /// The modules of a symbol of side `n`, row by row: whether they are dark, and how sure.
    fn symbol(&self, n: usize, is_mirrored: bool) -> (Vec<bool>, Vec<f32>) {
        let modules = places(n).map(|(x, y)| {
            let (x, y) = if is_mirrored { (y, x) } else { (x, y) };
            let module = self.modules[y][x];
            (module.is_dark, module.sure)
        });
        modules.unzip()
    }
}

/// Read the symbol whose finder lies on `grid`, in any quarter turn or mirrored; with its corners.
pub(super) fn read(image: Gray<'_>, grid: &[f32; 8]) -> Option<(qr::Payload, [[f32; 2]; 4])> {
    let finder = Grown::new(image, *grid)?;
    let turns = std::iter::successors(Some(*grid), |grid| Some(quarter_turn(grid)));
    let turns = turns.take(4).enumerate();
    let mut timed = turns.filter(|&(turn, _)| finder.is_timed(turn));
    timed.find_map(|(_, grid)| read_turned(image, grid))
}

/// Read the symbol whose finder lies on `grid` in this turn, or mirrored.
fn read_turned(image: Gray<'_>, grid: [f32; 8]) -> Option<(qr::Payload, [[f32; 2]; 4])> {
    let mut grown = Grown::new(image, grid)?;
    // Every reading of the finder places its modules better.
    for open in [0, 6] {
        grown.settle(0);
        grown.bend(0, open)?;
    }
    grown.grow(9)?;
    [false, true].into_iter().find_map(|is_mirrored| {
        let n = micro_qr::size(format(&grown.symbol(9, is_mirrored).0, 9, 2)?.0);
        grown.grow(n)?;
        grown.settle(0);
        let (dark, sure) = grown.symbol(n, is_mirrored);
        let (symbol, mask) = format(&dark, n, 2)?;
        let read = micro_qr::decode_unsure(&dark, &sure, n, symbol, mask)?;
        let end = usize_f32(n);
        let corners = [[0., 0.], [end, 0.], [end, end], [0., end]];
        let corners = corners.map(|[x, y]| {
            let [x, y] = if is_mirrored { [y, x] } else { [x, y] };
            grown.place(x, y)
        });
        Some((read, corners))
    })
}

#[cfg(test)]
mod tests {
    use super::super::micro_gray::tests::symbol;
    use super::{Gray, read};
    use crate::multiformat::numeric::{f32_u8, f32_usize, usize_f32};

    /// Pixels per module, the corner of the symbol and the side of the picture.
    const MODULE: f32 = 6.;
    const CORNER: f32 = 24.;
    const SIDE: usize = 140;

    /// The text read around the finder at the corner of a symbol of side 15, printed 60 on 200:
    /// the pixel (`x`, `y`) shows the place of the symbol that `place` gives, in modules, with
    /// its level changed by `light`.
    fn text(
        modules: &[bool],
        place: impl Fn(f32, f32) -> [f32; 2],
        light: impl Fn(f32, f32, f32) -> f32,
    ) -> Option<String> {
        let level = |x: f32, y: f32| {
            let [u, v] = place((x - CORNER) / MODULE, (y - CORNER) / MODULE);
            let is_inside = u.min(v) >= 0. && u.max(v) < 15.;
            let is_dark = is_inside && modules[f32_usize(v) * 15 + f32_usize(u)];
            light(u, v, if is_dark { 60. } else { 200. })
        };
        let pixels = (0..SIDE * SIDE).map(|i| {
            let (x, y) = (usize_f32(i % SIDE), usize_f32(i / SIDE));
            let parts = (0..16).map(|k| {
                let [dx, dy] = [k % 4, k / 4].map(|part| (usize_f32(part) + 0.5) / 4.);
                level(x + dx, y + dy)
            });
            f32_u8(parts.sum::<f32>() / 16.)
        });
        let gray: Vec<u8> = pixels.collect();
        let finder = [MODULE, 0., CORNER, 0., MODULE, CORNER, 0., 0.];
        read(Gray::new(&gray, SIDE, SIDE), &finder).map(|(read, _)| read.text)
    }

    fn flat(x: f32, y: f32) -> [f32; 2] {
        [x, y]
    }

    fn even(_: f32, _: f32, level: f32) -> f32 {
        level
    }

    #[test]
    fn a_bent_label_is_followed() {
        let (modules, ..) = symbol();
        // The far corner lies a module and a half off the flat grid.
        let bent = |x: f32, y: f32| [x + 0.007 * y * y, y + 0.007 * x * x];
        assert_eq!(text(&modules, bent, even).as_deref(), Some("abc"));
        let mirrored = |x: f32, y: f32| [y, x];
        assert_eq!(text(&modules, mirrored, even).as_deref(), Some("abc"));
    }

    #[test]
    fn a_shadow_and_a_patch_do_not_hide_the_symbol() {
        let (modules, ..) = symbol();
        // Paper at the far corner is darker than print at the finder.
        let shadow = |x: f32, y: f32, level: f32| level * (1. - 0.026 * (x + y)).clamp(0.2, 1.);
        assert_eq!(text(&modules, flat, shadow).as_deref(), Some("abc"));
        let light_on_dark = |x: f32, y: f32, level: f32| shadow(x, y, 260. - level);
        assert_eq!(text(&modules, flat, light_on_dark).as_deref(), Some("abc"));
        let patch = |x: f32, y: f32, level: f32| {
            let is_covered = (10.5..14.).contains(&x) && (10.5..14.).contains(&y);
            if is_covered { 225. } else { level }
        };
        assert_eq!(text(&modules, flat, patch).as_deref(), Some("abc"));
    }

    #[test]
    fn a_finder_alone_gives_nothing() {
        let (mut modules, ..) = symbol();
        // As in the corner of an ordinary QR code: data where the timing patterns were.
        for k in 8..15 {
            modules[k] = k > 10;
            modules[k * 15] = k > 11;
        }
        assert_eq!(text(&modules, flat, even), None);
        assert_eq!(text(&[false; 225], flat, even), None);
    }
}
