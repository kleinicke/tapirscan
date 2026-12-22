//! Modules of a matrix symbol whose blurred picture comes closest to its gray levels.
//!
//! Under blur of more than half a module, no level separates dark from light modules and
//! taking off what the neighbours add magnifies the noise. That every module is either
//! dark or light still decides: of all symbols, the printed one leaves the least of the
//! gray levels unexplained.
use crate::numeric::usize_f32;

/// Gaussian blurs, in modules, among which the known modules choose.
const BLURS: std::ops::RangeInclusive<u8> = 5..=22;
const BLUR_STEP: f32 = 0.05;
/// Modules on each side of a module center that its blur reaches.
const REACH: usize = 2;
const SPAN: usize = 2 * REACH + 1;
/// Light modules around the symbol: one that is compared, and those that blur into it.
const FRAME: usize = 1 + REACH;
/// Largest number of rounds over all modules, of any darkness and then dark or light.
const ROUNDS: usize = 30;
const SWEEPS: usize = 20;
/// Least difference of the dark and light gray levels.
const MIN_CONTRAST: f32 = 12.;

/// Shares of a module center's darkness from the modules `-REACH..=REACH` along one
/// axis under a Gaussian blur of `sigma` modules.
fn weights(sigma: f32) -> [f32; SPAN] {
    std::array::from_fn(|i| {
        let k = usize_f32(i) - usize_f32(REACH);
        crate::blur::phi((k + 0.5) / sigma) - crate::blur::phi((k - 0.5) / sigma)
    })
}

/// The modules of a symbol and its frame, and what their picture leaves unexplained.
struct Plane {
    side: usize,
    /// Of the blur along the rows and along the columns.
    weights: [[f32; SPAN]; 2],
    /// Darkness of every module, 0 or 1 in the end.
    values: Vec<f32>,
    /// Of the darkness seen at every module center, and 1 for the centers seen.
    residual: Vec<f32>,
    seen: Vec<f32>,
}

impl Plane {
    /// First of the module centers in every row that the module `at` darkens.
    fn rows(&self, at: usize) -> [usize; SPAN] {
        std::array::from_fn(|y| at + y * self.side - REACH * self.side - REACH)
    }

    /// The share of the residual that the picture of the module `at` explains, and the
    /// energy of that picture.
    fn match_picture(&self, at: usize) -> (f32, f32) {
        let (mut along, mut energy) = (0., 0.);
        for (first, down) in self.rows(at).into_iter().zip(self.weights[1]) {
            let row = first..first + SPAN;
            let centers = self.residual[row.clone()].iter().zip(&self.seen[row]);
            for ((residual, seen), across) in centers.zip(self.weights[0]) {
                let share = seen * across * down;
                along += share * residual;
                energy += share * share;
            }
        }
        (along, energy)
    }

    fn add(&mut self, at: usize, darkness: f32) {
        self.values[at] += darkness;
        for (first, down) in self.rows(at).into_iter().zip(self.weights[1]) {
            let row = first..first + SPAN;
            let centers = self.residual[row.clone()].iter_mut().zip(&self.seen[row]);
            for ((residual, seen), across) in centers.zip(self.weights[0]) {
                *residual -= darkness * seen * across * down;
            }
        }
    }

    /// Turn the module `at` from dark to light or back, and return the change of the
    /// squared residual.
    fn turn(&mut self, at: usize) -> f32 {
        let by = 1. - 2. * self.values[at];
        let (along, energy) = self.match_picture(at);
        self.add(at, by);
        energy - 2. * by * along
    }

    /// Bring the modules `free`, of any darkness, as close to the gray levels as they get.
    fn relax(&mut self, free: &[bool]) {
        let modules = || (0..free.len()).filter(|&at| free[at]);
        for _ in 0..ROUNDS {
            let mut largest = 0_f32;
            for at in modules() {
                let (along, energy) = self.match_picture(at);
                let value = (self.values[at] + along / energy).clamp(0., 1.);
                let step = value - self.values[at];
                self.add(at, step);
                largest = largest.max(step.abs());
            }
            if largest < 0.01 {
                break;
            }
        }
    }

    /// Take the modules `free` for dark or light, whichever is nearer, and turn them, alone
    /// or with a neighbour, while that explains the levels better.
    fn decide(&mut self, free: &[bool]) {
        let modules = || (0..free.len()).filter(|&at| free[at]);
        for at in modules() {
            self.add(at, self.values[at].round() - self.values[at]);
        }
        for _ in 0..SWEEPS {
            let mut settled = true;
            for at in modules() {
                let mut change = self.turn(at);
                if change >= 0. {
                    // Blur moves the darkness of a wrong module to its neighbour.
                    for next in [at + 1, at + self.side] {
                        if free[next] {
                            let more = self.turn(next);
                            if change + more < 0. {
                                change += more;
                                break;
                            }
                            self.turn(next);
                        }
                    }
                }
                if change < 0. {
                    settled = false;
                } else {
                    self.turn(at);
                }
            }
            if settled {
                break;
            }
        }
    }
}

/// A symbol as its gray levels show it.
pub(crate) struct Fit {
    /// The darkness of the modules row by row, from 0 for light to 1 for dark ones.
    pub(crate) modules: Vec<f32>,
    /// The share of the contrast that they leave unexplained.
    pub(crate) left: f32,
    /// The gray levels that they explain, at the module centers of the symbol and of one
    /// light module around it.
    pub(crate) picture: Vec<f32>,
}

/// The symbol of side `n` whose module centers have the gray levels `level`, if `decided`
/// one of dark and light modules only. `level` is also asked for the light modules next to
/// the symbol, which may lie outside the image, and `known` for the modules that every such
/// symbol shares. These modules give the blur, or all do once a fit `before` found them.
pub(crate) fn fit(
    n: usize,
    level: impl Fn(isize, isize) -> Option<f32>,
    known: impl Fn(usize, usize) -> Option<bool>,
    before: Option<&Fit>,
    decided: bool,
) -> Option<Fit> {
    let side = n + 2 * FRAME;
    let count = side * side;
    let module = |at: usize| (at / n + FRAME) * side + at % n + FRAME;
    let (mut dark, mut free) = (vec![0.; count], vec![false; count]);
    for at in 0..n * n {
        match (known(at % n, at / n), before) {
            (Some(known), _) => dark[module(at)] = f32::from(u8::from(known)),
            (None, before) => {
                free[module(at)] = true;
                dark[module(at)] = before.map_or(0.5, |fit| fit.modules[at]);
            }
        }
    }
    let shown = n + 2;
    let center = |at: usize| (at / shown + REACH) * side + at % shown + REACH;
    let (mut levels, mut seen) = (vec![0.; count], vec![0.; count]);
    let mut centers = Vec::with_capacity(shown * shown);
    for at in 0..shown * shown {
        let [x, y] = [at % shown, at / shown].map(|v| v.cast_signed() - 1);
        if let Some(level) = level(x, y) {
            levels[center(at)] = level;
            seen[center(at)] = 1.;
            centers.push(center(at));
        } else if [x, y].iter().all(|v| (0..n.cast_signed()).contains(v)) {
            return None;
        }
    }
    let certain = |at: &usize| before.is_some() || window(*at, side).all(|at| !free[at]);
    let compared: Vec<usize> = centers.iter().copied().filter(certain).collect();
    let (sigma, light, contrast) = blur(&dark, &levels, &compared, side)?;
    let mut plane = Plane {
        side,
        weights: sigma.map(weights),
        values: vec![0.; count],
        residual: vec![0.; count],
        seen,
    };
    for &at in &centers {
        plane.residual[at] = (light - levels[at]) / contrast;
    }
    for (at, darkness) in dark.into_iter().enumerate().filter(|(_, v)| *v > 0.) {
        plane.add(at, darkness);
    }
    plane.relax(&free);
    if decided {
        plane.decide(&free);
    }
    let squares: f32 = plane.residual.iter().map(|r| r * r).sum();
    Some(Fit {
        modules: (0..n * n).map(|at| plane.values[module(at)]).collect(),
        left: (squares / usize_f32(centers.len())).sqrt(),
        picture: (0..shown * shown)
            .map(|at| levels[center(at)] + contrast * plane.residual[center(at)])
            .collect(),
    })
}

/// The modules whose blur reaches the center `at`.
fn window(at: usize, side: usize) -> impl Iterator<Item = usize> {
    let corner = at - REACH * side - REACH;
    (0..SPAN * SPAN).map(move |k| corner + k / SPAN * side + k % SPAN)
}

/// The blur in modules along the rows and along the columns, the light level and how much
/// darker the dark level is that best explain the `levels` at the centers `compared` from
/// the modules `dark`.
fn blur(
    dark: &[f32],
    levels: &[f32],
    compared: &[usize],
    side: usize,
) -> Option<([f32; 2], f32, f32)> {
    let count = usize_f32(compared.len());
    let level_mean = compared.iter().map(|&at| levels[at]).sum::<f32>() / count;
    // `values` blurred by `sigma` along the modules that are `step` apart.
    let blurred = |values: &[f32], sigma: f32, step: usize| -> Vec<f32> {
        let (weights, reach) = (weights(sigma), REACH * step);
        let mut sums = vec![0.; values.len()];
        for (k, weight) in weights.into_iter().enumerate() {
            let shifted = &values[k * step..];
            for (sum, value) in sums[reach..].iter_mut().zip(shifted) {
                *sum += weight * value;
            }
        }
        sums
    };
    // The error, the light level and the contrast with these shares of darkness: the line
    // through the levels over the shares.
    let explain = |shares: &[f32]| {
        let share_mean = compared.iter().map(|&at| shares[at]).sum::<f32>() / count;
        let (mut ss, mut sl, mut ll) = (0., 0., 0.);
        for &at in compared {
            let (share, level) = (shares[at] - share_mean, levels[at] - level_mean);
            ss += share * share;
            sl += share * level;
            ll += level * level;
        }
        let slope = sl / ss.max(1e-6);
        (ll - slope * sl, level_mean - slope * share_mean, -slope)
    };
    let best = |shares: &dyn Fn(f32) -> Vec<f32>| {
        let sigmas = BLURS.map(|step| f32::from(step) * BLUR_STEP);
        sigmas
            .map(|sigma| (sigma, explain(&shares(sigma))))
            .min_by(|a, b| a.1.0.total_cmp(&b.1.0))
    };
    // Motion blurs one axis more than the other.
    let (across, _) = best(&|sigma| blurred(&blurred(dark, sigma, 1), sigma, side))?;
    let rows = blurred(dark, across, 1);
    let (down, _) = best(&|sigma| blurred(&rows, sigma, side))?;
    let columns = blurred(dark, down, side);
    let (across, (_, light, contrast)) = best(&|sigma| blurred(&columns, sigma, 1))?;
    (contrast.abs() >= MIN_CONTRAST).then_some(([across, down], light, contrast))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modules_are_found_under_unequal_blur_along_the_axes() {
        const N: usize = 11;
        // A finder of known modules beside a fixed pattern of others.
        let known = |x: usize, y: usize| {
            let core = (2..5).contains(&x) && (2..5).contains(&y);
            (x.max(y) < 7).then_some(x.is_multiple_of(6) || y.is_multiple_of(6) || core)
        };
        let module = |x: usize, y: usize| known(x, y).unwrap_or((x * 7 + y * 13 + x * y) % 5 < 2);
        let [across, down] = [0.55, 0.8].map(weights);
        let level = |x: isize, y: isize| {
            let mut share = 0.;
            for (j, down) in (y - 2..).zip(down) {
                for (i, across) in (x - 2..).zip(across) {
                    let inside = [i, j].iter().all(|v| (0..N.cast_signed()).contains(v));
                    if inside && module(i.cast_unsigned(), j.cast_unsigned()) {
                        share += across * down;
                    }
                }
            }
            // The outer light modules on the left lie outside the image.
            (x >= 0).then_some(200. - 120. * share)
        };
        let open = fit(N, level, known, None, false).unwrap();
        let decided = fit(N, level, known, Some(&open), true).unwrap();
        assert!(decided.left < 0.01, "{}", decided.left);
        for (at, darkness) in decided.modules.iter().enumerate() {
            assert_eq!(*darkness > 0.5, module(at % N, at / N), "{at}");
        }
        assert!(fit(N, |x, y| level(x, y).map(|_| 90.), known, None, false).is_none());
        assert!(fit(N, |x, y| level(x - 1, y), known, None, false).is_none());
    }
}
