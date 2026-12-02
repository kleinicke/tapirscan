//! Synthetic training and test images: place one or more symbols on a canvas
//! with seeded geometric and photometric distortions, and get exact ground
//! truth back for each.
//!
//! ```
//! use tapirscan_write::augment::{Background, Code, Effects, Scene};
//! use tapirscan_write::{encode, Format, Options};
//!
//! let qr = encode(Format::QrCode, b"hello", &Options::default()).unwrap();
//! let ean = encode(Format::Ean13, b"400638133393", &Options::default()).unwrap();
//! let mut effects = Effects::default();
//! effects.blur = 0.8;
//! effects.noise = 4.0;
//! let sample = Scene::new(640, 480)
//!     .seed(7)
//!     .background(Background::Clutter)
//!     .add(Code::new(qr).module_px(4.0).rotate(20.0).tilt(15.0, -10.0))
//!     .add(Code::new(ean).at(450.0, 360.0).module_px(2.0))
//!     .effects(effects)
//!     .render()
//!     .unwrap();
//! assert_eq!(sample.codes.len(), 2);
//! assert!(sample.codes[0].module_px > 3.9);
//! ```
//!
//! The same scene and seed give the same image with the same build. Pixels can
//! differ slightly between platforms, whose math libraries differ.

// Pixel coordinates and counts convert between `usize` and `f32`; canvases
// stay far below 2^24 pixels per side, so the conversions are exact.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

mod background;
mod decoy;
mod filters;
mod geometry;
mod readability;
mod rng;

pub use background::Background;

use crate::render::grid;
use crate::symbol::{BitMatrix, QuietZone, Symbol, SymbolKind};
use crate::{Error, Format, Image, Result};
use filters::Planes;
use geometry::{Mapping, Shape, bounds};
use readability::Probe;
use rng::{Rng, mix};

/// One code to place on a [`Scene`]. Every distortion defaults to none; the
/// builder methods set them.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Code {
    /// The symbol to draw.
    pub symbol: Symbol,
    /// Centre of the code on the canvas in pixels; `None` picks a random
    /// position where the code fits fully and overlaps no other code.
    pub center: Option<(f32, f32)>,
    /// Smallest module size in pixels after all geometric distortions (the
    /// narrowest bar of a linear code, or the thinnest cell side).
    pub module_px: f32,
    /// In-plane rotation in degrees, clockwise.
    pub rotation: f32,
    /// Perspective tilt in degrees: (yaw about the vertical axis, pitch about
    /// the horizontal axis).
    pub tilt: (f32, f32),
    /// Camera distance in label diagonals; smaller is a stronger perspective.
    pub distance: f32,
    /// Cylinder curvature: the angle in degrees the label's half width wraps
    /// around a vertical cylinder (0 = flat, up to about 80).
    pub curvature: f32,
    /// Smooth paper warp amplitude in modules.
    pub warp: f32,
    /// Mirror the code left to right.
    pub mirrored: bool,
    /// Swap dark and light (light modules on a dark background).
    pub inverted: bool,
    /// Ink color (RGB).
    pub foreground: [u8; 3],
    /// Label color (RGB) behind the symbol and its quiet zone; `None` prints
    /// directly on the scene background.
    pub background: Option<[u8; 3]>,
    /// Contrast between ink and label, 0-1 (1 = the colors as given).
    pub contrast: f32,
    /// Print gain (positive) or loss (negative) in modules: dark elements grow
    /// by this much in total, light ones shrink by it.
    pub print_growth: f32,
    /// Quiet zone in modules; `None` keeps the symbol's recommended one. Use
    /// smaller values to truncate it.
    pub quiet_zone: Option<QuietZone>,
    /// Bar height in modules for linear codes; `None` keeps the default.
    pub bar_height: Option<u16>,
    /// Fraction (0-1) of module cells flipped between dark and light.
    pub damage: f32,
    /// Number of opaque blobs (stickers, fingers) drawn over the code.
    pub occlusions: u8,
    /// Halftone screen period in pixels (0 = solid ink). Prints both colors
    /// as a 45° dot screen; small periods cause moiré.
    pub halftone: f32,
    /// Glossy surface, 0-1: a specular stripe along the label (along the
    /// bottle on a curved label) that washes ink out towards white, plus
    /// darker sides on a curved label. 0 = matte.
    pub shine: f32,
    /// Strength (0-1) of extra random geometry and print variation, drawn
    /// from the scene seed: rotation, tilt, curvature, warp, contrast, print
    /// growth, damage and occlusions.
    pub random: f32,
}

impl Code {
    /// Upright code at a random position with 3-pixel modules.
    #[must_use]
    pub fn new(symbol: Symbol) -> Self {
        Self {
            symbol,
            center: None,
            module_px: 3.0,
            rotation: 0.0,
            tilt: (0.0, 0.0),
            distance: 2.5,
            curvature: 0.0,
            warp: 0.0,
            mirrored: false,
            inverted: false,
            foreground: [0, 0, 0],
            background: Some([255, 255, 255]),
            contrast: 1.0,
            print_growth: 0.0,
            quiet_zone: None,
            bar_height: None,
            damage: 0.0,
            occlusions: 0,
            halftone: 0.0,
            shine: 0.0,
            random: 0.0,
        }
    }

    /// Centre the code at (`x`, `y`) pixels.
    #[must_use]
    pub fn at(mut self, x: f32, y: f32) -> Self {
        self.center = Some((x, y));
        self
    }

    /// Smallest module size in pixels after distortion.
    #[must_use]
    pub fn module_px(mut self, px: f32) -> Self {
        self.module_px = px;
        self
    }

    /// Rotate clockwise by `degrees`.
    #[must_use]
    pub fn rotate(mut self, degrees: f32) -> Self {
        self.rotation = degrees;
        self
    }

    /// Perspective tilt in degrees (yaw, pitch).
    #[must_use]
    pub fn tilt(mut self, yaw: f32, pitch: f32) -> Self {
        self.tilt = (yaw, pitch);
        self
    }

    /// Wrap around a cylinder (degrees covered by the half width).
    #[must_use]
    pub fn curve(mut self, degrees: f32) -> Self {
        self.curvature = degrees;
        self
    }

    /// Paper warp amplitude in modules.
    #[must_use]
    pub fn warp(mut self, modules: f32) -> Self {
        self.warp = modules;
        self
    }

    /// Mirror left to right.
    #[must_use]
    pub fn mirror(mut self) -> Self {
        self.mirrored = true;
        self
    }

    /// Light modules on a dark background.
    #[must_use]
    pub fn invert(mut self) -> Self {
        self.inverted = true;
        self
    }

    /// Ink and label colors (RGB).
    #[must_use]
    pub fn colors(mut self, foreground: [u8; 3], background: [u8; 3]) -> Self {
        self.foreground = foreground;
        self.background = Some(background);
        self
    }

    /// Print straight onto the scene background (no label).
    #[must_use]
    pub fn transparent(mut self) -> Self {
        self.background = None;
        self
    }

    /// Ink-to-label contrast, 0-1.
    #[must_use]
    pub fn contrast(mut self, contrast: f32) -> Self {
        self.contrast = contrast;
        self
    }

    /// Print gain (positive) or loss (negative) in modules.
    #[must_use]
    pub fn print_growth(mut self, modules: f32) -> Self {
        self.print_growth = modules;
        self
    }

    /// Quiet zone of `modules` on every side.
    #[must_use]
    pub fn quiet_zone(mut self, modules: u16) -> Self {
        self.quiet_zone = Some(QuietZone::uniform(modules));
        self
    }

    /// Bar height in modules (linear codes).
    #[must_use]
    pub fn bar_height(mut self, modules: u16) -> Self {
        self.bar_height = Some(modules);
        self
    }

    /// Flip this fraction of module cells.
    #[must_use]
    pub fn damage(mut self, fraction: f32) -> Self {
        self.damage = fraction;
        self
    }

    /// Draw `count` opaque blobs over the code.
    #[must_use]
    pub fn occlude(mut self, count: u8) -> Self {
        self.occlusions = count;
        self
    }

    /// Halftone screen with this period in pixels.
    #[must_use]
    pub fn halftone(mut self, period_px: f32) -> Self {
        self.halftone = period_px;
        self
    }

    /// Glossy surface with a specular stripe of this strength (0-1).
    #[must_use]
    pub fn shine(mut self, strength: f32) -> Self {
        self.shine = strength;
        self
    }

    /// Add seeded random distortions of this strength (0-1).
    #[must_use]
    pub fn random(mut self, strength: f32) -> Self {
        self.random = strength;
        self
    }
}

/// Whole-image effects, applied in this order after the codes are drawn:
/// illumination, defocus, Gaussian blur, motion blur, down-and-up sampling,
/// noise, gamma, JPEG-like compression. Every field defaults to off; start
/// from [`Effects::default`] and set the ones you need.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Effects {
    /// Linear illumination gradient strength, 0-1.
    pub gradient: f32,
    /// Vignette strength, 0-1 (darkening at the corners).
    pub vignette: f32,
    /// Soft shadow edge darkness, 0-1.
    pub shadow: f32,
    /// Specular glare spot strength, 0-1.
    pub glare: f32,
    /// Defocus disk radius in pixels.
    pub defocus: f32,
    /// Gaussian blur sigma in pixels.
    pub blur: f32,
    /// Motion blur length in pixels.
    pub motion_blur: f32,
    /// Motion blur direction in degrees.
    pub motion_angle: f32,
    /// Downsample by this factor, then upscale back (1 or less = off).
    pub downsample: f32,
    /// Gaussian noise sigma (0-255 scale).
    pub noise: f32,
    /// Signal-dependent (Poisson-like) noise: variance = `shot_noise` × value.
    pub shot_noise: f32,
    /// Fraction of pixels set to pure black or white.
    pub salt_pepper: f32,
    /// Gamma curve exponent (0 or 1 = off).
    pub gamma: f32,
    /// JPEG-like block quantisation quality, 1-99 (0 = off).
    pub jpeg_quality: u8,
}

impl Effects {
    /// Random effects for `seed` at `strength` 0 (none) to 1 (harsh but
    /// mostly still readable for 3+ pixel modules).
    #[must_use]
    pub fn random(seed: u64, strength: f32) -> Self {
        let s = strength.clamp(0.0, 1.0);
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
        Self {
            gradient,
            vignette,
            shadow,
            glare,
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
        }
    }
}

/// Ground truth for one placed code.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Truth {
    /// Format.
    pub format: Format,
    /// The symbol's text.
    pub text: String,
    /// Corners of the symbol (quiet zone excluded) in output pixels, in the
    /// symbol's own order: top-left, top-right, bottom-right, bottom-left.
    /// Mirrored codes therefore list them counter-clockwise.
    pub corners: [(f32, f32); 4],
    /// Smallest module size in pixels after the geometric distortions.
    pub module_px: f32,
    /// Smallest bar, space or cell in pixels after print growth and
    /// downsampling as well: the resolution a reader really gets.
    pub element_px: f32,
    /// Drawn mirrored.
    pub mirrored: bool,
    /// Drawn with light modules on dark.
    pub inverted: bool,
    /// Readability margin of the weakest intact module, measured on the final
    /// image at the module centre: `2 (v - T) / (L - D)` for a light module
    /// (the sign flipped for a dark one), with `L` and `D` the mean light and
    /// dark centre levels within a few modules and `T` their midpoint. 1 is a
    /// module as clean as its neighbours, 0 sits on the threshold, negative
    /// is on the wrong side. Damaged and occluded modules are left out; linear
    /// codes report their best of five scan lines. -1 when nothing is visible.
    pub margin: f32,
    /// 5th percentile of the same margins: robust to a few bad pixels.
    pub margin_p5: f32,
    /// Share of module centres (0-1) on the wrong side of the threshold or
    /// not visible, damaged and occluded modules included: what error
    /// correction has to absorb. Linear codes: of the best scan line.
    pub errors: f32,
    /// Mean light minus mean dark centre level, in 8-bit levels (absolute).
    pub contrast: f32,
}

/// A rendered scene: the image plus one [`Truth`] per code, in the order the
/// codes were added.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Sample {
    /// Gray (1 channel) or RGBA (4 channels) image.
    pub image: Image,
    /// Ground truth per code.
    pub codes: Vec<Truth>,
    /// Corners of each decoy patch (top-left, top-right, bottom-right,
    /// bottom-left before rotation): areas where a reader should find nothing.
    pub decoys: Vec<[(f32, f32); 4]>,
}

/// A canvas with codes, a background and effects.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Scene {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// Seed for every random choice.
    pub seed: u64,
    /// Output RGBA instead of gray.
    pub color: bool,
    /// Background.
    pub background: Background,
    /// Codes, drawn in order (later ones on top).
    pub codes: Vec<Code>,
    /// Whole-image effects.
    pub effects: Effects,
    /// Number of barcode-like patches that are not codes (bars, zebra
    /// stripes, random cells, nested squares), placed away from the codes.
    pub decoys: u8,
}

impl Scene {
    /// Empty white gray canvas, seed 0.
    #[must_use]
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            seed: 0,
            color: false,
            background: Background::default(),
            codes: Vec::new(),
            effects: Effects::default(),
            decoys: 0,
        }
    }

    /// Add `count` barcode-like patches that are not codes.
    #[must_use]
    pub fn decoys(mut self, count: u8) -> Self {
        self.decoys = count;
        self
    }

    /// Seed for every random choice.
    #[must_use]
    pub fn seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    /// RGBA output instead of gray.
    #[must_use]
    pub fn color(mut self) -> Self {
        self.color = true;
        self
    }

    /// Background.
    #[must_use]
    pub fn background(mut self, background: Background) -> Self {
        self.background = background;
        self
    }

    /// Add a code (drawn over earlier ones).
    #[must_use]
    #[allow(clippy::should_implement_trait)] // builder method; `Scene + Code` would read worse
    pub fn add(mut self, code: Code) -> Self {
        self.codes.push(code);
        self
    }

    /// Whole-image effects.
    #[must_use]
    pub fn effects(mut self, effects: Effects) -> Self {
        self.effects = effects;
        self
    }

    /// Draw the scene.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidOption`] for an empty canvas, a background image whose
    /// data does not match its size, a non-positive or non-finite code option,
    /// a tilt too steep for the camera distance, or a randomly placed code
    /// that does not fit next to the others.
    pub fn render(&self) -> Result<Sample> {
        if self.width == 0 || self.height == 0 {
            return Err(Error::InvalidOption("empty canvas".into()));
        }
        if let Background::Image(src) = &self.background
            && (src.width == 0
                || src.height == 0
                || src.channels == 0
                || src.data.len() != src.width * src.height * src.channels)
        {
            return Err(Error::InvalidOption(
                "background image needs width * height * channels bytes".into(),
            ));
        }
        let root = Rng::new(mix(self.seed));
        let channels = if self.color { 3 } else { 1 };
        let mut img = Planes::new(self.width, self.height, channels);
        background::fill(&mut img, &self.background, &mut root.fork(1));
        let mut prepared = self
            .codes
            .iter()
            .enumerate()
            .map(|(i, code)| {
                let mut rng = root.fork(100 + i as u64);
                Prepared::new(code, &mut rng, channels).map(|p| (p, rng))
            })
            .collect::<Result<Vec<_>>>()?;
        // Codes at explicit positions first, so random ones keep clear of them
        // whatever their order in the scene.
        let mut placed: Vec<Option<(f32, f32, f32, f32)>> = vec![None; self.codes.len()];
        for explicit in [true, false] {
            for (i, (code, (p, rng))) in self.codes.iter().zip(&mut prepared).enumerate() {
                if code.center.is_some() != explicit {
                    continue;
                }
                let taken: Vec<_> = placed.iter().flatten().copied().collect();
                p.mapping = place(p.mapping.clone(), code, &taken, self, rng)?;
                placed[i] = Some(bounds(&p.mapping.outline()));
            }
        }
        let placed: Vec<_> = placed.into_iter().flatten().collect();
        let mut truths = Vec::with_capacity(self.codes.len());
        let mut probes = Vec::with_capacity(self.codes.len());
        for (code, (mut prepared, _)) in self.codes.iter().zip(prepared) {
            prepared.draw(&mut img);
            truths.push(prepared.truth(code, &self.effects));
            prepared.locate_probes(self.width, self.height);
            probes.push(std::mem::take(&mut prepared.probes));
        }
        let decoys = decoy::draw(
            &mut img,
            &placed,
            usize::from(self.decoys),
            &mut root.fork(3),
        );
        let e = &self.effects;
        let mut rng = root.fork(2);
        filters::illuminate(
            &mut img, e.gradient, e.vignette, e.shadow, e.glare, &mut rng,
        );
        filters::defocus(&mut img, e.defocus);
        filters::gaussian(&mut img, e.blur);
        filters::motion(&mut img, e.motion_blur, e.motion_angle.to_radians());
        filters::resample(&mut img, e.downsample);
        filters::noise(&mut img, e.noise, e.shot_noise, e.salt_pepper, &mut rng);
        if e.gamma > 0.0 {
            filters::gamma(&mut img, e.gamma);
        }
        filters::jpeg(&mut img, e.jpeg_quality);
        let image = to_image(&img);
        for (t, p) in truths.iter_mut().zip(&probes) {
            let s = readability::score(p, &image);
            (t.margin, t.margin_p5, t.errors, t.contrast) =
                (s.margin, s.margin_p5, s.errors, s.contrast);
        }
        Ok(Sample {
            image,
            codes: truths,
            decoys,
        })
    }
}

fn to_image(img: &Planes) -> Image {
    let n = img.width * img.height;
    let q = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    let data = if img.planes.len() == 1 {
        img.planes[0].iter().map(|&v| q(v)).collect()
    } else {
        let mut out = Vec::with_capacity(n * 4);
        for i in 0..n {
            out.extend([
                q(img.planes[0][i]),
                q(img.planes[1][i]),
                q(img.planes[2][i]),
                255,
            ]);
        }
        out
    };
    Image {
        width: img.width,
        height: img.height,
        channels: if img.planes.len() == 1 { 1 } else { 4 },
        data,
    }
}

/// Fast module lookup in symbol coordinates.
enum Lookup {
    Grid(BitMatrix),
    Shape(Symbol),
}

impl Lookup {
    #[inline]
    fn dark(&self, u: f32, v: f32) -> bool {
        match self {
            Self::Grid(m) => {
                u >= 0.0 && v >= 0.0 && {
                    let (x, y) = (u as usize, v as usize);
                    x < m.width && y < m.height && m.modules[y * m.width + x]
                }
            }
            Self::Shape(sym) => sym.dark_at(u, v),
        }
    }
}

struct Prepared {
    mapping: Mapping,
    lookup: Lookup,
    /// Quiet zone (left, top) in modules: the symbol's offset in the label.
    offset: (f32, f32),
    /// Symbol size in modules.
    symbol_size: (f32, f32),
    mirrored: bool,
    growth: f32,
    ink: [f32; 3],
    /// Opacity of the ink over the scene (only below 1 without a label).
    ink_alpha: f32,
    label: Option<[f32; 3]>,
    /// Label rectangles (x, y, w, h) in modules with a color.
    blobs: Vec<Blob>,
    halftone: f32,
    samples: usize,
    /// Only the x direction carries data (linear and postal codes).
    linear: bool,
    /// Module centres for the readability margin.
    probes: Vec<Probe>,
    /// Specular stripe strength, centre and width (surface angles, radians).
    shine: (f32, f32, f32),
}

/// A label rectangle (x, y, w, h) in modules and its color.
type Blob = ((f32, f32, f32, f32), [f32; 3]);

impl Prepared {
    #[allow(clippy::too_many_lines)] // resolves every per-code option in one pass
    fn new(code: &Code, rng: &mut Rng, channels: usize) -> Result<Self> {
        if !(code.module_px > 0.0 && code.module_px.is_finite()) {
            return Err(Error::InvalidOption("module_px must be positive".into()));
        }
        let (cx, cy) = code.center.unwrap_or_default();
        let values = [
            cx,
            cy,
            code.rotation,
            code.tilt.0,
            code.tilt.1,
            code.distance,
            code.curvature,
            code.warp,
            code.contrast,
            code.print_growth,
            code.damage,
            code.halftone,
            code.shine,
            code.random,
        ];
        if !values.iter().all(|v| v.is_finite()) {
            return Err(Error::InvalidOption("code options must be finite".into()));
        }
        let s = code.random.clamp(0.0, 1.0);
        // Any rotation is equally plausible, so random rotation ignores the strength.
        let rotation = code.rotation
            + if s > 0.0 {
                rng.range(-180.0, 180.0)
            } else {
                0.0
            };
        let mut jitter = |p: f32, lo: f32, hi: f32| {
            if s > 0.0 && rng.chance(p) {
                rng.range(lo, hi) * s
            } else {
                0.0
            }
        };
        // module_px is the smallest module, so the label grows as 1/cos(tilt):
        // keep each angle off 90 degrees.
        if code.tilt.0.abs() > MAX_TILT || code.tilt.1.abs() > MAX_TILT {
            return Err(Error::InvalidOption(format!(
                "tilt angles are limited to ±{MAX_TILT} degrees"
            )));
        }
        let tilt = (
            (code.tilt.0 + jitter(0.7, -40.0, 40.0)).clamp(-MAX_TILT, MAX_TILT),
            (code.tilt.1 + jitter(0.7, -40.0, 40.0)).clamp(-MAX_TILT, MAX_TILT),
        );
        let curvature = code.curvature + jitter(0.3, 0.0, 60.0);
        let warp = code.warp + jitter(0.3, 0.0, 1.5);
        let contrast = (code.contrast * (1.0 - jitter(0.5, 0.0, 0.6))).clamp(0.0, 1.0);
        let growth = code.print_growth + jitter(0.5, -0.25, 0.25);
        let damage = (code.damage + jitter(0.2, 0.0, 0.04)).clamp(0.0, 1.0);
        let occlusions = usize::from(code.occlusions) + usize::from(jitter(0.15, 1.0, 1.01) > 0.0);

        let symbol = &code.symbol;
        let qz = code.quiet_zone.unwrap_or(symbol.quiet_zone);
        let mut lookup = match grid(symbol, code.bar_height) {
            Some(m) => Lookup::Grid(m),
            None => Lookup::Shape(symbol.clone()),
        };
        let symbol_size = match &lookup {
            Lookup::Grid(m) => (m.width as f32, m.height as f32),
            Lookup::Shape(sym) => (sym.width(), sym.height()),
        };
        let mut probes = module_probes(symbol, &lookup, symbol_size);
        if damage > 0.0 {
            let seed = rng.next_u64();
            let m = match &mut lookup {
                Lookup::Grid(m) => m,
                Lookup::Shape(sym) => match &mut sym.kind {
                    SymbolKind::Hexagonal(m) | SymbolKind::Matrix(m) | SymbolKind::Dots(m) => m,
                    _ => unreachable!("grid() covers every other kind"),
                },
            };
            let threshold = (f64::from(damage) * 16_777_216.0) as u64;
            for (i, cell) in m.modules.iter_mut().enumerate() {
                if mix(seed ^ i as u64) >> 40 < threshold {
                    *cell = !*cell;
                }
            }
        }
        let offset = (f32::from(qz.left), f32::from(qz.top));
        let size = (
            offset.0 + symbol_size.0 + f32::from(qz.right),
            offset.1 + symbol_size.1 + f32::from(qz.bottom),
        );
        let shape = Shape {
            rotation: rotation.to_radians(),
            tilt: (tilt.0.to_radians(), tilt.1.to_radians()),
            distance: code.distance,
            curvature: curvature.to_radians(),
            warp,
        };
        let mapping = Mapping::new(size, &shape, rng);
        // Past a tenfold magnification the near edge heads for the camera
        // plane and the projected label stretches without bound.
        if mapping.min_depth() < 0.1 {
            return Err(Error::InvalidOption(
                "tilt is too steep for the camera distance".into(),
            ));
        }
        // Own stream, so adding shine leaves every other random draw as it was.
        let mut light = rng.fork(0x5348_494E);
        let shine = (code.shine
            + if s > 0.0 && light.chance(0.3) {
                light.range(0.3, 0.9) * s
            } else {
                0.0
            })
        .clamp(0.0, 1.0);
        let span = if mapping.curved() {
            shape.curvature.min(std::f32::consts::FRAC_PI_2 * 0.95)
        } else {
            0.5
        };
        let shine = (shine, light.range(-0.6, 0.6) * span, light.range(0.08, 0.2));

        let (mut ink, mut label) = (
            background::color(code.foreground, channels),
            code.background.map(|c| background::color(c, channels)),
        );
        // Ink opacity over the scene: contrast on a transparent code.
        let mut ink_alpha = 1.0;
        match label {
            Some(l) => {
                for k in 0..3 {
                    ink[k] = l[k] + (ink[k] - l[k]) * contrast;
                }
            }
            None if !code.inverted => ink_alpha = contrast,
            None => {}
        }
        if code.inverted {
            // Without a label, an inverted code is the background color of
            // the ink: draw the ink as the label and leave modules unprinted.
            let l = label.unwrap_or([255.0; 3]);
            (ink, label) = (l, Some(ink));
        }
        let blobs: Vec<Blob> = (0..occlusions)
            .map(|_| {
                let (w, h) = (size.0 * rng.range(0.08, 0.3), size.1 * rng.range(0.08, 0.3));
                let rect = (rng.range(0.0, size.0 - w), rng.range(0.0, size.1 - h), w, h);
                let c: [u8; 3] = std::array::from_fn(|_| rng.below(256) as u8);
                (rect, background::color(c, channels))
            })
            .collect();
        for p in &mut probes {
            let (u, v) = p.cell;
            let lx = offset.0 + u;
            let l = (if code.mirrored { size.0 - lx } else { lx }, offset.1 + v);
            let occluded = blobs.iter().any(|((bx, by, bw, bh), _)| {
                l.0 >= *bx && l.0 < bx + bw && l.1 >= *by && l.1 < by + bh
            });
            p.intact = !occluded && lookup.dark(u, v) == p.dark;
        }
        let linear = matches!(
            symbol.kind,
            SymbolKind::Linear(_) | SymbolKind::FourState(_)
        );
        let samples = if code.halftone > 0.0 || code.module_px < 2.0 {
            4
        } else if code.module_px < 5.0 {
            3
        } else {
            2
        };
        Ok(Self {
            mapping,
            lookup,
            offset,
            symbol_size,
            mirrored: code.mirrored,
            growth,
            ink,
            ink_alpha,
            label,
            blobs,
            halftone: code.halftone,
            samples,
            linear,
            probes,
            shine,
        })
    }

    /// Canvas positions of the probes; a probe off the canvas or on the
    /// hidden side of a curved label has none.
    fn locate_probes(&mut self, width: usize, height: usize) {
        let lw = self.mapping.size.0;
        let (ox, oy) = self.offset;
        let (w, h) = (width as f32, height as f32);
        for p in &mut self.probes {
            let lx = ox + p.cell.0;
            let l = (if self.mirrored { lw - lx } else { lx }, oy + p.cell.1);
            let c = self.mapping.forward(l);
            let visible = c.0 >= 0.0
                && c.1 >= 0.0
                && c.0 < w
                && c.1 < h
                && self
                    .mapping
                    .inverse(c)
                    .is_some_and(|q| (q.0 - l.0).abs() + (q.1 - l.1).abs() < 0.05);
            p.pos = visible.then_some(c);
        }
    }

    /// Label rectangle of the symbol, mirrored as drawn.
    fn symbol_area(&self) -> (f32, f32, f32, f32) {
        let x = if self.mirrored {
            self.mapping.size.0 - self.offset.0 - self.symbol_size.0
        } else {
            self.offset.0
        };
        (x, self.offset.1, self.symbol_size.0, self.symbol_size.1)
    }

    #[inline]
    fn dark(&self, u: f32, v: f32) -> bool {
        self.lookup.dark(u, v)
    }

    /// Glossy lighting at label column `x`: darker sides on a cylinder and a
    /// specular stripe that blends towards white.
    #[inline]
    fn light(&self, x: f32, c: [f32; 3]) -> [f32; 3] {
        let (strength, at, width) = self.shine;
        if strength <= 0.0 {
            return c;
        }
        let a = self.mapping.surface_angle(x);
        let diffuse = if self.mapping.curved() {
            1.0 - 0.5 * strength * (1.0 - a.cos())
        } else {
            1.0
        };
        let d = (a - at) / width;
        let spec = strength * (-d * d).exp();
        c.map(|v| {
            let v = v * diffuse;
            v + (255.0 - v) * spec
        })
    }

    /// Ink at a label point, with print growth.
    #[inline]
    fn inked(&self, p: (f32, f32)) -> bool {
        let lx = if self.mirrored {
            self.mapping.size.0 - p.0
        } else {
            p.0
        };
        let (u, v) = (lx - self.offset.0, p.1 - self.offset.1);
        let g = self.growth / 2.0;
        if g == 0.0 {
            return self.dark(u, v);
        }
        let probes = [(u - g, v), (u + g, v), (u, v - g), (u, v + g)];
        let probes = if self.linear {
            &probes[..2]
        } else {
            &probes[..]
        };
        if g > 0.0 {
            self.dark(u, v) || probes.iter().any(|&(a, b)| self.dark(a, b))
        } else {
            self.dark(u, v) && probes.iter().all(|&(a, b)| self.dark(a, b))
        }
    }

    fn draw(&self, img: &mut Planes) {
        let (x0, y0, x1, y1) = bounds(&self.mapping.outline());
        let (w, h) = (img.width, img.height);
        let xs = (x0.floor().max(0.0) as usize)..((x1.ceil().max(0.0) as usize).min(w));
        let ys = (y0.floor().max(0.0) as usize)..((y1.ceil().max(0.0) as usize).min(h));
        let n = self.samples;
        let step = 1.0 / n as f32;
        let ch = img.planes.len();
        let (lw, lh) = self.mapping.size;
        for y in ys {
            for x in xs.clone() {
                let i = y * w + x;
                let canvas: [f32; 3] =
                    std::array::from_fn(|k| if k < ch { img.planes[k][i] } else { 0.0 });
                let mut acc = [0.0f32; 3];
                let mut touched = false;
                for sy in 0..n {
                    for sx in 0..n {
                        let c = (
                            x as f32 + (sx as f32 + 0.5) * step,
                            y as f32 + (sy as f32 + 0.5) * step,
                        );
                        let color = match self.mapping.inverse(c) {
                            Some(p) if p.0 >= 0.0 && p.1 >= 0.0 && p.0 < lw && p.1 < lh => {
                                touched = true;
                                let blob = self.blobs.iter().find(|((bx, by, bw, bh), _)| {
                                    p.0 >= *bx && p.0 < bx + bw && p.1 >= *by && p.1 < by + bh
                                });
                                let base = match blob {
                                    Some((_, color)) => *color,
                                    None if self.inked(p) => {
                                        let a = self.ink_alpha;
                                        std::array::from_fn(|k| {
                                            self.ink[k] * a + canvas[k] * (1.0 - a)
                                        })
                                    }
                                    None => self.label.unwrap_or(canvas),
                                };
                                let surface = if self.halftone > 0.0 && blob.is_none() {
                                    let period = self.halftone;
                                    let r = std::f32::consts::FRAC_1_SQRT_2; // 45° screen
                                    let (u, v) = ((c.0 + c.1) * r, (c.1 - c.0) * r);
                                    let t = 0.5
                                        + 0.25
                                            * ((std::f32::consts::TAU * u / period).cos()
                                                + (std::f32::consts::TAU * v / period).cos());
                                    base.map(|b| if t < 1.0 - b / 255.0 { 0.0 } else { 255.0 })
                                } else {
                                    base
                                };
                                self.light(p.0, surface)
                            }
                            _ => canvas,
                        };
                        for k in 0..ch {
                            acc[k] += color[k];
                        }
                    }
                }
                if touched {
                    let inv = 1.0 / (n * n) as f32;
                    for (plane, a) in img.planes.iter_mut().zip(&acc).take(ch) {
                        plane[i] = a * inv;
                    }
                }
            }
        }
    }

    fn truth(&self, code: &Code, effects: &Effects) -> Truth {
        let (ox, oy) = self.offset;
        let (sw, sh) = self.symbol_size;
        let lw = self.mapping.size.0;
        let mirror = |x: f32| if self.mirrored { lw - x } else { x };
        let corners = [(ox, oy), (ox + sw, oy), (ox + sw, oy + sh), (ox, oy + sh)]
            .map(|(x, y)| self.mapping.forward((mirror(x), y)));
        let module_px = self
            .mapping
            .min_module(self.symbol_area(), true, !self.linear);
        let element_px =
            module_px * (1.0 - self.growth.abs()).max(0.0) / effects.downsample.max(1.0);
        Truth {
            format: code.symbol.format,
            text: code.symbol.text.clone(),
            corners,
            module_px,
            element_px,
            mirrored: self.mirrored,
            inverted: code.inverted,
            // Set from the final image in `Scene::render`.
            margin: 0.0,
            margin_p5: 0.0,
            errors: 0.0,
            contrast: 0.0,
        }
    }
}

/// Module centres of the undamaged symbol (see [`readability`]): every cell
/// of a matrix, dot or postal grid, every hexagon of `MaxiCode`, and every
/// module along five scan lines of a linear code.
fn module_probes(symbol: &Symbol, lookup: &Lookup, size: (f32, f32)) -> Vec<Probe> {
    let dark = |u, v| lookup.dark(u, v);
    let (w, h) = (size.0.ceil() as usize, size.1.ceil() as usize);
    match &symbol.kind {
        SymbolKind::Linear(_) => {
            let n = readability::LINES;
            let points = (0..n).flat_map(move |k| {
                let v = size.1 * f32::from(2 * k + 1) / f32::from(2 * n);
                (0..w).map(move |x| (x as f32 + 0.5, v, k))
            });
            readability::probes(points, dark, true)
        }
        SymbolKind::Hexagonal(m) => {
            let points = (0..m.height).flat_map(|row| {
                let shift = if row % 2 == 1 { 1.0 } else { 0.5 };
                let y = row as f32 * crate::symbol::HEX_ROW + crate::symbol::HEX_HEIGHT / 2.0;
                (0..m.width).map(move |col| (col as f32 + shift, y, 0))
            });
            readability::probes(points, dark, false)
        }
        _ => {
            let points =
                (0..h).flat_map(|y| (0..w).map(move |x| (x as f32 + 0.5, y as f32 + 0.5, 0)));
            readability::probes(points, dark, false)
        }
    }
}

/// Largest yaw or pitch in degrees.
const MAX_TILT: f32 = 85.0;

/// Scale the mapping to the requested module size and choose its centre.
fn place(
    mut mapping: Mapping,
    code: &Code,
    placed: &[(f32, f32, f32, f32)],
    scene: &Scene,
    rng: &mut Rng,
) -> Result<Mapping> {
    let linear = matches!(
        code.symbol.kind,
        SymbolKind::Linear(_) | SymbolKind::FourState(_)
    );
    // Thickness at scale 1 over the whole label is a good proxy for the symbol
    // area; refine on the symbol area after scaling.
    let qz = code.quiet_zone.unwrap_or(code.symbol.quiet_zone);
    let (w, h) = mapping.size;
    let area = (
        f32::from(qz.left).min(w),
        f32::from(qz.top).min(h),
        (w - f32::from(qz.left) - f32::from(qz.right)).max(1e-3),
        (h - f32::from(qz.top) - f32::from(qz.bottom)).max(1e-3),
    );
    // A mirrored symbol sits at the mirrored position; thickness is symmetric
    // enough under the smooth maps used here, but be exact.
    let area = if code.mirrored {
        (w - area.0 - area.2, area.1, area.2, area.3)
    } else {
        area
    };
    mapping.scale = 1.0;
    mapping.centre = (0.0, 0.0);
    let unit = mapping.min_module(area, true, !linear);
    mapping.scale = code.module_px / unit.max(1e-6);
    let (bx0, by0, bx1, by1) = bounds(&mapping.outline());
    if let Some(c) = code.center {
        // Centre the label's bounding box on the requested point.
        mapping.centre = (c.0 - f32::midpoint(bx0, bx1), c.1 - f32::midpoint(by0, by1));
        return Ok(mapping);
    }
    let (cw, ch) = (scene.width as f32, scene.height as f32);
    let (bw, bh) = (bx1 - bx0, by1 - by0);
    if bw > cw || bh > ch {
        return Err(Error::InvalidOption(format!(
            "{} code of {bw:.0}x{bh:.0} px does not fit the {cw}x{ch} canvas",
            code.symbol.format.name()
        )));
    }
    for _ in 0..400 {
        let (x, y) = (rng.range(0.0, cw - bw), rng.range(0.0, ch - bh));
        let rect = (x, y, x + bw, y + bh);
        if placed
            .iter()
            .all(|p| rect.2 <= p.0 || rect.0 >= p.2 || rect.3 <= p.1 || rect.1 >= p.3)
        {
            mapping.centre = (x - bx0, y - by0);
            return Ok(mapping);
        }
    }
    Err(Error::InvalidOption(format!(
        "no free place for the {} code of {bw:.0}x{bh:.0} px",
        code.symbol.format.name()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(n: usize) -> Symbol {
        let mut m = BitMatrix::new(n, n);
        m.modules.fill(true);
        Symbol::new(Format::QrCode, SymbolKind::Matrix(m), String::new())
    }

    #[test]
    fn same_seed_same_image() {
        let scene = Scene::new(200, 150)
            .seed(9)
            .background(Background::Clutter)
            .add(Code::new(block(10)).random(1.0))
            .effects(Effects::random(4, 1.0));
        let (a, b) = (scene.render().unwrap(), scene.render().unwrap());
        assert_eq!(a, b);
        assert_ne!(a.image, scene.clone().seed(10).render().unwrap().image);
    }

    #[test]
    fn corners_match_the_drawn_symbol() {
        let sample = Scene::new(300, 300)
            .add(
                Code::new(block(20))
                    .at(150.0, 150.0)
                    .module_px(5.0)
                    .rotate(30.0)
                    .tilt(20.0, -15.0)
                    .quiet_zone(2),
            )
            .render()
            .unwrap();
        let t = &sample.codes[0];
        // The centroid of the corners is dark; points well outside are white.
        let cx = t.corners.iter().map(|c| c.0).sum::<f32>() / 4.0;
        let cy = t.corners.iter().map(|c| c.1).sum::<f32>() / 4.0;
        let at = |x: f32, y: f32| sample.image.data[y as usize * 300 + x as usize];
        assert_eq!(at(cx, cy), 0);
        for &(x, y) in &t.corners {
            // A few pixels inside every corner is dark, a few outside light.
            let (ix, iy) = (x + (cx - x) * 0.1, y + (cy - y) * 0.1);
            let (ox, oy) = (x - (cx - x) * 0.1, y - (cy - y) * 0.1);
            assert!(at(ix, iy) < 30, "inside {x},{y}");
            assert!(at(ox, oy) > 225, "outside {x},{y}");
        }
        assert!((t.module_px - 5.0).abs() < 0.05, "{}", t.module_px);
    }

    #[test]
    fn random_codes_do_not_overlap() {
        let mut scene = Scene::new(400, 400).seed(3);
        for _ in 0..4 {
            scene = scene.add(Code::new(block(12)).module_px(3.0).random(0.5));
        }
        let sample = scene.render().unwrap();
        let boxes: Vec<_> = sample.codes.iter().map(|t| bounds(&t.corners)).collect();
        for (i, a) in boxes.iter().enumerate() {
            for b in &boxes[i + 1..] {
                assert!(a.2 <= b.0 || a.0 >= b.2 || a.3 <= b.1 || a.1 >= b.3);
            }
        }
    }

    #[test]
    fn margin_tracks_image_quality() {
        let qr =
            crate::encode(Format::QrCode, b"tapir margin", &crate::Options::default()).unwrap();
        let ean =
            crate::encode(Format::Ean13, b"400638133393", &crate::Options::default()).unwrap();
        let run = |sym: &Symbol, module: f32, rot: f32, blur: f32, damage: f32| {
            let s = Scene::new(400, 400)
                .add(
                    Code::new(sym.clone())
                        .at(200.0, 200.0)
                        .module_px(module)
                        .rotate(rot)
                        .damage(damage),
                )
                .effects(Effects {
                    blur,
                    ..Effects::default()
                })
                .render()
                .unwrap();
            s.codes[0].clone()
        };
        for sym in [&qr, &ean] {
            let clean = run(sym, 4.0, 0.0, 0.0, 0.0);
            assert!(clean.margin > 0.95, "{clean:?}");
            assert!(clean.errors == 0.0 && clean.contrast > 250.0, "{clean:?}");
            // Rotation at about one pixel per module puts centres on edges.
            let rotated = run(sym, 1.1, 17.0, 0.0, 0.0);
            assert!(rotated.margin < 0.6 * clean.margin, "{rotated:?}");
            // Blur wider than a module mixes neighbours past the threshold.
            let blurred = run(sym, 1.5, 0.0, 2.0, 0.0);
            assert!(blurred.margin < 0.0 && blurred.errors > 0.0, "{blurred:?}");
        }
        // Damage counts as errors but leaves the margin of intact modules.
        let damaged = run(&qr, 4.0, 0.0, 0.0, 0.05);
        assert!(damaged.errors > 0.02 && damaged.margin > 0.9, "{damaged:?}");
    }

    #[test]
    fn rejects_bad_geometry() {
        let render = |code: Code| Scene::new(200, 200).add(code).render();
        assert!(render(Code::new(block(10)).rotate(f32::NAN)).is_err());
        assert!(render(Code::new(block(10)).at(f32::INFINITY, 0.0)).is_err());
        let at = |tilt: f32, distance: f32| Code {
            distance,
            ..Code::new(block(10)).at(100.0, 100.0).tilt(tilt, 0.0)
        };
        assert!(render(at(85.0, 0.5)).is_ok());
        let steep = render(at(89.0, 2.5));
        assert!(matches!(steep, Err(Error::InvalidOption(m)) if m.contains("85")));
        // A wide label close to the camera reaches the camera plane.
        let mut bars = Code::new(block(1)).at(100.0, 100.0).tilt(84.0, 0.0);
        bars.symbol.kind = SymbolKind::Matrix(BitMatrix::new(60, 1));
        bars.distance = 0.5;
        let near = render(bars);
        assert!(matches!(near, Err(Error::InvalidOption(m)) if m.contains("steep")));
    }

    #[test]
    fn rejects_short_background_image() {
        let image = Image {
            width: 10,
            height: 10,
            channels: 1,
            data: vec![0; 50],
        };
        let r = Scene::new(50, 50)
            .background(Background::Image(image))
            .render();
        assert!(r.is_err());
    }

    #[test]
    fn random_codes_avoid_later_explicit_ones() {
        for seed in 0..20 {
            let sample = Scene::new(200, 200)
                .seed(seed)
                .add(Code::new(block(10)).module_px(3.0))
                .add(Code::new(block(10)).module_px(3.0).at(50.0, 50.0))
                .render()
                .unwrap();
            let (a, b) = (
                bounds(&sample.codes[0].corners),
                bounds(&sample.codes[1].corners),
            );
            assert!(
                a.2 <= b.0 || a.0 >= b.2 || a.3 <= b.1 || a.1 >= b.3,
                "seed {seed}"
            );
        }
    }

    #[test]
    fn contrast_fades_a_transparent_code() {
        let sample = Scene::new(100, 100)
            .add(
                Code::new(block(10))
                    .at(50.0, 50.0)
                    .transparent()
                    .contrast(0.5),
            )
            .render()
            .unwrap();
        let centre = sample.image.data[50 * 100 + 50];
        assert!((120..=135).contains(&centre), "{centre}");
    }

    #[test]
    fn too_big_is_an_error() {
        let r = Scene::new(50, 50)
            .add(Code::new(block(30)).module_px(4.0))
            .render();
        assert!(r.is_err());
    }
}
