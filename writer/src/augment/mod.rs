//! Synthetic training and test images: place one or more symbols on a canvas
//! with geometric and photometric distortions, and get exact ground truth
//! back for each.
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
//!     .add(Code::new(qr, 200.0, 150.0).module_size(4.0).rotate(20.0).tilt(15.0, -10.0))
//!     .add(Code::new(ean, 450.0, 360.0).module_size(2.0))
//!     .effects(effects)
//!     .render()
//!     .unwrap();
//! assert_eq!(sample.codes.len(), 2);
//! assert!(sample.codes[0].module_size > 3.9);
//! ```
//!
//! # Exact scenes
//!
//! A scene does exactly what its parameters say: where a code sits, how it is
//! tilted, how strong and where the glare is, which way the lighting gradient
//! runs, how the bottle is shaped. Every option has one range;
//! [`Scene::render`] rejects values outside it (and non-finite ones) instead
//! of clamping them, and no option means "pick something".
//!
//! Randomness is left only where a texture is made: noise and grain, warp
//! waves, crumple creases, damage marks, the shapes of occluders, clutter and
//! decoys. Each of these draws from its own stream, so turning one on or off
//! leaves the others as they were, and the same scene gives the same image
//! with the same build (pixels can differ slightly between platforms, whose
//! math libraries differ). The seeds are explicit:
//!
//! - The scene's [`seed`](Scene::seed) seeds the background, the decoys and the
//!   noise of the effects.
//! - Each code has its own [`seed`](Code::seed) for its warp, crumple, damage,
//!   occluders, grain, ragged edges and fading. Left unset, it is the scene
//!   seed combined with a stable key of the code (its format and text, and
//!   how many identical codes come before it), not its position in the scene:
//!   adding, removing or reordering other codes leaves its texture as it was.
//!
//! Random scenes are made by the [`RandomScene`] front end, which draws
//! explicit values (placement, tilt, damage, lighting, ...) from a seed and
//! hands them to this exact core; [`Effects::random`] does the same for the
//! effects.

// Pixel coordinates and counts convert between `usize` and `f32`; canvases
// stay far below 2^24 pixels per side, so the conversions are exact.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

mod background;
mod check;
mod decoy;
mod filters;
mod geometry;
mod marks;
mod paper;
pub mod random;
mod readability;
mod rng;

pub use background::Background;
pub use marks::{Damage, Occluder};
pub use random::{Draw, Loose, RandomScene};

use crate::hrt::{self, Run};
use crate::render::RenderOptions;
use crate::symbol::{BitMatrix, QuietZone, Symbol, SymbolKind};
use crate::{Error, Format, Image, Result};
use filters::Planes;
use geometry::{Mapping, Shape, bounds};
use marks::{Cover, Mark, cover_at, damage_at};
use paper::Paper;
use readability::Probe;
use rng::{Rng, mix};

/// One thing in front of a code: a sticker, tape, a finger or dirt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Occlusion {
    /// What it is.
    pub kind: Occluder,
    /// Where it sits, in shares of the symbol: (0, 0) its top-left corner,
    /// (1, 1) its bottom-right, each -5 to 5. Stickers, tape and dirt are
    /// centred there; a finger reaches in from the nearest label edge with
    /// its tip there.
    pub at: (f32, f32),
    /// Size as a factor on its usual size, 0.1-5 (1 = usual). Large ones
    /// reliably reach into the symbol.
    pub size: f32,
}

impl Occlusion {
    /// An occluder of `kind` at (`x`, `y`) shares of the symbol, `size` times
    /// its usual size.
    #[must_use]
    pub fn new(kind: Occluder, x: f32, y: f32, size: f32) -> Self {
        Self {
            kind,
            at: (x, y),
            size,
        }
    }
}

/// Glossy surface: a specular stripe that washes ink out towards white.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Specular {
    /// Strength, 0-1 (0 = matte).
    pub strength: f32,
    /// Where the stripe sits across the label, -1 to 1: -1 the left edge, 0
    /// the middle, 1 the right edge. On a flat label this is the share of
    /// the half width from the middle, so the stripe is a straight band at
    /// `x = width / 2 * (1 + position)`; on a curved label it is the share
    /// of the surface angle of the half width (the [`Code::curve`] angle),
    /// that is the stripe along the bottle where that fraction of the way
    /// round the label. Tilt yaw turns a curved label and moves the stripe
    /// with it.
    pub position: f32,
    /// Half width of the stripe where it has fallen to 1/e of its strength,
    /// 0.01-2, in the same units as `position`.
    pub width: f32,
}

impl Default for Specular {
    /// Off; a stripe in the middle, 0.3 half widths wide, once the strength
    /// is set.
    fn default() -> Self {
        Self {
            strength: 0.0,
            position: 0.0,
            width: 0.3,
        }
    }
}

/// The bottle around a curved label: a body of the label's radius, a
/// shoulder narrowing to the neck, and a cap. Lengths are shares of the
/// cylinder radius (the label's half width over the curve angle).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bottle {
    /// Body color (RGB).
    pub color: [u8; 3],
    /// Cap color (RGB). Default off-white.
    pub cap: [u8; 3],
    /// How far the body reaches above the label's top edge, 0-3. Default 0.4.
    pub top: f32,
    /// How far the body reaches below the label's bottom edge, 0-5. Default
    /// 1.05.
    pub bottom: f32,
    /// Length of the shoulder from the body to the neck, 0.05-3. Default 0.7.
    pub shoulder: f32,
    /// Neck radius as a share of the body's, 0.1-0.95. Default 0.375.
    pub neck: f32,
    /// Length of the neck, 0-3. Default 0.6.
    pub neck_length: f32,
    /// Length of the cap, 0.05-2. Default 0.35.
    pub cap_length: f32,
}

impl Bottle {
    /// A bottle of this body color (RGB) with an off-white cap and the
    /// default proportions.
    #[must_use]
    pub fn new(color: [u8; 3]) -> Self {
        Self {
            color,
            cap: [235, 235, 230],
            top: 0.4,
            bottom: 1.05,
            shoulder: 0.7,
            neck: 0.375,
            neck_length: 0.6,
            cap_length: 0.35,
        }
    }
}

/// One code to place on a [`Scene`]. Every distortion defaults to none; the
/// builder methods set them. Ranges are inclusive; [`Scene::render`] rejects
/// values outside them.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
#[allow(clippy::struct_excessive_bools)] // independent switches of one print
pub struct Code {
    /// The symbol to draw.
    pub symbol: Symbol,
    /// Centre of the code's label (quiet zone included) on the canvas in
    /// pixels (its bounding box after all distortions is centred there). It
    /// may lie off the canvas. Printed text and longer guard bars widen the
    /// label, which moves the bars.
    pub at: (f32, f32),
    /// Seed of this code's textures (warp, crumple, damage, occluders, grain,
    /// ragged edges, fading). `None` derives it from the scene seed and a
    /// stable key of the code: its format, its text and how many identical
    /// codes come before it. It does not depend on the code's position in the
    /// scene, so other codes can come and go.
    pub seed: Option<u64>,
    /// Smallest module size in pixels after all geometric distortions (the
    /// narrowest bar of a linear code, or the thinnest cell side): above 0,
    /// at most 1000. Default 3.
    pub module_size: f32,
    /// In-plane rotation in degrees, clockwise (any finite angle).
    pub rotate: f32,
    /// Perspective tilt in degrees: (yaw about the vertical axis, pitch about
    /// the horizontal axis), each -85 to 85. On a curved label, yaw turns the
    /// bottle about its own axis, so the label moves around it and its far
    /// side turns away. Default (0, 0).
    pub tilt: (f32, f32),
    /// Camera distance in label diagonals, 0.5-100; smaller is a stronger
    /// perspective. Default 2.5.
    pub distance: f32,
    /// Cylinder curvature, 0-80: the angle in degrees the label's half width
    /// wraps around a vertical cylinder, like a label on a bottle (0 = flat).
    /// The middle stays as it is; towards the sides columns narrow, the top
    /// and bottom edges curve and the surface gets darker (see
    /// [`side_shade`](Self::side_shade)).
    pub curve: f32,
    /// Smooth paper warp amplitude in modules, 0-10: how far the print moves
    /// at most. The waves get longer where needed to keep the warp smooth.
    pub warp: f32,
    /// Crumpled paper, 0-5: height scale of sharp folds in modules (typically
    /// 0.5-3). The print bends at the creases and the facets catch the light
    /// differently.
    pub crumple: f32,
    /// Mirror the code left to right.
    pub mirror: bool,
    /// Swap dark and light: the label (or, without a label, the area of the
    /// label) is inked and the symbol's dark modules are left out.
    pub invert: bool,
    /// Ink color (RGBA). An alpha below 255 prints the ink translucent: the
    /// label or the scene shows through it.
    pub foreground: [u8; 4],
    /// Label color (RGBA) behind the symbol and its quiet zone; `None` prints
    /// directly on the scene background. An alpha below 255 gives a
    /// translucent label.
    pub background: Option<[u8; 4]>,
    /// Contrast between ink and label, 0-1 (1 = the colors as given, the
    /// default); the ink's opacity without a label.
    pub contrast: f32,
    /// Print gain (positive) or loss (negative) in modules, -1 to 1: inked
    /// areas grow by this much in total, unprinted ones shrink by it.
    pub print_growth: f32,
    /// Print the symbol's line of text, as
    /// [`RenderOptions::human_readable`]. It is part of the print: every
    /// distortion, damage and occluder reaches it, and the label grows to hold
    /// it.
    pub human_readable: bool,
    /// Extended guard bars, as [`RenderOptions::guard_bars`] (`None` keeps the
    /// symbol's own choice).
    pub guard_bars: Option<bool>,
    /// Asterisks around a Code 39 line, as [`RenderOptions::asterisks`].
    pub asterisks: bool,
    /// Quiet zone in modules; `None` keeps the symbol's recommended one. Use
    /// smaller values to truncate it. Printed text and extended guard bars
    /// widen it where they need the room.
    pub quiet_zone: Option<QuietZone>,
    /// Bar height in modules for linear codes, at least 1; `None` keeps the
    /// default.
    pub bar_height: Option<u16>,
    /// Share (0-1) of the symbol area hit by print damage of kind
    /// [`damage_kind`](Self::damage_kind); for [`Damage::Cells`] the share of
    /// module cells flipped. Default 0.
    pub damage: f32,
    /// What the damage looks like.
    pub damage_kind: Damage,
    /// Shares of the kinds in a [`Damage::Mixed`] print, as weights 0-1000
    /// (they need not add up to anything): scratches, scuffs, voids, blots,
    /// dropout, tears. At least one of the first five must be above 0. A tear
    /// is large: it is only drawn when [`damage`](Self::damage) is at least
    /// 0.08, and at most one per code. Default `[3, 2, 2.6, 1.4, 0.7, 0.3]`.
    pub damage_mix: [f32; 6],
    /// The things in front of the code, at most 20, drawn in this order.
    pub occluders: Vec<Occlusion>,
    /// Halftone screen period in modules, 0-10 (0 = solid ink). Prints the
    /// label and ink colors as a dot screen that follows the label: black on
    /// a screen at the fourth angle of [`halftone_angles`](Self::halftone_angles),
    /// and in color the rest on one more screen per channel. Even solid ink
    /// keeps small unprinted gaps between the dots. Periods near a pixel cause
    /// moiré.
    pub halftone: f32,
    /// Screen angles in degrees (any finite angle) of the red, green and blue
    /// channels' screens and of black, in that order. Default
    /// `[15, 75, 0, 45]`, the classic angles of cyan, magenta, yellow and
    /// black; gray images print black only.
    pub halftone_angles: [f32; 4],
    /// Show the code on a display with this pixel pitch in modules, 0-10 (0 =
    /// printed): a dark grid between the pixels and, in color, red, green
    /// and blue subpixel stripes. Pitches near the camera's pixel size cause
    /// moiré.
    pub screen: f32,
    /// Glossy surface: a specular stripe along the label (along the bottle on
    /// a curved label) that washes ink out towards white. Default matte.
    pub specular: Specular,
    /// Darkening of a curved label where it turns away from the camera, 0-1:
    /// the share of light lost at 90 degrees, so the sides of a bottle are
    /// darker (0 = lit evenly). Only a curved label has sides. Default 0.3.
    pub side_shade: f32,
    /// Paper grain, 0-1: fine mottling and fibres of the label, which darken
    /// paper and ink unevenly. Needs a label.
    pub grain: f32,
    /// Ragged ink edges, 0-1: ink bleeds and breaks along the paper's
    /// fibres, moving edges by up to about 0.4 modules.
    pub rough_edges: f32,
    /// Faded, uneven ink, 0-1: ink density drops in soft patches and mottles,
    /// as from a worn ribbon or an old print.
    pub fade: f32,
    /// The bottle of a curved label: the cylinder is drawn around the label
    /// and above and below it, lit like the label. Needs
    /// [`curve`](Self::curve) of at least 1.
    pub bottle: Option<Bottle>,
    /// Samples per pixel side for anti-aliasing, 1-8: every pixel of the
    /// code is sampled on a grid of this many by this many points. Default
    /// 3 (9 samples); use more for halftone, display screens and sub-pixel
    /// modules.
    pub samples: u8,
}

impl Code {
    /// Upright code centred at (`x`, `y`) pixels with 3-pixel modules.
    #[must_use]
    pub fn new(symbol: Symbol, x: f32, y: f32) -> Self {
        Self {
            symbol,
            at: (x, y),
            seed: None,
            module_size: 3.0,
            rotate: 0.0,
            tilt: (0.0, 0.0),
            distance: 2.5,
            curve: 0.0,
            warp: 0.0,
            crumple: 0.0,
            mirror: false,
            invert: false,
            foreground: [0, 0, 0, 255],
            background: Some([255, 255, 255, 255]),
            contrast: 1.0,
            print_growth: 0.0,
            human_readable: false,
            guard_bars: None,
            asterisks: false,
            quiet_zone: None,
            bar_height: None,
            damage: 0.0,
            damage_kind: Damage::default(),
            damage_mix: marks::DAMAGE_MIX,
            occluders: Vec::new(),
            halftone: 0.0,
            halftone_angles: [15.0, 75.0, 0.0, 45.0],
            screen: 0.0,
            specular: Specular::default(),
            side_shade: 0.3,
            grain: 0.0,
            rough_edges: 0.0,
            fade: 0.0,
            bottle: None,
            samples: 3,
        }
    }

    /// Centre the code at (`x`, `y`) pixels.
    #[must_use]
    pub fn at(mut self, x: f32, y: f32) -> Self {
        self.at = (x, y);
        self
    }

    /// Seed of the code's textures.
    #[must_use]
    pub fn seed(mut self, seed: u64) -> Self {
        self.seed = Some(seed);
        self
    }

    /// Smallest module size in pixels after distortion.
    #[must_use]
    pub fn module_size(mut self, px: f32) -> Self {
        self.module_size = px;
        self
    }

    /// Rotate clockwise by `degrees`.
    #[must_use]
    pub fn rotate(mut self, degrees: f32) -> Self {
        self.rotate = degrees;
        self
    }

    /// Perspective tilt in degrees (yaw, pitch).
    #[must_use]
    pub fn tilt(mut self, yaw: f32, pitch: f32) -> Self {
        self.tilt = (yaw, pitch);
        self
    }

    /// Camera distance in label diagonals (default 2.5; smaller is a
    /// stronger perspective).
    #[must_use]
    pub fn distance(mut self, diagonals: f32) -> Self {
        self.distance = diagonals;
        self
    }

    /// Wrap around a cylinder (degrees covered by the half width).
    #[must_use]
    pub fn curve(mut self, degrees: f32) -> Self {
        self.curve = degrees;
        self
    }

    /// Paper warp amplitude in modules.
    #[must_use]
    pub fn warp(mut self, modules: f32) -> Self {
        self.warp = modules;
        self
    }

    /// Crumpled paper with folds of about this height scale in modules.
    #[must_use]
    pub fn crumple(mut self, modules: f32) -> Self {
        self.crumple = modules;
        self
    }

    /// Mirror left to right.
    #[must_use]
    pub fn mirror(mut self) -> Self {
        self.mirror = true;
        self
    }

    /// Light modules on a dark background.
    #[must_use]
    pub fn invert(mut self) -> Self {
        self.invert = true;
        self
    }

    /// Ink and label colors (RGBA).
    #[must_use]
    pub fn colors(mut self, foreground: [u8; 4], background: [u8; 4]) -> Self {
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

    /// Print the symbol's line of text, with extended guard bars on retail
    /// codes.
    #[must_use]
    pub fn human_readable(mut self) -> Self {
        self.human_readable = true;
        self
    }

    /// Extended guard bars on or off, whether or not text is printed.
    #[must_use]
    pub fn guard_bars(mut self, extended: bool) -> Self {
        self.guard_bars = Some(extended);
        self
    }

    /// Asterisks around a Code 39 line.
    #[must_use]
    pub fn asterisks(mut self) -> Self {
        self.asterisks = true;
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

    /// Damage this share (0-1) of the symbol area.
    #[must_use]
    pub fn damage(mut self, share: f32) -> Self {
        self.damage = share;
        self
    }

    /// What the damage looks like.
    #[must_use]
    pub fn damage_kind(mut self, kind: Damage) -> Self {
        self.damage_kind = kind;
        self
    }

    /// Shares of the kinds in a mixed print (see [`Code::damage_mix`]).
    #[must_use]
    pub fn damage_mix(mut self, weights: [f32; 6]) -> Self {
        self.damage_mix = weights;
        self
    }

    /// Put an occluder in front of the code (drawn over the earlier ones).
    #[must_use]
    pub fn occlude(mut self, occlusion: Occlusion) -> Self {
        self.occluders.push(occlusion);
        self
    }

    /// Halftone screen with this period in modules.
    #[must_use]
    pub fn halftone(mut self, period_modules: f32) -> Self {
        self.halftone = period_modules;
        self
    }

    /// Halftone screen angles in degrees (see [`Code::halftone_angles`]).
    #[must_use]
    pub fn halftone_angles(mut self, degrees: [f32; 4]) -> Self {
        self.halftone_angles = degrees;
        self
    }

    /// Show on a display with this pixel pitch in modules.
    #[must_use]
    pub fn screen(mut self, pitch_modules: f32) -> Self {
        self.screen = pitch_modules;
        self
    }

    /// Glossy surface with a specular stripe (see [`Specular`]).
    #[must_use]
    pub fn specular(mut self, strength: f32, position: f32, width: f32) -> Self {
        self.specular = Specular {
            strength,
            position,
            width,
        };
        self
    }

    /// Darkening of a curved label's sides, 0-1.
    #[must_use]
    pub fn side_shade(mut self, share: f32) -> Self {
        self.side_shade = share;
        self
    }

    /// Paper grain of this strength (0-1).
    #[must_use]
    pub fn grain(mut self, strength: f32) -> Self {
        self.grain = strength;
        self
    }

    /// Ragged ink edges of this strength (0-1).
    #[must_use]
    pub fn rough_edges(mut self, strength: f32) -> Self {
        self.rough_edges = strength;
        self
    }

    /// Faded, uneven ink of this strength (0-1).
    #[must_use]
    pub fn fade(mut self, strength: f32) -> Self {
        self.fade = strength;
        self
    }

    /// Draw a bottle of this body color (RGB) around a curved label, with the
    /// default cap and proportions.
    #[must_use]
    pub fn bottle(mut self, color: [u8; 3]) -> Self {
        self.bottle = Some(Bottle::new(color));
        self
    }

    /// Samples per pixel side, 1-8.
    #[must_use]
    pub fn samples(mut self, per_side: u8) -> Self {
        self.samples = per_side;
        self
    }
}

/// A bright spot of glare.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glare {
    /// Strength, 0-1: the share by which the spot's centre is blended to
    /// white (0 = no glare).
    pub strength: f32,
    /// Centre across the canvas as a share of its width, 0-1 (0 the left
    /// edge, 1 the right edge).
    pub x: f32,
    /// Centre down the canvas as a share of its height, 0-1 (0 the top edge,
    /// 1 the bottom edge).
    pub y: f32,
    /// Radius of the spot, 0.01-1: the sigma of its Gaussian profile as a
    /// share of the canvas's shorter side. One spot is drawn.
    pub radius: f32,
}

impl Default for Glare {
    /// No glare; once the strength is set, a spot in the middle of radius
    /// 0.15.
    fn default() -> Self {
        Self {
            strength: 0.0,
            x: 0.5,
            y: 0.5,
            radius: 0.15,
        }
    }
}

/// Whole-image effects, applied in this order after the codes are drawn:
/// illumination, chromatic aberration, defocus, Gaussian blur, motion blur,
/// down-and-up sampling, noise, impulse noise, white balance, gamma,
/// JPEG-like compression. Every field defaults to off; start from
/// [`Effects::default`] and set the ones you need. Ranges are inclusive;
/// [`Scene::render`] rejects values outside them.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Effects {
    /// Linear illumination gradient strength, 0-1: the light changes by this
    /// share of its level across half the canvas diagonal, brighter on one
    /// side and darker on the other by as much, so the mean brightness stays
    /// where it was.
    pub gradient: f32,
    /// Direction in degrees (any finite angle) in which the gradient gets
    /// brighter: 0 towards the right, 90 towards the bottom of the canvas.
    pub gradient_angle: f32,
    /// Vignette strength, 0-1 (darkening at the corners).
    pub vignette: f32,
    /// Soft shadow edge darkness, 0-1.
    pub shadow: f32,
    /// Direction in degrees (any finite angle) in which the shadow lies: the
    /// side of the edge towards this direction is dark (0 the right side, 90
    /// the bottom).
    pub shadow_angle: f32,
    /// Position of the shadow's edge from the canvas centre along
    /// [`shadow_angle`](Self::shadow_angle), -0.5 to 0.5, as a share of the
    /// canvas's shorter side (0 = through the centre).
    pub shadow_offset: f32,
    /// Width of the shadow's edge, 0.001-1, as a share of the canvas's shorter
    /// side: the shadow fades in over twice this distance. Default 0.08.
    pub shadow_softness: f32,
    /// Specular glare spot.
    pub glare: Glare,
    /// Defocus disk radius in pixels, 0-50.
    pub defocus: f32,
    /// Gaussian blur sigma in pixels, 0-50.
    pub blur: f32,
    /// Motion blur length in pixels, 0-200.
    pub motion_blur: f32,
    /// Motion blur direction in degrees (any finite angle).
    pub motion_angle: f32,
    /// Downsample by this factor, then upscale back: 1-16, or 0 (1 = off).
    pub downsample: f32,
    /// Gaussian noise sigma (0-255 scale), 0-255.
    pub noise: f32,
    /// Signal-dependent (Poisson-like) noise, 0-100: variance =
    /// `shot_noise` × value.
    pub shot_noise: f32,
    /// Share (0-1) of pixels hit by impulse noise (hot, stuck and dead sensor
    /// pixels): each moves one channel part or all of the way to black or
    /// white, smeared a little into its neighbours.
    pub salt_pepper: f32,
    /// Gamma curve exponent: 0.1-10, or 0 (1 = off).
    pub gamma: f32,
    /// JPEG-like block quantisation quality, 1-100, or 0 (off); color images
    /// also lose chroma resolution (4:2:0).
    pub jpeg_quality: u8,
    /// Lateral chromatic aberration, 0-50: red and blue shift by this many
    /// pixels against green in the image corners (color scenes only).
    pub chromatic: f32,
    /// White balance warmth, -1 to 1: red gains and blue loses `0.3 × warmth`
    /// of its level (negative: a cool cast). Color scenes only.
    pub warmth: f32,
    /// White balance tint, -1 to 1: green gains `0.1 × tint` of its level
    /// (negative: magenta). Color scenes only.
    pub tint: f32,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            gradient: 0.0,
            gradient_angle: 0.0,
            vignette: 0.0,
            shadow: 0.0,
            shadow_angle: 0.0,
            shadow_offset: 0.0,
            shadow_softness: 0.08,
            glare: Glare::default(),
            defocus: 0.0,
            blur: 0.0,
            motion_blur: 0.0,
            motion_angle: 0.0,
            downsample: 0.0,
            noise: 0.0,
            shot_noise: 0.0,
            salt_pepper: 0.0,
            gamma: 0.0,
            jpeg_quality: 0,
            chromatic: 0.0,
            warmth: 0.0,
            tint: 0.0,
        }
    }
}

/// Ground truth for one placed code.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Truth {
    /// Format.
    pub format: Format,
    /// The symbol's text: what a reader reports.
    pub text: String,
    /// The line printed with the symbol, [`Symbol::printed`] as drawn; empty
    /// without [`Code::human_readable`].
    pub printed: String,
    /// Corners of the symbol (quiet zone excluded) in output pixels, in the
    /// symbol's own order: top-left, top-right, bottom-right, bottom-left.
    /// Mirrored codes therefore list them counter-clockwise. They can lie
    /// off the canvas. The symbol is the bars or modules at their nominal
    /// size: printed text and the longer part of extended guard bars lie
    /// outside, so the corners are the same corners of the bars with or
    /// without them.
    pub corners: [(f32, f32); 4],
    /// The symbol's edge as a closed polygon of 64 points in output pixels,
    /// 16 per edge, following curved, warped and crumpled labels: it starts at
    /// the top-left corner and passes the other corners, in the order of
    /// [`corners`](Self::corners), at indices 16, 32 and 48. Points on the
    /// hidden side of a bottle are projected too (see
    /// [`visible`](Self::visible)).
    pub outline: Vec<(f32, f32)>,
    /// Share (0-1) of the symbol area hidden behind occluders: where they are
    /// at least half opaque, so shadows do not count and translucent tape only
    /// where it is that dense (wrinkles, edges, strong sheen). Unlike
    /// [`errors`](Self::errors) it does not depend on the scan line.
    pub covered: f32,
    /// Smallest module size in pixels after the geometric distortions (over
    /// the part that faces the camera).
    pub module_size: f32,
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
    /// is on the wrong side. Damaged and occluded modules are left out; an
    /// intact module off the canvas or turned away counts as -1. Linear
    /// codes report their best of five scan lines.
    pub margin: f32,
    /// 5th percentile of the same margins: robust to a few bad pixels.
    pub margin_p5: f32,
    /// Share of module centres (0-1) on the wrong side of the threshold or
    /// not visible, damaged and occluded modules included: what error
    /// correction has to absorb. Linear codes: of the best scan line.
    pub errors: f32,
    /// Mean light minus mean dark centre level, in 8-bit levels (absolute).
    pub contrast: f32,
    /// Share of module centres (0-1) on the canvas and facing the camera.
    /// Below 1 the code is cut off by the canvas edge or turned away on a
    /// bottle. Linear codes: of the best scan line.
    pub visible: f32,
}

/// A rendered scene: the image plus one [`Truth`] per code, in the order the
/// codes were added.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Sample {
    /// Gray (1 channel) or RGBA (4 channels) image; RGBA with straight alpha
    /// on a [`Background::Transparent`] scene. Readers ignore alpha: use
    /// [`Image::flatten`] to see such an image over a background color.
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
    /// Output channels: 1 (gray) or 4 (RGBA, as the [`Image`] of
    /// [`render`](crate::render)). A [`Background::Transparent`] needs 4.
    pub channels: usize,
    /// Background.
    pub background: Background,
    /// Codes, drawn in order (later ones on top).
    pub codes: Vec<Code>,
    /// Whole-image effects.
    pub effects: Effects,
    /// Number of barcode-like patches that are not codes (bars with guards,
    /// zebra stripes, grids with broken finders, text lines and more),
    /// placed away from the codes. Up to this many: a patch that finds no
    /// free room is left out, and [`Sample::decoys`] lists the placed ones.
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
            channels: 1,
            background: Background::default(),
            codes: Vec::new(),
            effects: Effects::default(),
            decoys: 0,
        }
    }

    /// Add up to `count` barcode-like patches that are not codes, as room
    /// allows.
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

    /// Output channels: 1 (gray) or 4 (RGBA).
    #[must_use]
    pub fn channels(mut self, channels: usize) -> Self {
        self.channels = channels;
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
    /// data does not match its size, an option outside its range, `bottle`
    /// without `curve`, `grain` without a label, a tilt too steep for the
    /// camera distance, or a randomly placed code that does not fit next to
    /// the others.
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
        if !matches!(self.channels, 1 | 4) {
            return Err(Error::InvalidOption(format!(
                "`channels` must be 1 or 4, got {}",
                self.channels
            )));
        }
        if self.channels == 1 && !self.background.is_opaque() {
            return Err(Error::InvalidOption(
                "a transparent background, or a color with alpha below 255, needs `channels` 4"
                    .into(),
            ));
        }
        check::background(&self.background)?;
        check::effects(&self.effects)?;
        for code in &self.codes {
            check::code(code)?;
        }
        let root = Rng::new(mix(self.seed));
        let channels = if self.channels == 4 { 3 } else { 1 };
        let mut img = Planes::new(self.width, self.height, channels);
        background::fill(&mut img, &self.background, &mut root.fork(1));
        let seeds = code_seeds(self.seed, &self.codes);
        let prepared = self
            .codes
            .iter()
            .zip(&seeds)
            .map(|(code, &seed)| Prepared::new(code, &Rng::new(mix(seed)), channels))
            .collect::<Result<Vec<_>>>()?;
        let placed: Vec<_> = prepared
            .iter()
            .map(|p| bounds(&p.mapping.outline()))
            .collect();
        let mut truths = Vec::with_capacity(self.codes.len());
        let mut probes = Vec::with_capacity(self.codes.len());
        for (code, mut prepared) in self.codes.iter().zip(prepared) {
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
        filters::illuminate(&mut img, e);
        filters::chromatic(&mut img, e.chromatic);
        filters::defocus(&mut img, e.defocus);
        filters::gaussian(&mut img, e.blur);
        filters::motion(&mut img, e.motion_blur, e.motion_angle.to_radians());
        filters::resample(&mut img, e.downsample);
        // Noise, color and compression work on straight color.
        img.unpremultiply();
        filters::noise(&mut img, e.noise, e.shot_noise, &mut root.fork(4));
        filters::salt_pepper(&mut img, e.salt_pepper, &mut root.fork(5));
        filters::white_balance(&mut img, e.warmth, e.tint);
        if e.gamma > 0.0 {
            filters::gamma(&mut img, e.gamma);
        }
        filters::jpeg(&mut img, e.jpeg_quality);
        let image = to_image(&img);
        for (t, p) in truths.iter_mut().zip(&probes) {
            let s = readability::score(p, &image);
            (t.margin, t.margin_p5, t.errors, t.contrast, t.visible) =
                (s.margin, s.margin_p5, s.errors, s.contrast, s.visible);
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
    let ch = img.planes.len();
    let channels = if ch == 1 && img.alpha.is_none() { 1 } else { 4 };
    let data = if channels == 1 {
        img.planes[0].iter().map(|&v| q(v)).collect()
    } else {
        let mut out = Vec::with_capacity(n * 4);
        for i in 0..n {
            let a = img.alpha.as_ref().map_or(255, |a| q(a[i]));
            // Rounding can leave an invisible pixel with any color.
            out.extend(std::array::from_fn::<u8, 3, _>(|k| {
                if a == 0 {
                    255
                } else {
                    q(img.planes[k.min(ch - 1)][i])
                }
            }));
            out.push(a);
        }
        out
    };
    Image {
        width: img.width,
        height: img.height,
        channels,
        data,
    }
}

/// Seed of each code's textures: its own, or the scene seed combined with a
/// key of the code that does not depend on its position (format, text, and
/// how many identical codes come before it).
pub(crate) fn code_seeds(scene_seed: u64, codes: &[Code]) -> Vec<u64> {
    let mut seen: Vec<(u64, u64)> = Vec::new();
    codes
        .iter()
        .map(|code| {
            let mut key = 0x5EED;
            let name = code.symbol.format.name().bytes();
            for b in name.chain([0]).chain(code.symbol.text.bytes()) {
                key = mix(key ^ u64::from(b));
            }
            let n = if let Some((_, n)) = seen.iter_mut().find(|(k, _)| *k == key) {
                *n += 1;
                *n
            } else {
                seen.push((key, 0));
                0
            };
            code.seed
                .unwrap_or_else(|| mix(scene_seed ^ mix(key ^ n.wrapping_mul(0x9E37_79B9))))
        })
        .collect()
}

/// Random streams of one code, forked from the code's own generator.
mod stream {
    pub const DAMAGE: u64 = 20;
    pub const WARP: u64 = 21;
    pub const CRUMPLE: u64 = 22;
    pub const OCCLUDERS: u64 = 23;
    pub const GRAIN: u64 = 26;
    pub const ROUGH: u64 = 27;
    pub const FADE: u64 = 28;
}

/// The bottle around a curved label: a body of the label's radius from row
/// `body.0` to `body.1` (label modules), a shoulder narrowing to the neck, and
/// a cap.
#[derive(Clone, Copy, Debug)]
struct BottleShape {
    color: [f32; 3],
    cap: [f32; 3],
    /// Body radius in modules.
    radius: f32,
    body: (f32, f32),
    shoulder: f32,
    /// Neck radius as a share of the body's.
    neck: f32,
    neck_len: f32,
    cap_len: f32,
}

impl BottleShape {
    fn new(spec: &Bottle, radius: f32, height: f32, channels: usize) -> Self {
        Self {
            color: background::color(spec.color, channels),
            cap: background::color(spec.cap, channels),
            radius,
            body: (-radius * spec.top, height + radius * spec.bottom),
            shoulder: radius * spec.shoulder,
            neck: spec.neck,
            neck_len: radius * spec.neck_length,
            cap_len: radius * spec.cap_length,
        }
    }

    /// Top and bottom rows of the bottle.
    fn rows(&self) -> (f32, f32) {
        (
            self.body.0 - self.shoulder - self.neck_len - self.cap_len,
            self.body.1,
        )
    }

    /// Radius share (0-1) at label row `y` and whether it is the cap, or
    /// `None` past the bottle.
    fn profile(&self, y: f32) -> Option<(f32, bool)> {
        let (top, bottom) = self.rows();
        let bevel = 0.1 * self.radius;
        let neck_top = self.body.0 - self.shoulder - self.neck_len;
        Some(if y < top || y > bottom {
            return None;
        } else if y > bottom - bevel {
            // A rounded base.
            let t = (y - bottom + bevel) / bevel;
            (1.0 - 0.1 * (1.0 - (1.0 - t * t).max(0.0).sqrt()), false)
        } else if y >= self.body.0 {
            (1.0, false)
        } else if y >= self.body.0 - self.shoulder {
            let s = (self.body.0 - y) / self.shoulder;
            let ease = 0.5 + 0.5 * (std::f32::consts::PI * s).cos();
            (self.neck + (1.0 - self.neck) * ease, false)
        } else if y >= neck_top {
            (self.neck, false)
        } else {
            (self.neck * 1.15, true)
        })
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
    /// The bars or modules.
    lookup: Lookup,
    /// The printed text, in symbol coordinates.
    text: Vec<Run>,
    /// The line it spells.
    line: String,
    /// Quiet zone (left, top) in modules, widened for text and longer bars:
    /// the symbol's offset in the label.
    offset: (f32, f32),
    /// Symbol size in modules.
    symbol_size: (f32, f32),
    mirrored: bool,
    inverted: bool,
    growth: f32,
    /// Ink color, contrast applied on a label.
    ink: [f32; 3],
    /// Opacity of full ink over what is under it: the alpha of the ink color,
    /// times the contrast without a label.
    ink_alpha: f32,
    label: Option<[f32; 3]>,
    /// Opacity of the label color.
    label_alpha: f32,
    marks: Vec<Mark>,
    covers: Vec<Cover>,
    /// Share of the symbol area behind occluders.
    covered: f32,
    /// Grain, ragged edges and fading of the print.
    paper: Paper,
    /// Halftone period in modules and screen directions (cos, sin): one per
    /// color channel, then black.
    halftone: (f32, [(f32, f32); 4]),
    /// Display pixel pitch in modules.
    screen: f32,
    channels: usize,
    samples: usize,
    /// Only the x direction carries data (linear and postal codes).
    linear: bool,
    /// Module centres for the readability margin.
    probes: Vec<Probe>,
    /// Specular stripe strength, centre and width (surface angles, radians).
    shine: (f32, f32, f32),
    /// Darkening of a curved label's sides.
    side_shade: f32,
    /// The bottle, on a curved label only.
    bottle: Option<BottleShape>,
}

impl Prepared {
    #[allow(clippy::too_many_lines)] // resolves every per-code option in one pass
    fn new(code: &Code, base: &Rng, channels: usize) -> Result<Self> {
        let Layout {
            art,
            offset,
            symbol_size,
            size,
        } = layout(code);
        let symbol = &code.symbol;
        let mut lookup = match art.bars {
            Some(m) => Lookup::Grid(m),
            None => Lookup::Shape(symbol.clone()),
        };
        let mut probes = module_probes(symbol, &lookup, symbol_size, art.full_from);
        let symbol_x = if code.mirror {
            size.0 - offset.0 - symbol_size.0
        } else {
            offset.0
        };
        let area = (symbol_x, offset.1, symbol_size.0, symbol_size.1);
        let mut marks = Vec::new();
        if code.damage > 0.0 {
            let mut rng = base.fork(stream::DAMAGE);
            if code.damage_kind == Damage::Cells {
                let seed = rng.next_u64();
                let m = match &mut lookup {
                    Lookup::Grid(m) => m,
                    Lookup::Shape(sym) => match &mut sym.kind {
                        SymbolKind::Hexagonal(m) | SymbolKind::Matrix(m) | SymbolKind::Dots(m) => m,
                        _ => unreachable!("grid() covers every other kind"),
                    },
                };
                let threshold = (f64::from(code.damage) * 16_777_216.0) as u64;
                // Only the symbol proper, not the ends of longer guard bars.
                let cells = m.width * m.height.min(symbol_size.1.ceil() as usize);
                for (i, cell) in m.modules.iter_mut().take(cells).enumerate() {
                    if mix(seed ^ i as u64) >> 40 < threshold {
                        *cell = !*cell;
                    }
                }
            } else {
                marks = marks::damage(
                    code.damage_kind,
                    &code.damage_mix,
                    code.damage,
                    area,
                    size,
                    &mut rng,
                );
            }
        }
        let mut mapping = flat_mapping(
            code,
            size,
            code.tilt,
            code.curve,
            (code.warp, code.crumple),
            &mut base.fork(stream::WARP),
            &mut base.fork(stream::CRUMPLE),
        );
        mapping.set_rotation(code.rotate.to_radians());
        // Past a tenfold magnification the near edge heads for the camera
        // plane and the projected label stretches without bound.
        if mapping.min_depth() < 0.1 {
            return Err(Error::InvalidOption(
                "tilt is too steep for the camera distance".into(),
            ));
        }
        fit(&mut mapping, code, area)?;
        let span = if mapping.curved() {
            code.curve.to_radians()
        } else {
            0.5
        };
        let Specular {
            strength,
            position,
            width,
        } = code.specular;
        let shine = (strength, position * span, width * span);

        let label = code
            .background
            .map(|c| background::color(background::rgb(c), channels));
        let label_alpha = code.background.map_or(1.0, |c| f32::from(c[3]) / 255.0);
        let ink_scale = f32::from(code.foreground[3]) / 255.0;
        let mut ink = background::color(background::rgb(code.foreground), channels);
        if let Some(l) = label {
            for k in 0..3 {
                ink[k] = l[k] + (ink[k] - l[k]) * code.contrast;
            }
        }
        let ink_alpha = if label.is_some() {
            ink_scale
        } else {
            code.contrast * ink_scale
        };
        // The symbol's own (u, v) in modules to label coordinates.
        let to_label = |(u, v): (f32, f32)| {
            let lx = offset.0 + u;
            (if code.mirror { size.0 - lx } else { lx }, offset.1 + v)
        };
        let placed: Vec<marks::Placed> = code
            .occluders
            .iter()
            .map(|o| marks::Placed {
                kind: o.kind,
                at: to_label((o.at.0 * symbol_size.0, o.at.1 * symbol_size.1)),
                size: o.size,
            })
            .collect();
        let covers = marks::covers(&placed, size, channels, &mut base.fork(stream::OCCLUDERS));
        let covered = marks::covered(&covers, (symbol_x, offset.1), symbol_size);
        for p in &mut probes {
            let (u, v) = p.cell;
            let l = to_label(p.cell);
            let printed = lookup.dark(u, v) != code.invert;
            let (ink, hole) = damage_at(&marks, l, f32::from(u8::from(printed)));
            let dark = (ink >= 0.5) != code.invert;
            p.intact = dark == p.dark && hole < 0.5 && !marks::hidden(&covers, l);
        }
        let linear = matches!(
            symbol.kind,
            SymbolKind::Linear(_) | SymbolKind::FourState(_)
        );
        let dirs = code.halftone_angles.map(|a: f32| {
            let (s, c) = a.to_radians().sin_cos();
            (c, s)
        });
        let bottle = code
            .bottle
            .as_ref()
            .zip(mapping.radius())
            .map(|(spec, r)| BottleShape::new(spec, r, size.1, channels));
        Ok(Self {
            mapping,
            lookup,
            text: art.text,
            line: art.line,
            offset,
            symbol_size,
            mirrored: code.mirror,
            inverted: code.invert,
            growth: code.print_growth,
            ink,
            ink_alpha,
            label_alpha,
            label,
            marks,
            covers,
            covered,
            paper: Paper::new(
                (code.grain, base.fork(stream::GRAIN)),
                (code.rough_edges, base.fork(stream::ROUGH)),
                (code.fade, base.fork(stream::FADE)),
            ),
            halftone: (code.halftone, dirs),
            screen: code.screen,
            channels,
            samples: usize::from(code.samples),
            linear,
            probes,
            shine,
            side_shade: code.side_shade,
            bottle,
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

    /// Whether anything is printed at (`u`, `v`) in symbol coordinates.
    #[inline]
    fn dark(&self, u: f32, v: f32) -> bool {
        self.lookup.dark(u, v) || self.lettered(u, v)
    }

    #[inline]
    fn lettered(&self, u: f32, v: f32) -> bool {
        self.text.iter().any(|run| run.dark(u, v))
    }

    /// Lighting at label point `p`: darker sides on a cylinder, more so when
    /// it shines, facets of crumpled paper, and a specular stripe that blends
    /// towards white. `c` is color premultiplied by `alpha` (0-255), which
    /// light leaves as it is.
    #[inline]
    fn light(&self, p: (f32, f32), c: [f32; 3], alpha: f32) -> [f32; 3] {
        let (strength, _, _) = self.shine;
        if strength <= 0.0 && !self.mapping.curved() && self.mapping.creases.is_empty() {
            return c;
        }
        self.light_facing(p, self.mapping.surface_angle(p.0), 1.0, c, alpha)
    }

    /// [`Self::light`] for a surface whose normal turns `a` (radians) from
    /// the viewing axis about the vertical, with an extra diffuse factor
    /// `tilt`.
    #[inline]
    fn light_facing(&self, p: (f32, f32), a: f32, tilt: f32, c: [f32; 3], alpha: f32) -> [f32; 3] {
        let (strength, at, width) = self.shine;
        let curved = self.mapping.curved();
        let crumpled = !self.mapping.creases.is_empty();
        let mut diffuse = tilt
            * if curved {
                1.0 - self.side_shade * (1.0 - a.cos().max(0.0))
            } else {
                1.0
            };
        if crumpled {
            diffuse *= self.mapping.crumple_light(p);
        }
        let d = (a - at) / width;
        let spec = strength * (-d * d).exp();
        c.map(|v| {
            let v = (v * diffuse).min(alpha);
            v + (alpha - v) * spec
        })
    }

    /// Symbol dark at a label point, with print growth: inked areas grow and
    /// unprinted ones shrink, so on an inverted code the dark modules shrink.
    #[inline]
    fn inked(&self, p: (f32, f32)) -> bool {
        let lx = if self.mirrored {
            self.mapping.size.0 - p.0
        } else {
            p.0
        };
        let (u, v) = (lx - self.offset.0, p.1 - self.offset.1);
        let g = if self.inverted {
            -self.growth
        } else {
            self.growth
        } / 2.0;
        let dark = if g == 0.0 {
            self.dark(u, v)
        } else {
            let bars = |u, v| self.lookup.dark(u, v);
            // Bars of linear codes only grow sideways; text grows all round.
            grown(bars, (u, v), g, !self.linear)
                || !self.text.is_empty() && grown(|u, v| self.lettered(u, v), (u, v), g, true)
        };
        dark != self.inverted
    }

    /// Color `c` (0-255) at label point `p` as printed through the halftone
    /// screen: black takes the part all channels share, on its own screen, so
    /// neutral tones stay neutral; the rest is screened per channel. Dots
    /// cover at most [`HALFTONE_MAX`], so solid ink keeps small gaps.
    fn screened(&self, p: (f32, f32), c: [f32; 3]) -> [f32; 3] {
        let cover = c.map(|v| (1.0 - v / 255.0).clamp(0.0, 1.0));
        let black = if self.channels == 1 {
            cover[0]
        } else {
            cover[0].min(cover[1]).min(cover[2])
        };
        if self.screen_at(p, 3) < black.min(HALFTONE_MAX) {
            return [0.0; 3];
        }
        if self.channels == 1 {
            return [255.0; 3];
        }
        std::array::from_fn(|k| {
            let rest = (cover[k] - black) / (1.0 - black).max(1e-3);
            if self.screen_at(p, k) < rest.min(HALFTONE_MAX) {
                0.0
            } else {
                255.0
            }
        })
    }

    /// Halftone screen value (0-1) of screen `k` at label point `p`: a dot
    /// prints where it is below the ink coverage.
    #[inline]
    fn screen_at(&self, p: (f32, f32), k: usize) -> f32 {
        let (period, dirs) = self.halftone;
        let (c, s) = dirs[k];
        let (u, v) = ((p.0 * c + p.1 * s) / period, (-p.0 * s + p.1 * c) / period);
        0.5 + 0.25 * ((std::f32::consts::TAU * u).cos() + (std::f32::consts::TAU * v).cos())
    }

    /// Display pixel mask at label point `p` per channel: a dark grid
    /// between pixels and, in color, one subpixel stripe per channel.
    #[inline]
    fn display_at(&self, p: (f32, f32)) -> [f32; 3] {
        let pitch = self.screen;
        let (fx, fy) = ((p.0 / pitch).rem_euclid(1.0), (p.1 / pitch).rem_euclid(1.0));
        let grid = if fx < 0.1 || fy < 0.1 { 0.2 } else { 1.0 };
        if self.channels == 1 {
            return [grid; 3];
        }
        // Subpixel k is brightest in the k-th third of the pixel.
        std::array::from_fn(|k| {
            let t = std::f32::consts::TAU * (fx - (k as f32 + 0.5) / 3.0);
            grid * (1.0 + 0.6 * t.cos())
        })
    }

    /// Straight color and opacity (0-1) of the print at a label point.
    #[inline]
    fn print(&self, p: (f32, f32)) -> ([f32; 3], f32) {
        let ink = f32::from(u8::from(self.inked(self.paper.ragged(p))));
        let (ink, hole) = if self.marks.is_empty() {
            (ink, 0.0)
        } else {
            damage_at(&self.marks, p, ink)
        };
        let ink = ink * self.paper.density(p);
        let halftone = self.halftone.0 > 0.0;
        if let Some(l) = self.label {
            // The ink layer over the label layer, as straight color and
            // opacity. Opaque colors skip the arithmetic that would only add
            // rounding.
            let (mut c, opacity): ([f32; 3], f32) =
                if self.ink_alpha >= 1.0 && self.label_alpha >= 1.0 {
                    (
                        std::array::from_fn(|k| l[k] + (self.ink[k] - l[k]) * ink),
                        1.0,
                    )
                } else {
                    let o = ink * self.ink_alpha;
                    let under = self.label_alpha * (1.0 - o);
                    let total = o + under;
                    let c = std::array::from_fn(|k| {
                        if total > 0.0 {
                            (self.ink[k] * o + l[k] * under) / total
                        } else {
                            l[k]
                        }
                    });
                    (c, total)
                };
            if halftone {
                c = self.screened(p, c);
            }
            let tone = self.paper.tone(p);
            c = c.map(|v| v * tone);
            if self.screen > 0.0 {
                let m = self.display_at(p);
                for k in 0..3 {
                    c[k] = (c[k] * m[k]).min(255.0);
                }
            }
            (c, opacity * (1.0 - hole))
        } else {
            let mut a = self.ink_alpha * ink;
            if halftone {
                a = f32::from(u8::from(self.screen_at(p, 3) < a.min(HALFTONE_MAX)));
            }
            (self.ink, a * (1.0 - hole))
        }
    }

    /// Canvas area to draw: the label, overhanging occluders and the bottle.
    fn region(&self) -> (f32, f32, f32, f32) {
        let (lw, lh) = self.mapping.size;
        let mut r = (0.0f32, 0.0f32, lw, lh);
        for c in self.covers.iter().filter(|c| c.overhang) {
            let b = c.bounds;
            r = (r.0.min(b.0), r.1.min(b.1), r.2.max(b.2), r.3.max(b.3));
        }
        if let Some(b) = &self.bottle {
            let (top, bottom) = b.rows();
            r.1 = r.1.min(top);
            r.3 = r.3.max(bottom);
        }
        let wide = r.0 < 0.0 || r.2 > lw;
        match self.mapping.body_bounds(r.1, r.3) {
            Some(body) if wide || self.bottle.is_some() => body,
            _ => bounds(&self.mapping.outline_of(r)),
        }
    }

    /// Lit bottle color at label point `p` (a point on the label's cylinder),
    /// or `None` where the bottle is narrower than the cylinder or ends.
    #[inline]
    fn bottle_at(&self, p: (f32, f32)) -> Option<[f32; 3]> {
        let b = self.bottle.as_ref()?;
        let (share, cap) = b.profile(p.1)?;
        // Seen from the front, a narrower section at the same height covers
        // the part of the cylinder within its own silhouette; its normal
        // turns faster.
        let s = self.mapping.surface_angle(p.0).sin() / share;
        if s.abs() >= 1.0 {
            return None;
        }
        let a = s.asin();
        // Slope of the outline (radius per row): the shoulder faces up, into
        // the light, and away from the camera.
        let e = 0.05 * b.radius;
        let r = |y: f32| b.profile(y).map_or(share, |v| v.0) * b.radius;
        let slope = (r(p.1 + e) - r(p.1 - e)) / (2.0 * e);
        let tilt = ((1.0 + 0.3 * slope) / slope.hypot(1.0)).clamp(0.5, 1.2);
        let color = if cap {
            // Ribs around the cap.
            let rib = 0.9 + 0.1 * (a * 24.0).sin();
            b.cap.map(|v| v * rib)
        } else {
            b.color
        };
        Some(self.light_facing(p, a, tilt, color, 255.0))
    }

    /// Composite straight `color` at `opacity` (0-1) over premultiplied
    /// `(c, a)`.
    #[inline]
    fn over(color: [f32; 3], opacity: f32, (c, a): ([f32; 3], f32)) -> ([f32; 3], f32) {
        (
            std::array::from_fn(|k| color[k] * opacity + c[k] * (1.0 - opacity)),
            255.0 * opacity + a * (1.0 - opacity),
        )
    }

    /// Color (premultiplied) and opacity of one sample at label point `p`
    /// over the canvas `under`, or `None` where nothing of this code is.
    #[inline]
    fn sample(&self, p: (f32, f32), under: ([f32; 3], f32)) -> Option<([f32; 3], f32)> {
        let (lw, lh) = self.mapping.size;
        let in_label = p.0 >= 0.0 && p.1 >= 0.0 && p.0 < lw && p.1 < lh;
        let mut out = None;
        let mut base = under;
        if let Some(c) = self.bottle_at(p) {
            base = (c, 255.0);
            out = Some(base);
        }
        if in_label {
            let (color, opacity) = self.print(p);
            out = Some(if self.label.is_none() && self.shine.0 > 0.0 {
                // A glossy wrap over the scene lights what shows through too.
                let (c, a) = Self::over(color, opacity, base);
                (self.light(p, c, a), a)
            } else {
                Self::over(self.light(p, color, 255.0), opacity, base)
            });
        }
        if let Some((color, opacity, on_surface)) = cover_at(&self.covers, p, in_label, false) {
            let color = if on_surface {
                self.light(p, color, 255.0)
            } else {
                color
            };
            out = Some(Self::over(color, opacity, out.unwrap_or(base)));
        }
        out
    }

    fn draw(&self, img: &mut Planes) {
        let (x0, y0, x1, y1) = self.region();
        let (w, h) = (img.width, img.height);
        let xs = (x0.floor().max(0.0) as usize)..((x1.ceil().max(0.0) as usize).min(w));
        let ys = (y0.floor().max(0.0) as usize)..((y1.ceil().max(0.0) as usize).min(h));
        let n = self.samples;
        let step = 1.0 / n as f32;
        let ch = img.planes.len();
        for y in ys {
            for x in xs.clone() {
                let i = y * w + x;
                // Color (premultiplied on a transparent canvas) and opacity.
                let canvas: [f32; 3] =
                    std::array::from_fn(|k| if k < ch { img.planes[k][i] } else { 0.0 });
                let canvas_alpha = img.alpha.as_ref().map_or(255.0, |a| a[i]);
                let mut acc = [0.0f32; 3];
                let mut acc_alpha = 0.0;
                let mut touched = false;
                for sy in 0..n {
                    for sx in 0..n {
                        let c = (
                            x as f32 + (sx as f32 + 0.5) * step,
                            y as f32 + (sy as f32 + 0.5) * step,
                        );
                        let hit = self
                            .mapping
                            .inverse(c)
                            .and_then(|p| self.sample(p, (canvas, canvas_alpha)));
                        let (color, alpha) = match hit {
                            Some(v) => {
                                touched = true;
                                v
                            }
                            None => (canvas, canvas_alpha),
                        };
                        for k in 0..ch {
                            acc[k] += color[k];
                        }
                        acc_alpha += alpha;
                    }
                }
                if touched {
                    let inv = 1.0 / (n * n) as f32;
                    for (plane, a) in img.planes.iter_mut().zip(&acc).take(ch) {
                        plane[i] = a * inv;
                    }
                    if let Some(alpha) = &mut img.alpha {
                        alpha[i] = acc_alpha * inv;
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
        let edges = [(ox, oy), (ox + sw, oy), (ox + sw, oy + sh), (ox, oy + sh)];
        let project = |(x, y): (f32, f32)| self.mapping.forward((mirror(x), y));
        let corners = edges.map(project);
        let outline = (0..4)
            .flat_map(|e| {
                let (a, b) = (edges[e], edges[(e + 1) % 4]);
                (0..OUTLINE_STEPS).map(move |k| {
                    let t = f32::from(k) / f32::from(OUTLINE_STEPS);
                    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
                })
            })
            .map(project)
            .collect();
        let module_size = self
            .mapping
            .min_module(self.symbol_area(), true, !self.linear);
        let element_px =
            module_size * (1.0 - self.growth.abs()).max(0.0) / effects.downsample.max(1.0);
        Truth {
            format: code.symbol.format,
            text: code.symbol.text.clone(),
            printed: self.line.clone(),
            corners,
            outline,
            covered: self.covered,
            module_size,
            element_px,
            mirrored: self.mirrored,
            inverted: code.invert,
            // Set from the final image in `Scene::render`.
            margin: 0.0,
            margin_p5: 0.0,
            errors: 0.0,
            contrast: 0.0,
            visible: 0.0,
        }
    }
}

/// Whether `at` is inked after print growth by `g` modules (negative: loss)
/// on each side of what `dark` draws, sideways and, if `both`, up and down.
#[inline]
fn grown(dark: impl Fn(f32, f32) -> bool, at: (f32, f32), g: f32, both: bool) -> bool {
    let (u, v) = at;
    let probes = [(u - g, v), (u + g, v), (u, v - g), (u, v + g)];
    let probes = &probes[..if both { 4 } else { 2 }];
    if g > 0.0 {
        dark(u, v) || probes.iter().any(|&(a, b)| dark(a, b))
    } else {
        dark(u, v) && probes.iter().all(|&(a, b)| dark(a, b))
    }
}

/// Module centres of the undamaged symbol (see [`readability`]): every cell
/// of a matrix, dot or postal grid, every hexagon of `MaxiCode`, and every
/// module along five scan lines of a linear code, spread over the rows from
/// `full_from` down in which every bar is present.
fn module_probes(symbol: &Symbol, lookup: &Lookup, size: (f32, f32), full_from: f32) -> Vec<Probe> {
    let dark = |u, v| lookup.dark(u, v);
    let (w, h) = (size.0.ceil() as usize, size.1.ceil() as usize);
    match &symbol.kind {
        SymbolKind::Linear(_) => {
            let n = readability::LINES;
            let points = (0..n).flat_map(move |k| {
                let v = full_from + (size.1 - full_from) * f32::from(2 * k + 1) / f32::from(2 * n);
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

/// Largest share of a halftone cell that gets ink, so that even solid ink
/// shows its screen.
const HALFTONE_MAX: f32 = 0.8;

/// Outline points per symbol edge.
const OUTLINE_STEPS: u8 = 16;

/// The label of one code: its art and sizes in modules.
struct Layout {
    art: hrt::Art,
    /// Quiet zone (left, top): the symbol's offset in the label.
    offset: (f32, f32),
    /// Symbol size.
    symbol_size: (f32, f32),
    /// Label size.
    size: (f32, f32),
}

fn layout(code: &Code) -> Layout {
    let art = hrt::art(
        &code.symbol,
        &RenderOptions {
            bar_height: code.bar_height.map(f32::from),
            quiet_zone: code.quiet_zone,
            human_readable: code.human_readable,
            guard_bars: code.guard_bars,
            asterisks: code.asterisks,
            ..RenderOptions::default()
        },
    );
    let qz = art.margin;
    let symbol_size = art.size;
    let offset = (f32::from(qz.left), f32::from(qz.top));
    let size = (
        offset.0 + symbol_size.0 + f32::from(qz.right),
        offset.1 + symbol_size.1 + f32::from(qz.bottom),
    );
    Layout {
        art,
        offset,
        symbol_size,
        size,
    }
}

/// The label's mapping for a tilt and curvature, unscaled, unrotated.
fn flat_mapping(
    code: &Code,
    size: (f32, f32),
    tilt: (f32, f32),
    curve: f32,
    (warp, crumple): (f32, f32),
    warp_rng: &mut Rng,
    crumple_rng: &mut Rng,
) -> Mapping {
    let shape = Shape {
        rotation: 0.0,
        tilt: (tilt.0.to_radians(), tilt.1.to_radians()),
        distance: code.distance,
        curvature: curve.to_radians(),
        warp,
        crumple,
    };
    Mapping::new(size, &shape, warp_rng, crumple_rng)
}

/// In-plane direction (degrees) of the middle row of `code`'s label with the
/// given tilt and curve: what yaw and pitch together (and yaw on a bottle)
/// add to a rotation. The random front end compensates for it.
pub(crate) fn roll(code: &Code, tilt: (f32, f32), curve: f32) -> f32 {
    let size = layout(code).size;
    flat_mapping(
        code,
        size,
        tilt,
        curve,
        (0.0, 0.0),
        &mut Rng::new(0),
        &mut Rng::new(0),
    )
    .roll()
    .to_degrees()
}

/// Size in pixels of the bounding box of `code`'s label after all geometric
/// distortions (wherever it sits).
///
/// # Errors
///
/// As [`Scene::render`] for the code's geometry.
pub(crate) fn extent(code: &Code, seed: u64) -> Result<(f32, f32)> {
    let p = Prepared::new(code, &Rng::new(mix(seed)), 1)?;
    let (x0, y0, x1, y1) = bounds(&p.mapping.outline());
    Ok((x1 - x0, y1 - y0))
}

/// Scale the mapping to the requested module size and centre its bounding box
/// on `code.at`.
fn fit(mapping: &mut Mapping, code: &Code, area: (f32, f32, f32, f32)) -> Result<()> {
    let linear = matches!(
        code.symbol.kind,
        SymbolKind::Linear(_) | SymbolKind::FourState(_)
    );
    mapping.scale = 1.0;
    mapping.centre = (0.0, 0.0);
    let unit = mapping.min_module(area, true, !linear);
    if unit <= 0.0 {
        return Err(Error::InvalidOption(
            "the code is turned away from the camera".into(),
        ));
    }
    mapping.scale = code.module_size / unit;
    let (bx0, by0, bx1, by1) = bounds(&mapping.outline());
    mapping.centre = (
        code.at.0 - f32::midpoint(bx0, bx1),
        code.at.1 - f32::midpoint(by0, by1),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(n: usize) -> Symbol {
        let mut m = BitMatrix::new(n, n);
        m.modules.fill(true);
        Symbol::new(Format::QrCode, SymbolKind::Matrix(m), String::new())
    }

    /// Matrix symbol of 2x2-module checks.
    fn checker(n: usize) -> Symbol {
        let mut m = BitMatrix::new(n, n);
        for (i, v) in m.modules.iter_mut().enumerate() {
            *v = (i % n / 2 + i / n / 2).is_multiple_of(2);
        }
        Symbol::new(Format::QrCode, SymbolKind::Matrix(m), String::new())
    }

    #[test]
    fn text_leaves_the_truth_corners_on_the_bars() {
        let ean = crate::encode(Format::Ean13, b"400638133393", &crate::Options::default())
            .expect("encode");
        let place = |code: Code| {
            let sample = Scene::new(600, 400)
                .seed(3)
                .add(code.at(300.0, 200.0).module_size(3.0))
                .render()
                .unwrap();
            (sample.image, sample.codes[0].clone())
        };
        let (plain_image, plain) = place(Code::new(ean.clone(), 0.0, 0.0).guard_bars(false));
        let (image, text) = place(Code::new(ean, 0.0, 0.0).human_readable());
        // The label grows downward, so the same bars sit higher around the
        // same centre.
        let relative = |c: [(f32, f32); 4]| c.map(|p| (p.0 - c[0].0, p.1 - c[0].1));
        for (a, b) in relative(plain.corners).iter().zip(relative(text.corners)) {
            assert!((a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05);
        }
        assert_eq!(plain.printed, "");
        assert_eq!(text.printed, "4 006381 333931");
        // Ink appears below the bars, and none of it counts as damage.
        let below = |i: &crate::Image, corners: [(f32, f32); 4]| {
            let y = corners[3].1 as usize + 4;
            i.data[y * i.width..(y + 30) * i.width]
                .iter()
                .filter(|&&v| v < 128)
                .count()
        };
        assert_eq!(below(&plain_image, plain.corners), 0);
        assert!(below(&image, text.corners) > 100);
        assert!(text.errors == 0.0, "{}", text.errors);
    }

    #[test]
    fn same_seed_same_image() {
        let scene = Scene::new(200, 150)
            .seed(9)
            .background(Background::Clutter)
            .add(
                Code::new(block(10), 80.0, 70.0)
                    .tilt(15.0, -10.0)
                    .warp(1.0)
                    .crumple(1.0)
                    .damage(0.05)
                    .occlude(Occlusion::new(Occluder::Dirt, 0.5, 0.5, 1.0)),
            )
            .effects(Effects::random(4, 1.0).unwrap());
        let (a, b) = (scene.render().unwrap(), scene.render().unwrap());
        assert_eq!(a, b);
        assert_ne!(a.image, scene.clone().seed(10).render().unwrap().image);
    }

    #[test]
    fn transparent_background_needs_four_channels() {
        let scene = Scene::new(50, 50).background(Background::Transparent);
        assert!(scene.clone().render().is_err());
        assert!(scene.channels(4).render().is_ok());
        assert!(Scene::new(50, 50).channels(3).render().is_err());
    }

    #[test]
    fn transparent_background_has_alpha() {
        let render = |code: Code| {
            Scene::new(200, 200)
                .channels(4)
                .background(Background::Transparent)
                .add(code.at(100.0, 100.0).module_size(4.0).quiet_zone(2))
                .render()
                .unwrap()
        };
        // (x, y) -> [r, g, b, a]
        let at = |s: &Sample, x: usize, y: usize| s.image.data[(y * 200 + x) * 4..][..4].to_vec();
        let labelled = render(Code::new(block(10), 0.0, 0.0));
        assert_eq!(labelled.image.channels, 4);
        assert_eq!(at(&labelled, 5, 5), [255, 255, 255, 0]);
        assert_eq!(at(&labelled, 100, 100), [0, 0, 0, 255]);
        // The quiet zone is the opaque label, unless ink is printed straight
        // onto the scene.
        assert_eq!(at(&labelled, 100, 76), [255; 4]);
        let bare = render(Code::new(block(10), 0.0, 0.0).transparent());
        assert_eq!(at(&bare, 100, 76)[3], 0);
        assert_eq!(at(&bare, 100, 100), [0, 0, 0, 255]);
        // Readability sees through to white paper.
        let mut stripes = BitMatrix::new(10, 10);
        for (i, m) in stripes.modules.iter_mut().enumerate() {
            *m = i % 2 == 0;
        }
        let stripes = Symbol::new(Format::QrCode, SymbolKind::Matrix(stripes), String::new());
        let margin = render(Code::new(stripes, 0.0, 0.0).transparent()).codes[0].margin;
        assert!(margin > 0.9, "{margin}");
        // Anti-aliased edges keep the ink color and only fade out.
        let turned = render(Code::new(block(10), 0.0, 0.0).transparent().rotate(20.0));
        let partial: Vec<_> = turned
            .image
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| (1..255).contains(&p[3]))
            .collect();
        assert_ne!(partial.len(), 0);
        assert!(partial.iter().all(|p| p[..3] == [0, 0, 0]), "{partial:?}");
    }

    #[test]
    fn curved_labels_are_shaded_towards_the_sides() {
        // An empty symbol: only the label itself is drawn.
        let symbol = Symbol::new(
            Format::QrCode,
            SymbolKind::Matrix(BitMatrix::new(20, 20)),
            String::new(),
        );
        let sample = Scene::new(400, 300)
            .background(Background::Solid([0, 0, 0, 255]))
            .add(
                Code::new(symbol, 0.0, 0.0)
                    .at(200.0, 150.0)
                    .module_size(5.0)
                    .curve(60.0),
            )
            .render()
            .unwrap();
        let row: Vec<u8> = sample.image.data[150 * 400..151 * 400].to_vec();
        let left = row.iter().position(|&v| v > 100).unwrap();
        let right = row.iter().rposition(|&v| v > 100).unwrap();
        assert!(row[200] >= 254, "{}", row[200]);
        for side in [row[left + 2], row[right - 2]] {
            assert!((150..235).contains(&side), "{side}");
        }
        assert!(row[left..200].is_sorted() && row[200..=right].iter().rev().is_sorted());
    }

    #[test]
    fn corners_match_the_drawn_symbol() {
        let sample = Scene::new(300, 300)
            .add(
                Code::new(block(20), 0.0, 0.0)
                    .at(150.0, 150.0)
                    .module_size(5.0)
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
        assert!((t.module_size - 5.0).abs() < 0.05, "{}", t.module_size);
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
                    Code::new(sym.clone(), 0.0, 0.0)
                        .at(200.0, 200.0)
                        .module_size(module)
                        .rotate(rot)
                        .damage(damage)
                        .damage_kind(Damage::Cells),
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
        assert!(render(Code::new(block(10), 0.0, 0.0).rotate(f32::NAN)).is_err());
        assert!(render(Code::new(block(10), 0.0, 0.0).at(f32::INFINITY, 0.0)).is_err());
        let at = |tilt: f32, distance: f32| Code {
            distance,
            ..Code::new(block(10), 0.0, 0.0)
                .at(100.0, 100.0)
                .tilt(tilt, 0.0)
        };
        assert!(render(at(85.0, 0.5)).is_ok());
        let steep = render(at(89.0, 2.5));
        assert!(matches!(steep, Err(Error::InvalidOption(m)) if m.contains("85")));
        // A wide label close to the camera reaches the camera plane.
        let mut bars = Code::new(block(1), 0.0, 0.0)
            .at(100.0, 100.0)
            .tilt(84.0, 0.0);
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
    fn contrast_fades_a_transparent_code() {
        let sample = Scene::new(100, 100)
            .add(
                Code::new(block(10), 0.0, 0.0)
                    .at(50.0, 50.0)
                    .transparent()
                    .contrast(0.5),
            )
            .render()
            .unwrap();
        let centre = sample.image.data[50 * 100 + 50];
        assert!((120..=135).contains(&centre), "{centre}");
    }

    /// Empty symbol: only the label is drawn.
    fn empty(n: usize) -> Symbol {
        Symbol::new(
            Format::QrCode,
            SymbolKind::Matrix(BitMatrix::new(n, n)),
            String::new(),
        )
    }

    #[test]
    fn glare_is_drawn_at_its_position() {
        let (w, h) = (300_usize, 200_usize);
        let render = |x: f32, y: f32| {
            let glare = Glare {
                strength: 1.0,
                x,
                y,
                radius: 0.1,
            };
            Scene::new(w, h)
                .background(Background::Solid([60, 60, 60, 255]))
                .effects(Effects {
                    glare,
                    ..Effects::default()
                })
                .render()
                .unwrap()
                .image
        };
        let at = |i: &crate::Image, x: f32, y: f32| i.data[(y as usize) * w + x as usize];
        let img = render(0.25, 0.75);
        // The spot sits at (x * width, y * height) and is much brighter there
        // than far away, where the canvas is untouched.
        assert!(at(&img, 75.0, 150.0) > 200, "{}", at(&img, 75.0, 150.0));
        assert_eq!(at(&img, 250.0, 20.0), 60);
        // One spot: the opposite position is not lit.
        assert_eq!(at(&img, 225.0, 50.0), 60);
        // Moving the spot moves the brightness with it.
        let moved = render(0.75, 0.25);
        assert!(at(&moved, 225.0, 50.0) > 200);
        assert_eq!(at(&moved, 75.0, 150.0), 60);
    }

    #[test]
    fn specular_stripe_on_a_flat_label_is_straight_at_its_position() {
        let (w, h) = (400_usize, 300_usize);
        let render = |position: f32| {
            Scene::new(w, h)
                .background(Background::Solid([0, 0, 0, 255]))
                .add(
                    Code::new(empty(20), 0.0, 0.0)
                        .at(200.0, 150.0)
                        .module_size(5.0)
                        .colors([0, 0, 0, 255], [80, 80, 80, 255])
                        .specular(1.0, position, 0.15),
                )
                .render()
                .unwrap()
                .image
        };
        let row = |i: &crate::Image, y: usize| i.data[y * w..(y + 1) * w].to_vec();
        let peak = |r: &[u8]| {
            let best = r.iter().copied().max().unwrap();
            let xs: Vec<_> = (0..w).filter(|&x| r[x] == best).collect();
            xs.iter().sum::<usize>() as f32 / xs.len() as f32
        };
        let centred = render(0.0);
        let r = row(&centred, 150);
        let (left, right) = (
            r.iter().position(|&v| v > 20).unwrap() as f32,
            r.iter().rposition(|&v| v > 20).unwrap() as f32,
        );
        let (mid, half) = (f32::midpoint(left, right), (right - left) / 2.0);
        assert!((peak(&r) - mid).abs() < 3.0, "{} vs {mid}", peak(&r));
        for position in [-0.5_f32, 0.5] {
            let img = render(position);
            let p = peak(&row(&img, 150));
            let expected = mid + position * half;
            assert!(
                (p - expected).abs() < 0.06 * half,
                "{position}: {p} vs {expected}"
            );
            // A straight stripe: the same column peaks on every row of the label.
            for y in [110, 130, 170, 190] {
                assert!((peak(&row(&img, y)) - p).abs() <= 2.0, "row {y}");
            }
        }
    }

    #[test]
    fn inserting_a_code_does_not_change_the_others() {
        let make = |text: &str| {
            let sym = Symbol::new(
                Format::QrCode,
                SymbolKind::Matrix(BitMatrix::new(12, 12)),
                text.to_string(),
            );
            Code::new(sym, 0.0, 0.0)
                .module_size(3.0)
                .warp(1.0)
                .damage(0.05)
        };
        let (a, b, c) = (
            make("a").at(60.0, 60.0),
            make("b").at(180.0, 60.0),
            make("c").at(300.0, 60.0),
        );
        let extra = make("x").at(100.0, 150.0);
        let seeds = code_seeds(7, &[a.clone(), b.clone(), c.clone()]);
        let inserted = code_seeds(7, &[extra.clone(), a.clone(), b.clone(), c.clone()]);
        let reordered = code_seeds(7, &[c.clone(), b.clone(), a.clone()]);
        assert_eq!(&inserted[1..], &seeds[..]);
        assert_eq!(reordered, [seeds[2], seeds[1], seeds[0]]);
        // Identical codes still get different seeds.
        let twin = code_seeds(7, &[a.clone(), a.clone()]);
        assert_ne!(twin[0], twin[1]);
        // The scene seed matters and an explicit code seed overrides it.
        assert_ne!(
            code_seeds(8, std::slice::from_ref(&a)),
            code_seeds(7, std::slice::from_ref(&a))
        );
        assert_eq!(code_seeds(8, &[a.clone().seed(5)]), [5]);
        // Rendering confirms it: the pixels around the later codes are equal.
        let render = |codes: &[Code]| {
            let scene = codes
                .iter()
                .fold(Scene::new(360, 240).seed(7), |s, c| s.add(c.clone()));
            scene.render().unwrap().image
        };
        let one = render(&[a.clone(), b.clone(), c.clone()]);
        let two = render(&[
            Code {
                at: (180.0, 200.0),
                ..extra
            },
            a,
            b,
            c,
        ]);
        let strip = |i: &crate::Image| {
            (0..90)
                .flat_map(|y| i.data[y * 360..(y + 1) * 360].to_vec())
                .collect::<Vec<_>>()
        };
        assert_eq!(strip(&one), strip(&two));
    }

    #[test]
    fn gradient_keeps_the_mean_brightness() {
        let mean = |gradient: f32, angle: f32| {
            let img = Scene::new(240, 160)
                .background(Background::Solid([128, 128, 128, 255]))
                .effects(Effects {
                    gradient,
                    gradient_angle: angle,
                    ..Effects::default()
                })
                .render()
                .unwrap()
                .image;
            img.data.iter().map(|&v| f64::from(v)).sum::<f64>() / img.data.len() as f64
        };
        let flat = mean(0.0, 0.0);
        for angle in [0.0, 37.0, 90.0, 200.0] {
            let m = mean(0.8, angle);
            assert!((m - flat).abs() < 1.5, "{angle}: {m} vs {flat}");
        }
        // And it does change the picture: bright on one side, dark on the other.
        let img = Scene::new(240, 160)
            .background(Background::Solid([128, 128, 128, 255]))
            .effects(Effects {
                gradient: 0.8,
                gradient_angle: 0.0,
                ..Effects::default()
            })
            .render()
            .unwrap()
            .image;
        assert!(img.data[80 * 240 + 230] > img.data[80 * 240 + 10] + 40);
    }

    /// Prepared code for `seed`, from the code seed `seed`.
    fn prepare(code: &Code, seed: u64) -> Prepared {
        Prepared::new(code, &Rng::new(mix(seed)), 1).unwrap()
    }

    #[test]
    fn features_draw_from_their_own_streams() {
        let qr = || Code::new(block(21), 150.0, 100.0).module_size(3.0);
        let dirt = |x: f32| Occlusion::new(Occluder::Dirt, x, 0.5, 1.0);
        let with = |c: Code, n: usize| (0..n).fold(c, |c, i| c.occlude(dirt(0.2 * i as f32)));
        for seed in 0..10 {
            // Occluders stay where they were when damage, warp or crumple is
            // added, and damage when occluders, warp or halftone are added.
            let covers = |c: Code| format!("{:?}", prepare(&with(c, 3), seed).covers);
            let marks = |c: Code| format!("{:?}", prepare(&c.damage(0.05), seed).marks);
            let waves = |c: Code| format!("{:?}", prepare(&c.warp(1.0), seed).mapping.waves);
            assert_eq!(
                covers(qr()),
                covers(qr().damage(0.1).warp(1.0).crumple(1.0))
            );
            assert_eq!(marks(qr()), marks(with(qr(), 4).warp(1.0).halftone(0.7)));
            assert_eq!(waves(qr()), waves(with(qr().crumple(1.0).damage(0.1), 2)));
            // The print options leave the corners where they are.
            let corners = |c: Code| {
                Scene::new(400, 300)
                    .seed(seed)
                    .add(c)
                    .render()
                    .unwrap()
                    .codes[0]
                    .corners
            };
            assert_eq!(
                corners(qr()),
                corners(with(
                    qr().damage(0.1)
                        .contrast(0.6)
                        .print_growth(0.2)
                        .halftone(0.7),
                    3
                ))
            );
        }
    }

    #[test]
    fn noise_does_not_depend_on_other_effects() {
        let render = |noise: f32, gradient: f32, salt: f32| {
            let e = Effects {
                noise,
                gradient,
                salt_pepper: salt,
                ..Effects::default()
            };
            Scene::new(120, 80)
                .seed(3)
                .background(Background::Solid([128, 128, 128, 255]))
                .effects(e)
                .render()
                .unwrap()
                .image
                .data
        };
        let residual = |gradient: f32, salt: f32| -> Vec<i32> {
            let (clean, noisy) = (render(0.0, gradient, salt), render(6.0, gradient, salt));
            clean
                .iter()
                .zip(&noisy)
                .map(|(&a, &b)| i32::from(b) - i32::from(a))
                .collect()
        };
        let plain = residual(0.0, 0.0);
        for other in [residual(0.4, 0.0), residual(0.0, 0.002)] {
            // Equal up to rounding, apart from the few impulse pixels.
            let off = plain
                .iter()
                .zip(&other)
                .filter(|(a, b)| (*a - *b).abs() > 1)
                .count();
            assert!(off * 50 < plain.len(), "{off}");
        }
    }

    #[test]
    fn inverted_code_without_label_keeps_its_contrast() {
        let sample = Scene::new(100, 100)
            .add(
                Code::new(block(10), 0.0, 0.0)
                    .at(50.0, 50.0)
                    .module_size(4.0)
                    .quiet_zone(2)
                    .transparent()
                    .invert()
                    .contrast(0.5),
            )
            .render()
            .unwrap();
        let at = |x: usize, y: usize| sample.image.data[y * 100 + x];
        // All-dark modules invert to bare scene; the quiet zone gets the ink,
        // at half opacity rather than as an opaque box.
        assert_eq!(at(50, 50), 255);
        assert!((120..=135).contains(&at(50, 26)), "{}", at(50, 26));
        assert!(sample.codes[0].inverted);
    }

    #[test]
    fn halftone_without_label_leaves_the_scene_alone() {
        let render = |code: Code| {
            Scene::new(160, 160)
                .seed(4)
                .background(Background::Texture {
                    color: [180, 180, 180, 255],
                    amount: 0.5,
                })
                .add(
                    code.at(80.0, 80.0)
                        .module_size(4.0)
                        .quiet_zone(3)
                        .transparent(),
                )
                .render()
                .unwrap()
                .image
                .data
        };
        let (solid, screened) = (
            render(Code::new(block(10), 0.0, 0.0).contrast(0.5)),
            render(Code::new(block(10), 0.0, 0.0).contrast(0.5).halftone(0.7)),
        );
        // The quiet zone ring (pixels 12..20 from the symbol) is untouched.
        for y in [42, 46, 114, 118] {
            for x in (42..118).step_by(3) {
                assert_eq!(solid[y * 160 + x], screened[y * 160 + x], "{x},{y}");
            }
        }
        // The half-tone ink itself is screened.
        assert_ne!(
            solid[80 * 160 + 80..][..40],
            screened[80 * 160 + 80..][..40]
        );
    }

    #[test]
    fn codes_cut_off_by_the_canvas_report_what_is_visible() {
        let sample = Scene::new(100, 100)
            .add(
                Code::new(block(20), 0.0, 0.0)
                    .at(0.0, 50.0)
                    .module_size(3.0),
            )
            .render()
            .unwrap();
        let v = sample.codes[0].visible;
        assert!((0.4..0.6).contains(&v), "{v}");
        assert!(sample.codes[0].margin < 0.0);
    }

    #[test]
    fn bottle_narrows_to_a_neck_and_cap() {
        for top_share in [0.1, 0.4, 0.7] {
            let spec = Bottle {
                top: top_share,
                ..Bottle::new([0, 0, 0])
            };
            let b = BottleShape::new(&spec, 50.0, 30.0, 3);
            let (top, bottom) = b.rows();
            assert!(top < 0.0 && bottom > 30.0);
            // The label sits on the full body.
            for y in [0.0, 15.0, 30.0] {
                assert_eq!(b.profile(y), Some((1.0, false)));
            }
            let (neck, cap) = b.profile(top + 0.01).expect("cap");
            assert!(cap && neck < 0.6, "{neck}");
            assert_eq!(b.profile(top - 0.01), None);
            assert_eq!(b.profile(bottom + 0.01), None);
        }
    }

    #[test]
    fn bottle_screen_and_crumple_render() {
        for code in [
            Code::new(checker(15), 0.0, 0.0)
                .curve(50.0)
                .bottle([40, 90, 50])
                .specular(0.5, 0.0, 0.3),
            Code::new(checker(15), 0.0, 0.0).screen(0.3),
            Code::new(checker(15), 0.0, 0.0).crumple(1.5),
        ] {
            let sample = Scene::new(200, 200)
                .seed(1)
                .channels(4)
                .add(code.at(100.0, 100.0).module_size(4.0))
                .render()
                .unwrap();
            assert!(sample.codes[0].visible > 0.9);
            assert!(sample.codes[0].margin_p5 > 0.0, "{:?}", sample.codes[0]);
        }
    }

    fn invalid(scene: &Scene, name: &str) {
        match scene.render() {
            Err(Error::InvalidOption(m)) => assert!(m.contains(&format!("`{name}`")), "{m}"),
            other => panic!("{name}: {:?}", other.map(|s| s.codes)),
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)] // one table of cases
    fn code_options_outside_their_range_are_rejected() {
        let base = || Code::new(block(10), 0.0, 0.0).at(100.0, 100.0);
        let spec = |s, p, w| Specular {
            strength: s,
            position: p,
            width: w,
        };
        let bad: Vec<(&str, Code)> = vec![
            ("module_size", base().module_size(0.0)),
            ("module_size", base().module_size(f32::NAN)),
            ("at", base().at(f32::NAN, 0.0)),
            ("rotate", base().rotate(f32::INFINITY)),
            ("tilt", base().tilt(86.0, 0.0)),
            ("tilt", base().tilt(0.0, f32::NAN)),
            ("distance", base().distance(-1.0)),
            ("curve", base().curve(170.0)),
            ("curve", base().curve(-40.0)),
            ("warp", base().warp(-2.0)),
            ("crumple", base().crumple(50.0)),
            ("contrast", base().contrast(80.0)),
            ("print_growth", base().print_growth(3.0)),
            ("bar_height", base().bar_height(0)),
            ("damage", base().damage(5.0)),
            ("damage", base().damage(-1.0)),
            ("damage_mix", base().damage_mix([0.0; 6])),
            (
                "damage_mix",
                base().damage_mix([-1.0, 1.0, 1.0, 1.0, 1.0, 1.0]),
            ),
            (
                "occluder size",
                base().occlude(Occlusion::new(Occluder::Dirt, 0.0, 0.0, 0.0)),
            ),
            (
                "occluder at",
                base().occlude(Occlusion::new(Occluder::Dirt, 9.0, 0.0, 1.0)),
            ),
            ("halftone", base().halftone(-1.0)),
            (
                "halftone_angles",
                base().halftone_angles([0.0, 0.0, f32::NAN, 0.0]),
            ),
            ("screen", base().screen(f32::NAN)),
            (
                "specular strength",
                Code {
                    specular: spec(2.0, 0.0, 0.3),
                    ..base()
                },
            ),
            (
                "specular position",
                Code {
                    specular: spec(0.5, 1.5, 0.3),
                    ..base()
                },
            ),
            (
                "specular width",
                Code {
                    specular: spec(0.5, 0.0, 0.0),
                    ..base()
                },
            ),
            ("side_shade", base().side_shade(1.5)),
            ("samples", base().samples(0)),
            ("samples", base().samples(9)),
            ("grain", base().grain(1.5)),
            ("rough_edges", base().rough_edges(-0.5)),
            ("fade", base().fade(f32::NAN)),
        ];
        for (name, code) in bad {
            invalid(&Scene::new(200, 200).add(code), name);
        }
        let bottle = |f: fn(&mut Bottle)| {
            let mut b = Bottle::new([0; 3]);
            f(&mut b);
            Code {
                bottle: Some(b),
                ..base().curve(30.0)
            }
        };
        for (name, code) in [
            ("bottle top", bottle(|b| b.top = 4.0)),
            ("bottle bottom", bottle(|b| b.bottom = -1.0)),
            ("bottle shoulder", bottle(|b| b.shoulder = 0.0)),
            ("bottle neck", bottle(|b| b.neck = 1.0)),
            ("bottle neck_length", bottle(|b| b.neck_length = f32::NAN)),
            ("bottle cap_length", bottle(|b| b.cap_length = 0.0)),
        ] {
            invalid(&Scene::new(200, 200).add(code), name);
        }
        invalid(&Scene::new(200, 200).add(base().bottle([0; 3])), "bottle");
        invalid(
            &Scene::new(200, 200).add(base().bottle([0; 3]).curve(0.0)),
            "bottle",
        );
        invalid(
            &Scene::new(200, 200).add(base().transparent().grain(0.5)),
            "grain",
        );
        invalid(
            &Scene::new(200, 200).background(Background::Texture {
                color: [0, 0, 0, 255],
                amount: f32::NAN,
            }),
            "amount",
        );
    }

    #[test]
    fn effects_outside_their_range_are_rejected() {
        type Set = fn(&mut Effects);
        let bad: [(&str, Set); 28] = [
            ("noise", |e| e.noise = f32::NAN),
            ("noise", |e| e.noise = 300.0),
            ("blur", |e| e.blur = -3.0),
            ("defocus", |e| e.defocus = f32::INFINITY),
            ("motion_blur", |e| e.motion_blur = 201.0),
            ("motion_angle", |e| e.motion_angle = f32::NAN),
            ("downsample", |e| e.downsample = 0.5),
            ("gamma", |e| e.gamma = -1.0),
            ("gradient", |e| e.gradient = 1.5),
            ("gradient_angle", |e| e.gradient_angle = f32::NAN),
            ("vignette", |e| e.vignette = -0.1),
            ("shadow", |e| e.shadow = 2.0),
            ("shadow_angle", |e| e.shadow_angle = f32::INFINITY),
            ("shadow_offset", |e| e.shadow_offset = 0.6),
            ("shadow_softness", |e| e.shadow_softness = 0.0),
            ("glare strength", |e| e.glare.strength = f32::NAN),
            ("glare x", |e| e.glare.x = 1.5),
            ("glare y", |e| e.glare.y = -0.1),
            ("glare radius", |e| e.glare.radius = 0.0),
            ("shot_noise", |e| e.shot_noise = -1.0),
            ("salt_pepper", |e| e.salt_pepper = 5.0),
            ("jpeg_quality", |e| e.jpeg_quality = 101),
            ("chromatic", |e| e.chromatic = 51.0),
            ("warmth", |e| e.warmth = 1.1),
            ("tint", |e| e.tint = -1.1),
            ("warmth", |e| e.warmth = f32::NAN),
            ("noise", |e| e.noise = -1.0),
            ("blur", |e| e.blur = 51.0),
        ];
        for (name, set) in bad {
            let mut e = Effects::default();
            set(&mut e);
            invalid(&Scene::new(40, 40).effects(e), name);
        }
        for strength in [-0.1, 1.1, f32::NAN] {
            assert!(Effects::random(1, strength).is_err(), "{strength}");
        }
        for seed in 0..200 {
            let e = Effects::random(seed, 1.0).unwrap();
            check::effects(&e).unwrap();
        }
    }

    #[test]
    fn jpeg_quality_100_compresses() {
        let render = |jpeg_quality: u8| {
            let e = Effects {
                jpeg_quality,
                ..Effects::default()
            };
            Scene::new(100, 100)
                .seed(2)
                .background(Background::Clutter)
                .effects(e)
                .render()
                .unwrap()
                .image
                .data
        };
        assert_ne!(render(0), render(100));
        assert_ne!(render(99), render(100));
    }

    /// One 200x200 render of a 20-module block at 5 pixels per module.
    fn centred(code: Code) -> Sample {
        Scene::new(200, 200)
            .seed(5)
            .add(code.at(100.0, 100.0).module_size(5.0))
            .render()
            .unwrap()
    }

    #[test]
    fn halftone_screens_pure_black() {
        let plain = centred(Code::new(block(20), 0.0, 0.0));
        for code in [
            Code::new(block(20), 0.0, 0.0).halftone(1.0),
            Code::new(block(20), 0.0, 0.0).halftone(1.0).transparent(),
        ] {
            let dots = centred(code);
            let inside: Vec<u8> = (60..140)
                .flat_map(|y| dots.image.data[y * 200 + 60..y * 200 + 140].to_vec())
                .collect();
            let light = inside.iter().filter(|&&v| v > 200).count();
            // About a fifth of solid ink stays unprinted.
            assert!(
                (inside.len() / 20..inside.len() / 3).contains(&light),
                "{light}"
            );
            assert_ne!(dots.image, plain.image);
            // Paper stays clean.
            assert_eq!(dots.image.data[5 * 200 + 5], 255);
        }
    }

    #[test]
    fn halftone_keeps_black_neutral_in_color() {
        let sample = Scene::new(200, 200)
            .channels(4)
            .add(
                Code::new(block(20), 0.0, 0.0)
                    .at(100.0, 100.0)
                    .module_size(5.0)
                    .halftone(1.0),
            )
            .render()
            .unwrap();
        let pixels = sample.image.data.as_chunks::<4>().0;
        assert!(pixels.iter().all(|p| p[0] == p[1] && p[1] == p[2]));
    }

    #[test]
    fn covered_and_occluder_placement() {
        let ean =
            crate::encode(Format::Ean13, b"400638133393", &crate::Options::default()).unwrap();
        let run = |code: Code, seed: u64| {
            Scene::new(400, 300)
                .seed(seed)
                .add(code.at(200.0, 150.0).module_size(2.0))
                .render()
                .unwrap()
                .codes[0]
                .clone()
        };
        for kind in [
            Occluder::Sticker,
            Occluder::Finger,
            Occluder::Dirt,
            Occluder::Tape,
        ] {
            for seed in 0..20 {
                let base = |x: f32, y: f32, size: f32| {
                    Code::new(ean.clone(), 0.0, 0.0).occlude(Occlusion::new(kind, x, y, size))
                };
                // Large and centred on the symbol: reaches into it.
                let hit = run(base(0.5, 0.5, 2.0), seed);
                // Small and far away: misses it.
                let miss = run(base(0.5, -2.5, 0.3), seed);
                assert!(miss.covered <= 0.0, "{kind:?} {seed}: {}", miss.covered);
                assert!(miss.errors <= 0.0, "{kind:?} {seed}: {}", miss.errors);
                match kind {
                    // Mostly translucent: how much it hides varies.
                    Occluder::Tape => {}
                    Occluder::Dirt => assert!(hit.covered > 0.0, "{seed}"),
                    _ => assert!(hit.covered > 0.05, "{kind:?} {seed}: {}", hit.covered),
                }
            }
        }
        // A finger over some bars leaves a clean scan line, but not `covered`.
        let finger = run(
            Code::new(ean, 0.0, 0.0)
                .bar_height(60)
                .occlude(Occlusion::new(Occluder::Finger, 0.5, 0.8, 0.5)),
            1,
        );
        assert!(finger.errors <= 0.0 && finger.covered > 0.02, "{finger:?}");
    }

    #[test]
    fn outline_follows_the_label() {
        let off_chord = |t: &Truth| {
            assert_eq!(t.outline.len(), 64);
            for (k, c) in t.corners.iter().enumerate() {
                assert_eq!(t.outline[16 * k], *c);
            }
            // Distance of the middle of the top edge from the straight line.
            let [a, b, ..] = t.corners;
            let m = t.outline[8];
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            (dx * (m.1 - a.1) - dy * (m.0 - a.0)).abs() / dx.hypot(dy)
        };
        let flat = centred(Code::new(block(20), 0.0, 0.0).rotate(20.0).tilt(20.0, 10.0));
        assert!(off_chord(&flat.codes[0]) < 0.01);
        let curved = centred(Code::new(block(20), 0.0, 0.0).curve(60.0).tilt(0.0, 25.0));
        assert!(
            off_chord(&curved.codes[0]) > 3.0,
            "{}",
            off_chord(&curved.codes[0])
        );
    }

    #[test]
    fn paper_options_change_the_print() {
        let plain = centred(Code::new(checker(20), 0.0, 0.0));
        for code in [
            Code::new(checker(20), 0.0, 0.0).grain(0.6),
            Code::new(checker(20), 0.0, 0.0).rough_edges(0.6),
            Code::new(checker(20), 0.0, 0.0).fade(0.6),
        ] {
            let s = centred(code);
            assert_ne!(s.image, plain.image);
            assert_eq!(s.codes[0].corners, plain.codes[0].corners);
            assert_eq!(s.image.data[5 * 200 + 5], 255, "the scene stays clean");
            assert!(s.codes[0].errors < 0.02, "{:?}", s.codes[0]);
        }
        // Grain only darkens, fading only lightens ink, rough edges keep the
        // inside of modules.
        let darker = |s: &Sample| {
            s.image
                .data
                .iter()
                .zip(&plain.image.data)
                .all(|(a, b)| a <= b)
        };
        let lighter = |s: &Sample| {
            s.image
                .data
                .iter()
                .zip(&plain.image.data)
                .all(|(a, b)| a >= b)
        };
        assert!(darker(&centred(
            Code::new(checker(20), 0.0, 0.0).grain(1.0)
        )));
        assert!(lighter(&centred(
            Code::new(checker(20), 0.0, 0.0).fade(1.0)
        )));
        let rough = centred(Code::new(block(20), 0.0, 0.0).rough_edges(1.0));
        assert_eq!(rough.image.data[100 * 200 + 100], 0);
    }

    #[test]
    fn paper_streams_are_independent() {
        let print = |code: Code, at: (f32, f32)| prepare(&code, 3).print(at).0[0];
        let qr = || Code::new(block(21), 0.0, 0.0);
        let points: Vec<(f32, f32)> = (0..400)
            .map(|i| (4.5 + (i % 20) as f32, 4.5 + (i / 20) as f32))
            .collect();
        for &p in &points {
            // Inside solid ink and away from edges, each layer's factor stays
            // the same whatever the others are.
            let f = print(qr().fade(0.5), p);
            let g = print(qr().grain(0.5), (1.0, p.1)) / 255.0;
            let both = print(qr().fade(0.5).grain(0.5).rough_edges(0.5), p);
            let tone = prepare(&qr().grain(0.5), 3).paper.tone(p);
            assert!((both - f * tone).abs() < 1e-3, "{p:?} {both} {f} {tone}");
            assert!(g <= 1.0);
        }
        for seed in 0..5 {
            let base = || {
                Code::new(block(21), 0.0, 0.0)
                    .occlude(Occlusion::new(Occluder::Sticker, 0.3, 0.5, 1.0))
                    .occlude(Occlusion::new(Occluder::Dirt, 0.7, 0.5, 1.0))
                    .damage(0.05)
                    .warp(1.0)
            };
            let state = |c: Code| {
                let p = prepare(&c, seed);
                format!("{:?}{:?}{:?}", p.covers, p.marks, p.mapping.waves)
            };
            assert_eq!(
                state(base()),
                state(base().grain(1.0).rough_edges(1.0).fade(1.0))
            );
        }
    }
}
