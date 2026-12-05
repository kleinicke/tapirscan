//! The print and its paper, in label modules so that they follow every
//! geometric distortion: grain of the label, ragged ink edges and faded ink.

use super::background::value_noise;
use super::rng::Rng;

#[derive(Clone, Copy, Debug)]
struct Layer {
    strength: f32,
    seed: u64,
}

impl Layer {
    fn new((strength, mut rng): (f32, Rng)) -> Self {
        Self {
            strength,
            seed: rng.next_u64(),
        }
    }

    /// Noise (-0.5 to 0.5) number `n` of this layer, with features of `cell`
    /// modules.
    fn noise(self, p: (f32, f32), cell: f32, n: u64) -> f32 {
        value_noise(p.0, p.1, cell, self.seed ^ n) - 0.5
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Paper {
    grain: Layer,
    edges: Layer,
    fade: Layer,
    /// Direction (cos, sin) of the paper's fibres.
    fibres: (f32, f32),
}

impl Paper {
    /// Each part is its strength (0-1) and its own random stream.
    pub(super) fn new(grain: (f32, Rng), edges: (f32, Rng), fade: (f32, Rng)) -> Self {
        let (sin, cos) = grain.1.fork(1).range(0.0, std::f32::consts::PI).sin_cos();
        Self {
            grain: Layer::new(grain),
            edges: Layer::new(edges),
            fade: Layer::new(fade),
            fibres: (cos, sin),
        }
    }

    /// Where the ink seen at `p` was meant to go: moved a little for ragged
    /// edges.
    #[inline]
    pub(super) fn ragged(&self, p: (f32, f32)) -> (f32, f32) {
        let e = self.edges;
        if e.strength <= 0.0 {
            return p;
        }
        let shift =
            |n: u64| e.strength * (0.55 * e.noise(p, 0.45, n) + 0.45 * e.noise(p, 0.16, n + 2));
        (p.0 + shift(0), p.1 + shift(1))
    }

    /// Share (0-1) of the ink left at `p`.
    #[inline]
    pub(super) fn density(&self, p: (f32, f32)) -> f32 {
        let f = self.fade;
        if f.strength <= 0.0 {
            return 1.0;
        }
        // Broad patches, with a mottle inside them.
        let patch = 0.5 + 2.0 * (0.65 * f.noise(p, 9.0, 0) + 0.35 * f.noise(p, 2.8, 1));
        let loss = 0.15 + 0.65 * patch.clamp(0.0, 1.0) + 0.4 * f.noise(p, 0.5, 2);
        1.0 - f.strength * loss.clamp(0.0, 0.9)
    }

    /// Brightness factor (up to 1) of the grainy label at `p`.
    #[inline]
    pub(super) fn tone(&self, p: (f32, f32)) -> f32 {
        let g = self.grain;
        if g.strength <= 0.0 {
            return 1.0;
        }
        let (c, s) = self.fibres;
        // Squeezed along the fibres, which stretches the noise along them.
        let along = ((p.0 * c + p.1 * s) * 0.25, p.1 * c - p.0 * s);
        let n =
            0.45 * g.noise(p, 0.3, 0) + 0.2 * g.noise(p, 1.4, 1) + 0.35 * g.noise(along, 0.22, 2);
        let loss = 0.13 + 0.55 * n;
        1.0 - g.strength * loss.clamp(0.0, 1.0)
    }
}
