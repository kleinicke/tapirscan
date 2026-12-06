//! Random front end of the exact scene: draws every open option of a
//! [`Loose`] code (placement, tilt, curvature, warp and crumple amounts,
//! contrast, print growth, damage, occluders, shine, bottle) from a seed and
//! hands explicit values to the core, which does exactly what they say.
//!
//! Every option draws from its own stream of the code's seed, whether or not
//! it is used, so setting one leaves the others as they were. Random never
//! rotates a code in the image plane: where it adds tilt or curvature, the
//! roll that adds is undone.

use super::{
    Bottle, Code, Effects, Error, Glare, Occluder, Occlusion, Result, Rng, Sample, Scene, check,
    code_seeds, extent, layout, mix, roll,
};

/// Random streams of one code.
mod stream {
    pub const YAW: u64 = 10;
    pub const PITCH: u64 = 11;
    pub const CURVATURE: u64 = 12;
    pub const WARP_AMOUNT: u64 = 13;
    pub const CONTRAST: u64 = 14;
    pub const GROWTH: u64 = 15;
    pub const DAMAGE_AMOUNT: u64 = 16;
    pub const OCCLUSIONS: u64 = 17;
    pub const CRUMPLE_AMOUNT: u64 = 18;
    pub const PLACE: u64 = 24;
    pub const BOTTLE: u64 = 25;
    pub const OCCLUDER_KINDS: u64 = 29;
    pub const SHINE: u64 = 0x5348_494E;
}

/// Cap colors of a random bottle: white, black, red, blue, gold, green.
const CAPS: [[u8; 3]; 6] = [
    [235, 235, 230],
    [25, 25, 28],
    [190, 30, 35],
    [30, 70, 160],
    [200, 160, 60],
    [40, 120, 60],
];

/// A code with open options: `None` fields are drawn at random (off without
/// [`random`](Self::random)), any set value wins, the default value included.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Loose {
    /// The code with its explicit options; the open ones below replace the
    /// matching fields.
    pub code: Code,
    /// Centre in pixels; `None` picks a random position where the code fits
    /// (see [`off_canvas`](Self::off_canvas)) and overlaps no other code.
    pub at: Option<(f32, f32)>,
    /// Share (0-1) of a randomly placed code's width and height that may lie
    /// off the canvas.
    pub off_canvas: f32,
    /// Strength (0-1) of the random draws.
    pub random: f32,
    /// Tilt (yaw, pitch) in degrees.
    pub tilt: Option<(f32, f32)>,
    /// Cylinder curvature in degrees.
    pub curve: Option<f32>,
    /// Paper warp in modules.
    pub warp: Option<f32>,
    /// Crumple height in modules.
    pub crumple: Option<f32>,
    /// Ink-to-label contrast.
    pub contrast: Option<f32>,
    /// Print growth in modules.
    pub print_growth: Option<f32>,
    /// Damaged share of the symbol.
    pub damage: Option<f32>,
    /// Number of occluders to draw (0-20); `None` draws none or one.
    pub occluders: Option<u8>,
    /// Kind of the drawn occluders; `None` mixes them.
    pub occluder_kind: Option<Occluder>,
    /// Size factor of the drawn occluders.
    pub occluder_size: f32,
    /// Specular strength; `None` draws it with the stripe's position and
    /// width, a set one keeps the code's own position and width.
    pub shine: Option<f32>,
    /// Draw a bottle of this body color with random proportions and cap.
    pub bottle: Option<[u8; 3]>,
}

impl Loose {
    /// Every open option left open, strength 0 (so nothing is drawn).
    #[must_use]
    pub fn new(code: Code) -> Self {
        Self {
            code,
            at: None,
            off_canvas: 0.0,
            random: 0.0,
            tilt: None,
            curve: None,
            warp: None,
            crumple: None,
            contrast: None,
            print_growth: None,
            damage: None,
            occluders: None,
            occluder_kind: None,
            occluder_size: 1.0,
            shine: None,
            bottle: None,
        }
    }
}

/// A [`Scene`] whose codes are [`Loose`]: [`resolve`](Self::resolve) draws
/// the open options and gives the exact scene.
#[derive(Clone, Debug, PartialEq)]
pub struct RandomScene {
    /// Canvas, seed, background and effects; its `codes` are replaced by the
    /// resolved ones.
    pub scene: Scene,
    /// The codes, drawn in order.
    pub codes: Vec<Loose>,
}

impl RandomScene {
    /// Random front end for `scene`.
    #[must_use]
    pub fn new(scene: Scene) -> Self {
        Self {
            scene,
            codes: Vec::new(),
        }
    }

    /// Add a code.
    #[must_use]
    #[allow(clippy::should_implement_trait)] // builder method, as `Scene::add`
    pub fn add(mut self, code: Loose) -> Self {
        self.codes.push(code);
        self
    }

    /// Draw the open options into an exact scene.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidOption`] for an option outside its range, or a
    /// randomly placed code that does not fit next to the others.
    pub fn resolve(&self) -> Result<Scene> {
        let mut scene = self.scene.clone();
        let plain: Vec<Code> = self.codes.iter().map(|l| l.code.clone()).collect();
        let seeds = code_seeds(scene.seed, &plain);
        let mut codes = Vec::with_capacity(plain.len());
        for ((loose, code), &seed) in self.codes.iter().zip(plain).zip(&seeds) {
            check::within("random", loose.random, 0.0, 1.0)?;
            check::within("off_canvas", loose.off_canvas, 0.0, 1.0)?;
            check::within("occluder_size", loose.occluder_size, 0.1, 5.0)?;
            let mut code = draw(loose, code, &Rng::new(mix(seed)));
            code.seed = Some(seed);
            check::code(&code)?;
            codes.push(code);
        }
        // Codes at explicit positions first, so random ones keep clear of
        // them whatever their order in the scene.
        let mut rects: Vec<Option<(f32, f32, f32, f32)>> = vec![None; codes.len()];
        for explicit in [true, false] {
            for (i, code) in codes.iter_mut().enumerate() {
                let loose = &self.codes[i];
                if loose.at.is_some() != explicit {
                    continue;
                }
                let taken: Vec<_> = rects.iter().flatten().copied().collect();
                let seed = code.seed.unwrap_or_default();
                let size = extent(code, seed)?;
                if let Some(c) = loose.at {
                    code.at = c;
                } else {
                    let base = Rng::new(mix(seed));
                    code.at = free_place(
                        code,
                        size,
                        loose.off_canvas,
                        (scene.width as f32, scene.height as f32),
                        &taken,
                        &mut base.fork(stream::PLACE),
                    )?;
                }
                let at = code.at;
                rects[i] = Some((
                    at.0 - size.0 / 2.0,
                    at.1 - size.1 / 2.0,
                    at.0 + size.0 / 2.0,
                    at.1 + size.1 / 2.0,
                ));
            }
        }
        scene.codes = codes;
        Ok(scene)
    }

    /// Draw and render.
    ///
    /// # Errors
    ///
    /// As [`resolve`](Self::resolve) and [`Scene::render`].
    pub fn render(&self) -> Result<Sample> {
        self.resolve()?.render()
    }
}

/// Pick a centre where the box of `size` pixels (at most `off` of it off the
/// canvas) overlaps none of `placed`.
fn free_place(
    code: &Code,
    size: (f32, f32),
    off: f32,
    canvas: (f32, f32),
    placed: &[(f32, f32, f32, f32)],
    rng: &mut Rng,
) -> Result<(f32, f32)> {
    let (cw, ch) = canvas;
    let (bw, bh) = size;
    let (mx, my) = (bw * off, bh * off);
    if bw - mx > cw || bh - my > ch {
        return Err(Error::InvalidOption(format!(
            "{} code of {bw:.0}x{bh:.0} px does not fit the {cw}x{ch} canvas",
            code.symbol.format.name()
        )));
    }
    for _ in 0..400 {
        let (x, y) = (rng.range(-mx, cw - bw + mx), rng.range(-my, ch - bh + my));
        let rect = (x, y, x + bw, y + bh);
        if placed
            .iter()
            .all(|p| rect.2 <= p.0 || rect.0 >= p.2 || rect.3 <= p.1 || rect.1 >= p.3)
        {
            return Ok((x + bw / 2.0, y + bh / 2.0));
        }
    }
    Err(Error::InvalidOption(format!(
        "no free place for the {} code of {bw:.0}x{bh:.0} px",
        code.symbol.format.name()
    )))
}

/// Fill the open options of `loose` into `code`.
#[allow(clippy::too_many_lines)] // one draw per option
fn draw(loose: &Loose, mut code: Code, base: &Rng) -> Code {
    let s = loose.random;
    // With chance `p`, `at` plus a value in `lo..hi` scaled by the strength.
    // Each option draws from its own stream whether or not it is used.
    let fill = |value: Option<f32>, at: f32, tag: u64, p: f32, lo: f32, hi: f32| {
        let mut r = base.fork(tag);
        let on = r.chance(p);
        let d = r.range(lo, hi) * s;
        value.unwrap_or(if s > 0.0 && on { at + d } else { at })
    };
    let set_tilt = loose.tilt.unwrap_or_default();
    let set_curve = loose.curve.unwrap_or(0.0);
    let tilt = (
        fill(loose.tilt.map(|t| t.0), 0.0, stream::YAW, 0.7, -40.0, 40.0),
        fill(
            loose.tilt.map(|t| t.1),
            0.0,
            stream::PITCH,
            0.7,
            -40.0,
            40.0,
        ),
    );
    let curve = fill(loose.curve, 0.0, stream::CURVATURE, 0.3, 0.0, 60.0);
    code.warp = fill(loose.warp, 0.0, stream::WARP_AMOUNT, 0.3, 0.0, 1.5);
    code.crumple = fill(loose.crumple, 0.0, stream::CRUMPLE_AMOUNT, 0.15, 0.3, 2.0);
    code.contrast = fill(loose.contrast, 1.0, stream::CONTRAST, 0.5, -0.6, 0.0);
    code.print_growth = fill(loose.print_growth, 0.0, stream::GROWTH, 0.5, -0.25, 0.25);
    code.damage = fill(loose.damage, 0.0, stream::DAMAGE_AMOUNT, 0.2, 0.0, 0.06);
    code.tilt = tilt;
    code.curve = curve;
    // Yaw and pitch together (and yaw on a bottle) also turn the label's
    // middle row; undo what the random part adds.
    code.rotate -= roll(&code, tilt, curve) - roll(&code, set_tilt, set_curve);

    // Occluders: those of the code, plus the drawn ones.
    let count = loose.occluders.map_or_else(
        || usize::from(s > 0.0 && base.fork(stream::OCCLUSIONS).chance(0.15)),
        usize::from,
    );
    if count > 0 {
        let lay = layout(&code);
        let (lw, lh) = lay.size;
        let mut rng = base.fork(stream::OCCLUDER_KINDS);
        for _ in 0..count {
            let kind = loose.occluder_kind.unwrap_or_else(|| {
                let t = rng.range(0.0, 1.0);
                if t < 0.3 {
                    Occluder::Sticker
                } else if t < 0.5 {
                    Occluder::Tape
                } else if t < 0.75 {
                    Occluder::Finger
                } else {
                    Occluder::Dirt
                }
            });
            // Uniform over the label, in shares of the symbol.
            let (lx, ly) = (rng.range(0.0, lw), rng.range(0.0, lh));
            let lx = if code.mirror { lw - lx } else { lx };
            let at = (
                (lx - lay.offset.0) / lay.symbol_size.0,
                (ly - lay.offset.1) / lay.symbol_size.1,
            );
            code.occluders
                .push(Occlusion::new(kind, at.0, at.1, loose.occluder_size));
        }
    }

    // Shine: a specular stripe at a random place. A set strength keeps the
    // code's own position and width.
    let mut light = base.fork(stream::SHINE);
    let (on, amount) = (light.chance(0.3), light.range(0.3, 0.9));
    let (position, width) = (light.range(-0.6, 0.6), light.range(0.16, 0.4));
    if let Some(strength) = loose.shine {
        code.specular.strength = strength;
    } else {
        code.specular.strength = if s > 0.0 && on { amount * s } else { 0.0 };
        code.specular.position = position;
        code.specular.width = width;
    }

    if let Some(color) = loose.bottle {
        let mut r = base.fork(stream::BOTTLE);
        let cap = CAPS[r.below(CAPS.len())];
        code.bottle = Some(Bottle {
            color,
            cap,
            top: r.range(0.1, 0.7),
            bottom: r.range(0.3, 1.8),
            shoulder: r.range(0.4, 1.0),
            neck: r.range(0.3, 0.45),
            neck_length: r.range(0.3, 0.9),
            cap_length: r.range(0.25, 0.45),
        });
    }
    code
}

impl Effects {
    /// Random effects for `seed` at `strength` 0 (none) to 1 (harsh but
    /// mostly still readable for 3+ pixel modules). Set fields afterwards to
    /// override what was drawn.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidOption`] for a `strength` outside 0-1.
    pub fn random(seed: u64, strength: f32) -> Result<Self> {
        check::within("random_effects", strength, 0.0, 1.0)?;
        let s = strength;
        let mut r = Rng::new(mix(seed ^ 0x00EF_FEC7));
        let mut maybe = |p: f32, lo: f32, hi: f32| {
            let on = r.chance(p * s.sqrt());
            let v = r.range(lo, hi) * s;
            if on { v } else { 0.0 }
        };
        let gradient = maybe(0.5, 0.1, 0.6);
        let vignette = maybe(0.4, 0.1, 0.5);
        let shadow = maybe(0.25, 0.2, 0.6);
        let glare = maybe(0.2, 0.2, 0.7);
        let defocus = maybe(0.25, 0.5, 2.0);
        let blur = maybe(0.5, 0.3, 1.5);
        let motion_blur = maybe(0.25, 1.0, 5.0);
        let motion_angle = maybe(1.0, 0.0, 180.0) / s.max(1e-3);
        let downsample = 1.0 + maybe(0.3, 0.2, 1.0);
        let noise = maybe(0.7, 1.0, 12.0);
        let shot_noise = maybe(0.3, 0.1, 1.0);
        let salt_pepper = maybe(0.15, 0.0005, 0.01);
        let gamma = 1.0 + maybe(0.4, -0.4, 0.6);
        let jpeg = maybe(0.5, 0.0, 1.0);
        // Drawn last, so that the draws above stay as they were.
        let chromatic = maybe(0.2, 0.5, 2.5);
        let white_balance = maybe(0.3, 0.2, 0.8);
        // The explicit directions and places of lighting come from a stream
        // of their own.
        let mut l = Rng::new(mix(seed ^ 0x11_6417));
        let gradient_angle = l.range(0.0, 360.0);
        let shadow_angle = l.range(0.0, 360.0);
        let shadow_offset = l.range(-0.3, 0.3);
        let shadow_softness = l.range(0.05, 0.25);
        let glare_at = (l.range(0.1, 0.9), l.range(0.1, 0.9));
        let glare_radius = l.range(0.08, 0.3);
        let warm_sign = if l.chance(0.5) { 1.0 } else { -1.0 };
        let tint_sign = if l.chance(0.5) { 1.0 } else { -1.0 };
        Ok(Self {
            gradient,
            gradient_angle,
            vignette,
            shadow,
            shadow_angle,
            shadow_offset,
            shadow_softness,
            glare: Glare {
                strength: glare,
                x: glare_at.0,
                y: glare_at.1,
                radius: glare_radius,
            },
            defocus,
            blur,
            motion_blur,
            motion_angle,
            downsample,
            noise,
            shot_noise,
            salt_pepper,
            gamma,
            jpeg_quality: if jpeg > 0.0 {
                (95.0 - 75.0 * jpeg) as u8
            } else {
                0
            },
            chromatic,
            warmth: white_balance * warm_sign,
            tint: white_balance * tint_sign * 0.5,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::augment::Truth;
    use crate::{BitMatrix, Format, Symbol, SymbolKind};

    fn block(n: usize, text: &str) -> Symbol {
        let mut m = BitMatrix::new(n, n);
        m.modules.fill(true);
        Symbol::new(Format::QrCode, SymbolKind::Matrix(m), text.to_string())
    }

    fn loose(n: usize, text: &str, random: f32) -> Loose {
        Loose {
            random,
            ..Loose::new(Code::new(block(n, text), 0.0, 0.0).module_px(3.0))
        }
    }

    fn rect(t: &Truth) -> (f32, f32, f32, f32) {
        let xs = t.corners.map(|p| p.0);
        let ys = t.corners.map(|p| p.1);
        let f = |v: [f32; 4], lo: bool| {
            v.into_iter()
                .fold(if lo { f32::MAX } else { f32::MIN }, |a, b| {
                    if lo { a.min(b) } else { a.max(b) }
                })
        };
        (f(xs, true), f(ys, true), f(xs, false), f(ys, false))
    }

    #[test]
    fn too_big_is_an_error() {
        let r = RandomScene::new(Scene::new(50, 50))
            .add(Loose::new(
                Code::new(block(30, "a"), 0.0, 0.0).module_px(4.0),
            ))
            .render();
        assert!(r.is_err());
    }

    #[test]
    fn resolving_is_deterministic_and_exact() {
        let scene = RandomScene::new(Scene::new(300, 200).seed(4))
            .add(loose(12, "a", 1.0))
            .add(loose(12, "b", 1.0));
        let (a, b) = (scene.resolve().unwrap(), scene.resolve().unwrap());
        assert_eq!(a, b);
        assert_eq!(scene.render().unwrap(), scene.render().unwrap());
        let other = RandomScene {
            scene: Scene::new(300, 200).seed(5),
            ..scene.clone()
        };
        assert_ne!(a, other.resolve().unwrap());
        // The resolved codes carry explicit seeds and positions.
        assert!(a.codes.iter().all(|c| c.seed.is_some()));
    }

    #[test]
    fn explicit_values_win_and_defaults_count() {
        let mut l = loose(12, "a", 1.0);
        l.tilt = Some((0.0, 0.0));
        l.curve = Some(0.0);
        l.warp = Some(0.0);
        l.crumple = Some(0.0);
        l.contrast = Some(1.0);
        l.print_growth = Some(0.0);
        l.damage = Some(0.0);
        l.occluders = Some(0);
        l.shine = Some(0.0);
        l.at = Some((100.0, 80.0));
        for seed in 0..20 {
            let scene = RandomScene::new(Scene::new(200, 160).seed(seed))
                .add(l.clone())
                .resolve()
                .unwrap();
            let c = &scene.codes[0];
            assert_eq!(c.at, (100.0, 80.0));
            assert_eq!(c.tilt, (0.0, 0.0));
            assert!(c.curve == 0.0 && c.warp == 0.0 && c.crumple == 0.0);
            assert_eq!(c.contrast.to_bits(), 1.0_f32.to_bits());
            assert!(c.print_growth == 0.0 && c.damage == 0.0);
            assert!(c.occluders.is_empty() && c.specular.strength == 0.0);
        }
    }

    #[test]
    fn strength_zero_draws_nothing() {
        let scene = RandomScene::new(Scene::new(200, 160).seed(3))
            .add(loose(12, "a", 0.0))
            .resolve()
            .unwrap();
        let c = &scene.codes[0];
        assert!(c.tilt == (0.0, 0.0) && c.curve == 0.0 && c.damage == 0.0);
        assert!(c.occluders.is_empty() && c.specular.strength == 0.0 && c.rotate == 0.0);
    }

    #[test]
    fn random_codes_do_not_overlap_and_avoid_explicit_ones() {
        for seed in 0..10 {
            let explicit = Loose {
                at: Some((100.0, 100.0)),
                ..loose(12, "fixed", 0.0)
            };
            // The explicit code comes last but is still kept clear of.
            let scene = RandomScene::new(Scene::new(400, 300).seed(seed))
                .add(loose(12, "a", 1.0))
                .add(loose(12, "b", 1.0))
                .add(explicit);
            let sample = scene.render().unwrap();
            let rects: Vec<_> = sample.codes.iter().map(rect).collect();
            for i in 0..rects.len() {
                for j in 0..i {
                    let (a, b) = (rects[i], rects[j]);
                    let apart = a.2 <= b.0 || b.2 <= a.0 || a.3 <= b.1 || b.3 <= a.1;
                    assert!(apart, "seed {seed}: {a:?} overlaps {b:?}");
                }
            }
        }
    }

    #[test]
    fn random_never_rotates_a_code() {
        for seed in 0..20 {
            let scene = RandomScene::new(Scene::new(300, 300).seed(seed))
                .add(loose(12, "a", 1.0))
                .resolve()
                .unwrap();
            let c = &scene.codes[0];
            let sample = scene.render().unwrap();
            let t = &sample.codes[0];
            // The middle row of the symbol stays level.
            let mid =
                |a: (f32, f32), b: (f32, f32)| (f32::midpoint(a.0, b.0), f32::midpoint(a.1, b.1));
            let (l, r) = (
                mid(t.corners[0], t.corners[3]),
                mid(t.corners[1], t.corners[2]),
            );
            let drift = (r.1 - l.1) / (r.0 - l.0);
            assert!(drift.abs() < 0.2, "seed {seed}: {drift} ({:?})", c.tilt);
        }
    }

    #[test]
    fn off_canvas_codes_stay_visible() {
        for seed in 0..10 {
            let mut l = loose(12, "a", 0.0);
            l.off_canvas = 0.5;
            let sample = RandomScene::new(Scene::new(120, 90).seed(seed))
                .add(l)
                .render()
                .unwrap();
            assert!(
                sample.codes[0].visible >= 0.4,
                "{}",
                sample.codes[0].visible
            );
        }
    }

    #[test]
    fn random_effects_are_valid_and_seeded() {
        for seed in 0..30 {
            let e = Effects::random(seed, 1.0).unwrap();
            check::effects(&e).unwrap();
            assert_eq!(e, Effects::random(seed, 1.0).unwrap());
        }
        assert_eq!(Effects::random(3, 0.0).unwrap().gradient, 0.0);
        assert!(Effects::random(3, 1.5).is_err());
    }
}
