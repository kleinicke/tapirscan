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
//! Every option has one range; [`Scene::render`] rejects values outside it
//! (and non-finite ones) instead of clamping them.
//!
//! The same scene and seed give the same image with the same build. Pixels can
//! differ slightly between platforms, whose math libraries differ. Every
//! random feature of a code (each kind of jitter, damage, warp, crumple,
//! shine, occluders, grain, rough edges, fade, placement) and of the effects
//! (lighting, noise, impulse noise, white balance) draws from its own stream,
//! so turning one on or off leaves the others as they were.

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
mod readability;
mod rng;

pub use background::Background;
pub use marks::{Damage, Occluder};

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

/// One code to place on a [`Scene`]. Every distortion defaults to none; the
/// builder methods set them.
///
/// The `Option` fields are the ones [`random`](Self::random) can draw: `None`
/// leaves the option to it (off without `random`), any set value wins, the
/// default value included. Ranges are inclusive; [`Scene::render`] rejects
/// values outside them.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
#[allow(clippy::struct_excessive_bools)] // independent switches of one print
pub struct Code {
    /// The symbol to draw.
    pub symbol: Symbol,
    /// Centre of the code's label (quiet zone included) on the canvas in
    /// pixels; `None` picks a random position where the code fits (see
    /// [`off_canvas`](Self::off_canvas)) and overlaps no other code. Printed
    /// text and longer guard bars widen the label, which moves the bars.
    pub at: Option<(f32, f32)>,
    /// Smallest module size in pixels after all geometric distortions (the
    /// narrowest bar of a linear code, or the thinnest cell side): above 0,
    /// at most 1000. Default 3.
    pub module_px: f32,
    /// In-plane rotation in degrees, clockwise (any finite angle).
    pub rotate: f32,
    /// Perspective tilt in degrees: (yaw about the vertical axis, pitch about
    /// the horizontal axis), each -85 to 85. On a curved label, yaw turns the
    /// bottle about its own axis, so the label moves around it and its far
    /// side turns away.
    pub tilt: Option<(f32, f32)>,
    /// Camera distance in label diagonals, 0.5-100; smaller is a stronger
    /// perspective. Default 2.5.
    pub distance: f32,
    /// Cylinder curvature, 0-80: the angle in degrees the label's half width
    /// wraps around a vertical cylinder, like a label on a bottle (0 = flat).
    /// The middle stays as it is; towards the sides columns narrow, the top
    /// and bottom edges curve and the surface gets darker.
    pub curve: Option<f32>,
    /// Smooth paper warp amplitude in modules, 0-10: how far the print moves
    /// at most. The waves get longer where needed to keep the warp smooth.
    pub warp: Option<f32>,
    /// Crumpled paper, 0-5: height scale of sharp folds in modules (typically
    /// 0.5-3). The print bends at the creases and the facets catch the light
    /// differently.
    pub crumple: Option<f32>,
    /// Mirror the code left to right.
    pub mirror: bool,
    /// Swap dark and light: the label (or, without a label, the area of the
    /// label) is inked and the symbol's dark modules are left out.
    pub invert: bool,
    /// Ink color (RGB).
    pub foreground: [u8; 3],
    /// Label color (RGB) behind the symbol and its quiet zone; `None` prints
    /// directly on the scene background.
    pub background: Option<[u8; 3]>,
    /// Contrast between ink and label, 0-1 (1 = the colors as given, the
    /// default); the ink's opacity without a label.
    pub contrast: Option<f32>,
    /// Print gain (positive) or loss (negative) in modules, -1 to 1: inked
    /// areas grow by this much in total, unprinted ones shrink by it.
    pub print_growth: Option<f32>,
    /// Print the symbol's line of text, as
    /// [`RenderOptions::human_readable`]. It is part of the print: every
    /// distortion, damage and occluder reaches it, and the label grows to hold
    /// it.
    pub human_readable: bool,
    /// Extended guard bars, as [`RenderOptions::guard_bars`].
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
    /// module cells flipped.
    pub damage: Option<f32>,
    /// What the damage looks like.
    pub damage_kind: Damage,
    /// Number of things in front of the code, 0-20, of kind
    /// [`occluder_kind`](Self::occluder_kind).
    pub occluders: Option<u8>,
    /// What covers the code.
    pub occluder_kind: Occluder,
    /// Size of the occluders, 0.1-5, as a factor on their usual size
    /// (default 1). Large ones reliably reach into the symbol.
    pub occluder_size: f32,
    /// Where the occluders sit, in shares of the symbol: (0, 0) its top-left
    /// corner, (1, 1) its bottom-right, each -5 to 5. Stickers, tape and dirt
    /// are centred there; a finger reaches in from the nearest label edge
    /// with its tip there. `None` picks random places.
    pub occluder_at: Option<(f32, f32)>,
    /// Halftone screen period in modules, 0-10 (0 = solid ink). Prints the
    /// label and ink colors as a dot screen that follows the label: black on
    /// a screen at 45°, and in color the rest on one more screen per channel.
    /// Even solid ink keeps small unprinted gaps between the dots. Periods
    /// near a pixel cause moiré.
    pub halftone: f32,
    /// Show the code on a display with this pixel pitch in modules, 0-10 (0 =
    /// printed): a dark grid between the pixels and, in color, red, green
    /// and blue subpixel stripes. Pitches near the camera's pixel size cause
    /// moiré.
    pub screen: f32,
    /// Glossy surface, 0-1: a specular stripe along the label (along the
    /// bottle on a curved label) that washes ink out towards white, plus
    /// still darker sides on a curved label. 0 = matte.
    pub shine: Option<f32>,
    /// Paper grain, 0-1: fine mottling and fibres of the label, which darken
    /// paper and ink unevenly. Needs a label.
    pub grain: f32,
    /// Ragged ink edges, 0-1: ink bleeds and breaks along the paper's
    /// fibres, moving edges by up to about 0.4 modules.
    pub rough_edges: f32,
    /// Faded, uneven ink, 0-1: ink density drops in soft patches and mottles,
    /// as from a worn ribbon or an old print.
    pub fade: f32,
    /// Bottle color (RGB) on a curved label: the cylinder is drawn around the
    /// label and half a label height above and below it, lit like the label.
    /// Needs [`curve`](Self::curve) of at least 1.
    pub bottle: Option<[u8; 3]>,
    /// Share (0-1) of a randomly placed code's width and height that may lie
    /// off the canvas. 0 keeps the whole code on the canvas.
    pub off_canvas: f32,
    /// Strength (0-1) of extra random geometry and print variation, drawn
    /// from the scene seed: tilt, curve, warp, crumple, contrast, print
    /// growth, damage, occluders and shine, each only where the option is
    /// `None`. It never rotates the code in the image plane; set
    /// [`rotate`](Self::rotate) for that.
    pub random: f32,
}

impl Code {
    /// Upright code at a random position with 3-pixel modules.
    #[must_use]
    pub fn new(symbol: Symbol) -> Self {
        Self {
            symbol,
            at: None,
            module_px: 3.0,
            rotate: 0.0,
            tilt: None,
            distance: 2.5,
            curve: None,
            warp: None,
            crumple: None,
            mirror: false,
            invert: false,
            foreground: [0, 0, 0],
            background: Some([255, 255, 255]),
            contrast: None,
            print_growth: None,
            human_readable: false,
            guard_bars: None,
            asterisks: false,
            quiet_zone: None,
            bar_height: None,
            damage: None,
            damage_kind: Damage::default(),
            occluders: None,
            occluder_kind: Occluder::default(),
            occluder_size: 1.0,
            occluder_at: None,
            halftone: 0.0,
            screen: 0.0,
            shine: None,
            grain: 0.0,
            rough_edges: 0.0,
            fade: 0.0,
            bottle: None,
            off_canvas: 0.0,
            random: 0.0,
        }
    }

    /// Centre the code at (`x`, `y`) pixels.
    #[must_use]
    pub fn at(mut self, x: f32, y: f32) -> Self {
        self.at = Some((x, y));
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
        self.rotate = degrees;
        self
    }

    /// Perspective tilt in degrees (yaw, pitch).
    #[must_use]
    pub fn tilt(mut self, yaw: f32, pitch: f32) -> Self {
        self.tilt = Some((yaw, pitch));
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
        self.curve = Some(degrees);
        self
    }

    /// Paper warp amplitude in modules.
    #[must_use]
    pub fn warp(mut self, modules: f32) -> Self {
        self.warp = Some(modules);
        self
    }

    /// Crumpled paper with folds of about this height scale in modules.
    #[must_use]
    pub fn crumple(mut self, modules: f32) -> Self {
        self.crumple = Some(modules);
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
        self.contrast = Some(contrast);
        self
    }

    /// Print gain (positive) or loss (negative) in modules.
    #[must_use]
    pub fn print_growth(mut self, modules: f32) -> Self {
        self.print_growth = Some(modules);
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
        self.damage = Some(share);
        self
    }

    /// What the damage looks like.
    #[must_use]
    pub fn damage_kind(mut self, kind: Damage) -> Self {
        self.damage_kind = kind;
        self
    }

    /// Put `count` occluders in front of the code.
    #[must_use]
    pub fn occluders(mut self, count: u8) -> Self {
        self.occluders = Some(count);
        self
    }

    /// What covers the code.
    #[must_use]
    pub fn occluder_kind(mut self, kind: Occluder) -> Self {
        self.occluder_kind = kind;
        self
    }

    /// Size factor of the occluders.
    #[must_use]
    pub fn occluder_size(mut self, factor: f32) -> Self {
        self.occluder_size = factor;
        self
    }

    /// Place the occluders at these shares of the symbol.
    #[must_use]
    pub fn occluder_at(mut self, x: f32, y: f32) -> Self {
        self.occluder_at = Some((x, y));
        self
    }

    /// Halftone screen with this period in modules.
    #[must_use]
    pub fn halftone(mut self, period_modules: f32) -> Self {
        self.halftone = period_modules;
        self
    }

    /// Show on a display with this pixel pitch in modules.
    #[must_use]
    pub fn screen(mut self, pitch_modules: f32) -> Self {
        self.screen = pitch_modules;
        self
    }

    /// Glossy surface with a specular stripe of this strength (0-1).
    #[must_use]
    pub fn shine(mut self, strength: f32) -> Self {
        self.shine = Some(strength);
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

    /// Draw the bottle of a curved label in this color (RGB).
    #[must_use]
    pub fn bottle(mut self, color: [u8; 3]) -> Self {
        self.bottle = Some(color);
        self
    }

    /// Let a randomly placed code reach this share (0-1) off the canvas.
    #[must_use]
    pub fn off_canvas(mut self, share: f32) -> Self {
        self.off_canvas = share;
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
/// illumination, chromatic aberration, defocus, Gaussian blur, motion blur,
/// down-and-up sampling, noise, impulse noise, white balance, gamma,
/// JPEG-like compression. Every field defaults to off; start from
/// [`Effects::default`] and set the ones you need. Ranges are inclusive;
/// [`Scene::render`] rejects values outside them.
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
    /// White balance error, 0-1: a warm or cool cast with a green or magenta
    /// tint (color scenes only).
    pub white_balance: f32,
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
        Ok(Self {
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
            chromatic,
            white_balance,
        })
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
    /// Output RGBA instead of gray.
    pub color: bool,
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
            color: false,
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
        check::background(&self.background)?;
        check::effects(&self.effects)?;
        for code in &self.codes {
            check::code(code)?;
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
                let base = root.fork(100 + i as u64);
                Prepared::new(code, &base, channels).map(|p| (p, base))
            })
            .collect::<Result<Vec<_>>>()?;
        // Codes at explicit positions first, so random ones keep clear of them
        // whatever their order in the scene.
        let mut placed: Vec<Option<(f32, f32, f32, f32)>> = vec![None; self.codes.len()];
        for explicit in [true, false] {
            for (i, (code, (p, base))) in self.codes.iter().zip(&mut prepared).enumerate() {
                if code.at.is_some() != explicit {
                    continue;
                }
                let taken: Vec<_> = placed.iter().flatten().copied().collect();
                let mut rng = base.fork(stream::PLACE);
                let area = p.symbol_area();
                p.mapping = place(p.mapping.clone(), code, area, &taken, self, &mut rng)?;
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
        filters::illuminate(
            &mut img,
            e.gradient,
            e.vignette,
            e.shadow,
            e.glare,
            &mut root.fork(2),
        );
        filters::chromatic(&mut img, e.chromatic);
        filters::defocus(&mut img, e.defocus);
        filters::gaussian(&mut img, e.blur);
        filters::motion(&mut img, e.motion_blur, e.motion_angle.to_radians());
        filters::resample(&mut img, e.downsample);
        // Noise, color and compression work on straight color.
        img.unpremultiply();
        filters::noise(&mut img, e.noise, e.shot_noise, &mut root.fork(4));
        filters::salt_pepper(&mut img, e.salt_pepper, &mut root.fork(5));
        filters::white_balance(&mut img, e.white_balance, &mut root.fork(6));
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

/// Random streams of one code, forked from the code's own generator.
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
    pub const DAMAGE: u64 = 20;
    pub const WARP: u64 = 21;
    pub const CRUMPLE: u64 = 22;
    pub const OCCLUDERS: u64 = 23;
    pub const PLACE: u64 = 24;
    pub const BOTTLE: u64 = 25;
    pub const GRAIN: u64 = 26;
    pub const ROUGH: u64 = 27;
    pub const FADE: u64 = 28;
    pub const SHINE: u64 = 0x5348_494E;
}

/// Darkening of a matte cylinder where it turns away: the share of light lost
/// at 90 degrees.
const SIDE_SHADE: f32 = 0.3;

/// The bottle around a curved label: a body of the label's radius from row
/// `body.0` to `body.1` (label modules), a shoulder narrowing to the neck, and
/// a cap.
#[derive(Clone, Copy, Debug)]
struct Bottle {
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

impl Bottle {
    /// Cap colors: white, black, red, blue, gold, green.
    const CAPS: [[u8; 3]; 6] = [
        [235, 235, 230],
        [25, 25, 28],
        [190, 30, 35],
        [30, 70, 160],
        [200, 160, 60],
        [40, 120, 60],
    ];

    fn new(color: [f32; 3], radius: f32, height: f32, channels: usize, rng: &mut Rng) -> Self {
        let cap = Self::CAPS[rng.below(Self::CAPS.len())];
        Self {
            color,
            cap: background::color(cap, channels),
            radius,
            body: (
                -radius * rng.range(0.1, 0.7),
                height + radius * rng.range(0.3, 1.8),
            ),
            shoulder: radius * rng.range(0.4, 1.0),
            neck: rng.range(0.3, 0.45),
            neck_len: radius * rng.range(0.3, 0.9),
            cap_len: radius * rng.range(0.25, 0.45),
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
    /// Opacity of full ink over the scene (the contrast without a label).
    ink_alpha: f32,
    label: Option<[f32; 3]>,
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
    /// The bottle, on a curved label only.
    bottle: Option<Bottle>,
}

impl Prepared {
    #[allow(clippy::too_many_lines)] // resolves every per-code option in one pass
    fn new(code: &Code, base: &Rng, channels: usize) -> Result<Self> {
        let s = code.random;
        // Random draws an unset option: with chance `p`, `at` plus a value in
        // `lo..hi` scaled by the strength. Each option draws from its own
        // stream whether or not it is used.
        let fill = |value: Option<f32>, at: f32, tag: u64, p: f32, lo: f32, hi: f32| {
            let mut r = base.fork(tag);
            let on = r.chance(p);
            let d = r.range(lo, hi) * s;
            value.unwrap_or(if s > 0.0 && on { at + d } else { at })
        };
        let (yaw, pitch) = (code.tilt.map(|t| t.0), code.tilt.map(|t| t.1));
        let tilt = (
            fill(yaw, 0.0, stream::YAW, 0.7, -40.0, 40.0),
            fill(pitch, 0.0, stream::PITCH, 0.7, -40.0, 40.0),
        );
        let curve = fill(code.curve, 0.0, stream::CURVATURE, 0.3, 0.0, 60.0);
        let warp = fill(code.warp, 0.0, stream::WARP_AMOUNT, 0.3, 0.0, 1.5);
        let crumple = fill(code.crumple, 0.0, stream::CRUMPLE_AMOUNT, 0.15, 0.3, 2.0);
        let contrast = fill(code.contrast, 1.0, stream::CONTRAST, 0.5, -0.6, 0.0);
        let growth = fill(code.print_growth, 0.0, stream::GROWTH, 0.5, -0.25, 0.25);
        let damage = fill(code.damage, 0.0, stream::DAMAGE_AMOUNT, 0.2, 0.0, 0.06);
        let occluders =
            usize::from(code.occluders.unwrap_or_else(|| {
                u8::from(s > 0.0 && base.fork(stream::OCCLUSIONS).chance(0.15))
            }));

        let symbol = &code.symbol;
        let art = hrt::art(
            symbol,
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
        let mut lookup = match art.bars {
            Some(m) => Lookup::Grid(m),
            None => Lookup::Shape(symbol.clone()),
        };
        let symbol_size = art.size;
        let mut probes = module_probes(symbol, &lookup, symbol_size, art.full_from);
        let offset = (f32::from(qz.left), f32::from(qz.top));
        let size = (
            offset.0 + symbol_size.0 + f32::from(qz.right),
            offset.1 + symbol_size.1 + f32::from(qz.bottom),
        );
        let symbol_x = if code.mirror {
            size.0 - offset.0 - symbol_size.0
        } else {
            offset.0
        };
        let mut marks = Vec::new();
        if damage > 0.0 {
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
                let threshold = (f64::from(damage) * 16_777_216.0) as u64;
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
                    damage,
                    (symbol_x, offset.1, symbol_size.0, symbol_size.1),
                    size,
                    &mut rng,
                );
            }
        }
        let shape = |tilt: (f32, f32), curve: f32, warp: f32, crumple: f32| Shape {
            rotation: 0.0,
            tilt: (tilt.0.to_radians(), tilt.1.to_radians()),
            distance: code.distance,
            curvature: curve.to_radians(),
            warp,
            crumple,
        };
        let flat = |sh: &Shape| Mapping::new(size, sh, &mut Rng::new(0), &mut Rng::new(0));
        // Yaw and pitch together (and yaw on a bottle) also turn the label's
        // middle row; undo what the random part adds, so that random never
        // rotates.
        let set = (code.tilt.unwrap_or_default(), code.curve.unwrap_or(0.0));
        let roll = flat(&shape(tilt, curve, 0.0, 0.0)).roll()
            - flat(&shape(set.0, set.1, 0.0, 0.0)).roll();
        let mut mapping = Mapping::new(
            size,
            &shape(tilt, curve, warp, crumple),
            &mut base.fork(stream::WARP),
            &mut base.fork(stream::CRUMPLE),
        );
        mapping.set_rotation(code.rotate.to_radians() - roll);
        // Past a tenfold magnification the near edge heads for the camera
        // plane and the projected label stretches without bound.
        if mapping.min_depth() < 0.1 {
            return Err(Error::InvalidOption(
                "tilt is too steep for the camera distance".into(),
            ));
        }
        let mut light = base.fork(stream::SHINE);
        let (on, amount) = (light.chance(0.3), light.range(0.3, 0.9));
        let shine = code
            .shine
            .unwrap_or(if s > 0.0 && on { amount * s } else { 0.0 });
        let span = if mapping.curved() {
            curve.to_radians()
        } else {
            0.5
        };
        let shine = (shine, light.range(-0.6, 0.6) * span, light.range(0.08, 0.2));

        let label = code.background.map(|c| background::color(c, channels));
        let mut ink = background::color(code.foreground, channels);
        if let Some(l) = label {
            for k in 0..3 {
                ink[k] = l[k] + (ink[k] - l[k]) * contrast;
            }
        }
        let ink_alpha = if label.is_some() { 1.0 } else { contrast };
        // The symbol's own (u, v) in modules to label coordinates.
        let to_label = |(u, v): (f32, f32)| {
            let lx = offset.0 + u;
            (if code.mirror { size.0 - lx } else { lx }, offset.1 + v)
        };
        let covers = marks::covers(
            &marks::Occluders {
                kind: code.occluder_kind,
                count: occluders,
                size: code.occluder_size,
                at: code
                    .occluder_at
                    .map(|(x, y)| to_label((x * symbol_size.0, y * symbol_size.1))),
            },
            size,
            channels,
            &mut base.fork(stream::OCCLUDERS),
        );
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
        let fine = code.halftone > 0.0 || code.screen > 0.0 || code.rough_edges > 0.0;
        let samples = if fine || code.module_px < 2.0 {
            4
        } else if code.module_px < 5.0 {
            3
        } else {
            2
        };
        // The classic screen angles of cyan, magenta, yellow and black; gray
        // images print black only.
        let angles = [15.0f32, 75.0, 0.0, 45.0];
        let dirs = angles.map(|a: f32| {
            let (s, c) = a.to_radians().sin_cos();
            (c, s)
        });
        let bottle = code.bottle.zip(mapping.radius()).map(|(c, r)| {
            Bottle::new(
                background::color(c, channels),
                r,
                size.1,
                channels,
                &mut base.fork(stream::BOTTLE),
            )
        });
        Ok(Self {
            mapping,
            lookup,
            text: art.text,
            line: art.line,
            offset,
            symbol_size,
            mirrored: code.mirror,
            inverted: code.invert,
            growth,
            ink,
            ink_alpha,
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
            samples,
            linear,
            probes,
            shine,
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
                1.0 - (SIDE_SHADE + (0.5 - SIDE_SHADE) * strength) * (1.0 - a.cos().max(0.0))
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
            let mut c: [f32; 3] = std::array::from_fn(|k| l[k] + (self.ink[k] - l[k]) * ink);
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
            (c, 1.0 - hole)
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
        let module_px = self
            .mapping
            .min_module(self.symbol_area(), true, !self.linear);
        let element_px =
            module_px * (1.0 - self.growth.abs()).max(0.0) / effects.downsample.max(1.0);
        Truth {
            format: code.symbol.format,
            text: code.symbol.text.clone(),
            printed: self.line.clone(),
            corners,
            outline,
            covered: self.covered,
            module_px,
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

/// Scale the mapping to the requested module size and choose its centre.
fn place(
    mut mapping: Mapping,
    code: &Code,
    area: (f32, f32, f32, f32),
    placed: &[(f32, f32, f32, f32)],
    scene: &Scene,
    rng: &mut Rng,
) -> Result<Mapping> {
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
    mapping.scale = code.module_px / unit;
    let (bx0, by0, bx1, by1) = bounds(&mapping.outline());
    if let Some(c) = code.at {
        // Centre the label's bounding box on the requested point.
        mapping.centre = (c.0 - f32::midpoint(bx0, bx1), c.1 - f32::midpoint(by0, by1));
        return Ok(mapping);
    }
    let (cw, ch) = (scene.width as f32, scene.height as f32);
    let (bw, bh) = (bx1 - bx0, by1 - by0);
    let off = code.off_canvas;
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
                .add(code.at(300.0, 200.0).module_px(3.0))
                .render()
                .unwrap();
            (sample.image, sample.codes[0].clone())
        };
        let (plain_image, plain) = place(Code::new(ean.clone()).guard_bars(false));
        let (image, text) = place(Code::new(ean).human_readable());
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
            .add(Code::new(block(10)).random(1.0))
            .effects(Effects::random(4, 1.0).unwrap());
        let (a, b) = (scene.render().unwrap(), scene.render().unwrap());
        assert_eq!(a, b);
        assert_ne!(a.image, scene.clone().seed(10).render().unwrap().image);
    }

    #[test]
    fn random_never_rotates() {
        // Angle of the line through the middles of the left and right edges.
        let angle = |code: Code, seed: u64| {
            let sample = Scene::new(500, 500)
                .seed(seed)
                .add(code.at(250.0, 250.0).module_px(4.0))
                .render()
                .unwrap();
            let [tl, tr, br, bl] = sample.codes[0].corners;
            (tr.1 + br.1 - tl.1 - bl.1)
                .atan2(tr.0 + br.0 - tl.0 - bl.0)
                .to_degrees()
        };
        for seed in 0..40 {
            let a = angle(Code::new(block(20)).random(1.0), seed);
            assert!(a.abs() < 6.0, "seed {seed}: {a}");
            let a = angle(Code::new(block(20)).random(1.0).rotate(90.0), seed);
            assert!((a - 90.0).abs() < 6.0, "seed {seed}: {a}");
        }
    }

    #[test]
    fn transparent_background_has_alpha() {
        let render = |code: Code| {
            Scene::new(200, 200)
                .background(Background::Transparent)
                .add(code.at(100.0, 100.0).module_px(4.0).quiet_zone(2))
                .render()
                .unwrap()
        };
        // (x, y) -> [r, g, b, a]
        let at = |s: &Sample, x: usize, y: usize| s.image.data[(y * 200 + x) * 4..][..4].to_vec();
        let labelled = render(Code::new(block(10)));
        assert_eq!(labelled.image.channels, 4);
        assert_eq!(at(&labelled, 5, 5), [255, 255, 255, 0]);
        assert_eq!(at(&labelled, 100, 100), [0, 0, 0, 255]);
        // The quiet zone is the opaque label, unless ink is printed straight
        // onto the scene.
        assert_eq!(at(&labelled, 100, 76), [255; 4]);
        let bare = render(Code::new(block(10)).transparent());
        assert_eq!(at(&bare, 100, 76)[3], 0);
        assert_eq!(at(&bare, 100, 100), [0, 0, 0, 255]);
        // Readability sees through to white paper.
        let mut stripes = BitMatrix::new(10, 10);
        for (i, m) in stripes.modules.iter_mut().enumerate() {
            *m = i % 2 == 0;
        }
        let stripes = Symbol::new(Format::QrCode, SymbolKind::Matrix(stripes), String::new());
        let margin = render(Code::new(stripes).transparent()).codes[0].margin;
        assert!(margin > 0.9, "{margin}");
        // Anti-aliased edges keep the ink color and only fade out.
        let turned = render(Code::new(block(10)).transparent().rotate(20.0));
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
            .background(Background::Solid([0, 0, 0]))
            .add(
                Code::new(symbol)
                    .at(200.0, 150.0)
                    .module_px(5.0)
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

    /// Prepared code for `seed`, as `Scene::render` makes it for code 0.
    fn prepare(code: &Code, seed: u64) -> Prepared {
        Prepared::new(code, &Rng::new(mix(seed)).fork(100), 1).unwrap()
    }

    #[test]
    fn features_draw_from_their_own_streams() {
        let qr = || Code::new(block(21)).module_px(3.0);
        for seed in 0..10 {
            // Occluders stay where they were when damage, warp or crumple is
            // added, and damage when occluders, warp or halftone are added.
            let covers = |c: Code| format!("{:?}", prepare(&c.occluders(3), seed).covers);
            let marks = |c: Code| format!("{:?}", prepare(&c.damage(0.05), seed).marks);
            let waves = |c: Code| format!("{:?}", prepare(&c.warp(1.0), seed).mapping.waves);
            assert_eq!(
                covers(qr()),
                covers(qr().damage(0.1).warp(1.0).crumple(1.0))
            );
            assert_eq!(
                marks(qr()),
                marks(qr().occluders(4).warp(1.0).halftone(0.7))
            );
            assert_eq!(
                waves(qr()),
                waves(qr().crumple(1.0).damage(0.1).occluders(2))
            );
            // Random placement ignores the print options.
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
                corners(
                    qr().damage(0.1)
                        .occluders(3)
                        .contrast(0.6)
                        .print_growth(0.2)
                        .halftone(0.7)
                )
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
                .background(Background::Solid([128, 128, 128]))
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
                Code::new(block(10))
                    .at(50.0, 50.0)
                    .module_px(4.0)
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
                    color: [180, 180, 180],
                    amount: 0.5,
                })
                .add(
                    code.at(80.0, 80.0)
                        .module_px(4.0)
                        .quiet_zone(3)
                        .transparent(),
                )
                .render()
                .unwrap()
                .image
                .data
        };
        let (solid, screened) = (
            render(Code::new(block(10)).contrast(0.5)),
            render(Code::new(block(10)).contrast(0.5).halftone(0.7)),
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
            .add(Code::new(block(20)).at(0.0, 50.0).module_px(3.0))
            .render()
            .unwrap();
        let v = sample.codes[0].visible;
        assert!((0.4..0.6).contains(&v), "{v}");
        assert!(sample.codes[0].margin < 0.0);

        let visible = |off: f32| -> Vec<f32> {
            (0..30)
                .map(|seed| {
                    Scene::new(200, 200)
                        .seed(seed)
                        .add(Code::new(block(20)).module_px(3.0).off_canvas(off))
                        .render()
                        .unwrap()
                        .codes[0]
                        .visible
                })
                .collect()
        };
        assert!(visible(0.0).iter().all(|&v| v >= 1.0));
        let cut = visible(0.5);
        assert!(cut.iter().any(|&v| v < 0.9), "{cut:?}");
        assert!(cut.iter().all(|&v| v > 0.2), "{cut:?}");
    }

    #[test]
    fn random_keeps_explicit_values() {
        let mut filled = 0;
        for seed in 0..30 {
            let set = prepare(
                &Code::new(block(10))
                    .random(1.0)
                    .transparent()
                    .contrast(0.7)
                    .print_growth(0.1),
                seed,
            );
            assert!((set.ink_alpha - 0.7).abs() < 1e-6, "{}", set.ink_alpha);
            assert!((set.growth - 0.1).abs() < 1e-6, "{}", set.growth);
            let free = prepare(&Code::new(block(10)).random(1.0).transparent(), seed);
            filled += usize::from(free.growth.abs() > 0.0 || free.ink_alpha < 1.0);
        }
        assert!(filled > 10, "{filled}");
    }

    #[test]
    fn bottle_narrows_to_a_neck_and_cap() {
        for seed in 0..20 {
            let b = Bottle::new([0.0; 3], 50.0, 30.0, 3, &mut Rng::new(seed));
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
            Code::new(checker(15))
                .curve(50.0)
                .bottle([40, 90, 50])
                .shine(0.5),
            Code::new(checker(15)).screen(0.3),
            Code::new(checker(15)).crumple(1.5),
        ] {
            let sample = Scene::new(200, 200)
                .seed(1)
                .color()
                .add(code.at(100.0, 100.0).module_px(4.0))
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
    fn code_options_outside_their_range_are_rejected() {
        let base = || Code::new(block(10)).at(100.0, 100.0);
        let bad: [(&str, Code); 24] = [
            ("module_px", base().module_px(0.0)),
            ("module_px", base().module_px(f32::NAN)),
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
            ("occluders", base().occluders(21)),
            ("occluder_size", base().occluder_size(0.0)),
            ("occluder_at", base().occluder_at(9.0, 0.0)),
            ("halftone", base().halftone(-1.0)),
            ("screen", base().screen(f32::NAN)),
            ("shine", base().shine(2.0)),
            ("grain", base().grain(1.5)),
            ("rough_edges", base().rough_edges(-0.5)),
            ("fade", base().fade(f32::NAN)),
        ];
        for (name, code) in bad {
            invalid(&Scene::new(200, 200).add(code), name);
        }
        invalid(
            &Scene::new(200, 200).add(base().off_canvas(2.0)),
            "off_canvas",
        );
        invalid(&Scene::new(200, 200).add(base().random(-1.0)), "random");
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
                color: [0; 3],
                amount: f32::NAN,
            }),
            "amount",
        );
    }

    #[test]
    fn effects_outside_their_range_are_rejected() {
        type Set = fn(&mut Effects);
        let bad: [(&str, Set); 17] = [
            ("noise", |e| e.noise = f32::NAN),
            ("noise", |e| e.noise = 300.0),
            ("blur", |e| e.blur = -3.0),
            ("defocus", |e| e.defocus = f32::INFINITY),
            ("motion_blur", |e| e.motion_blur = 201.0),
            ("motion_angle", |e| e.motion_angle = f32::NAN),
            ("downsample", |e| e.downsample = 0.5),
            ("gamma", |e| e.gamma = -1.0),
            ("gradient", |e| e.gradient = 1.5),
            ("vignette", |e| e.vignette = -0.1),
            ("shadow", |e| e.shadow = 2.0),
            ("glare", |e| e.glare = f32::NAN),
            ("shot_noise", |e| e.shot_noise = -1.0),
            ("salt_pepper", |e| e.salt_pepper = 5.0),
            ("jpeg_quality", |e| e.jpeg_quality = 101),
            ("chromatic", |e| e.chromatic = 51.0),
            ("white_balance", |e| e.white_balance = 1.1),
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

    #[test]
    fn random_keeps_explicit_defaults() {
        let code = Code::new(block(10))
            .transparent()
            .tilt(0.0, 0.0)
            .curve(0.0)
            .warp(0.0)
            .crumple(0.0)
            .contrast(1.0)
            .print_growth(0.0)
            .damage(0.0)
            .occluders(0)
            .shine(0.0)
            .random(1.0);
        for seed in 0..100 {
            let p = prepare(&code, seed);
            let plain = prepare(&Code::new(block(10)).transparent(), seed);
            assert!(p.marks.is_empty() && p.covers.is_empty(), "seed {seed}");
            assert!(p.mapping.waves.is_empty() && p.mapping.creases.is_empty());
            assert!(!p.mapping.curved());
            assert_eq!(
                (
                    p.ink_alpha.to_bits(),
                    p.growth.to_bits(),
                    p.shine.0.to_bits()
                ),
                (1f32.to_bits(), 0, 0)
            );
            assert_eq!(p.mapping.outline(), plain.mapping.outline(), "seed {seed}");
        }
    }

    /// One 200x200 render of a 20-module block at 5 pixels per module.
    fn centred(code: Code) -> Sample {
        Scene::new(200, 200)
            .seed(5)
            .add(code.at(100.0, 100.0).module_px(5.0))
            .render()
            .unwrap()
    }

    #[test]
    fn halftone_screens_pure_black() {
        let plain = centred(Code::new(block(20)));
        for code in [
            Code::new(block(20)).halftone(1.0),
            Code::new(block(20)).halftone(1.0).transparent(),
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
            .color()
            .add(
                Code::new(block(20))
                    .at(100.0, 100.0)
                    .module_px(5.0)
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
                .add(code.at(200.0, 150.0).module_px(2.0))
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
                let base = || Code::new(ean.clone()).occluders(1).occluder_kind(kind);
                // Large and centred on the symbol: reaches into it.
                let hit = run(base().occluder_size(2.0).occluder_at(0.5, 0.5), seed);
                // Small and far away: misses it.
                let miss = run(base().occluder_size(0.3).occluder_at(0.5, -2.5), seed);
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
            Code::new(ean)
                .bar_height(60)
                .occluders(1)
                .occluder_kind(Occluder::Finger)
                .occluder_size(0.5)
                .occluder_at(0.5, 0.8),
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
        let flat = centred(Code::new(block(20)).rotate(20.0).tilt(20.0, 10.0));
        assert!(off_chord(&flat.codes[0]) < 0.01);
        let curved = centred(Code::new(block(20)).curve(60.0).tilt(0.0, 25.0));
        assert!(
            off_chord(&curved.codes[0]) > 3.0,
            "{}",
            off_chord(&curved.codes[0])
        );
    }

    #[test]
    fn paper_options_change_the_print() {
        let plain = centred(Code::new(checker(20)));
        for code in [
            Code::new(checker(20)).grain(0.6),
            Code::new(checker(20)).rough_edges(0.6),
            Code::new(checker(20)).fade(0.6),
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
        assert!(darker(&centred(Code::new(checker(20)).grain(1.0))));
        assert!(lighter(&centred(Code::new(checker(20)).fade(1.0))));
        let rough = centred(Code::new(block(20)).rough_edges(1.0));
        assert_eq!(rough.image.data[100 * 200 + 100], 0);
    }

    #[test]
    fn paper_streams_are_independent() {
        let print = |code: Code, at: (f32, f32)| prepare(&code, 3).print(at).0[0];
        let qr = || Code::new(block(21));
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
            let base = || Code::new(block(21)).occluders(2).damage(0.05).warp(1.0);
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
