//! Raster output at an exact size in pixels per module.
//!
//! Edges that fall inside a pixel are drawn with the exact covered area, so a
//! fractional module size such as 2.5 gives alternating 2- and 3-pixel modules
//! blended at the boundaries rather than a rounded, uneven pattern.

// Rendering converts between module coordinates in `f32` and pixel indices; sizes stay
// far below 2^24 and the rounded values are clamped or bounds-checked.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use crate::hrt::{self, Art};
use crate::style::{self, Style};
use crate::style_draw::{self, Colors};
use crate::symbol::{BitMatrix, QuietZone, Symbol, SymbolKind};
use crate::{Error, Result};

/// 8-bit image, row-major without padding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// 1 (gray) or 4 (RGBA).
    pub channels: usize,
    /// `width * height * channels` bytes.
    pub data: Vec<u8>,
}

impl Image {
    /// The image as a PNG file (gray or RGBA, 8 bits per channel). `dpi`, such
    /// as [`RenderOptions::dpi`], is noted in the file for printing.
    #[must_use]
    pub fn to_png(&self, dpi: Option<f32>) -> Vec<u8> {
        crate::png::png(self, dpi)
    }

    /// The image composited over an opaque `background`, with alpha 255.
    ///
    /// The reader ignores alpha, so a transparent render (a code on a
    /// transparent augment background, or a [`RenderOptions::background`]
    /// with alpha below 255) reads as whatever
    /// its color channels hold. Flatten it first to see it as it would look on
    /// paper or a screen. Gray images have no alpha and are returned as they
    /// are.
    #[must_use]
    pub fn flatten(&self, background: [u8; 3]) -> Image {
        let mut out = self.clone();
        if self.channels != 4 {
            return out;
        }
        for p in out.data.as_chunks_mut::<4>().0 {
            let a = u32::from(p[3]);
            for (v, &b) in p[..3].iter_mut().zip(&background) {
                let mixed = (u32::from(*v) * a + u32::from(b) * (255 - a) + 127) / 255;
                *v = u8::try_from(mixed).unwrap_or(u8::MAX);
            }
            p[3] = 255;
        }
        out
    }
}

/// Largest side of an image in pixels, like scene canvases: a large symbol at
/// a large module size would otherwise abort on allocation, which WebAssembly
/// cannot recover from.
pub const MAX_SIDE: usize = 16_384;

/// Module size when neither `module_size`, `module_mm`, `width` nor `height`
/// is set.
const DEFAULT_MODULE_SIZE: f32 = 4.0;

/// Millimetres in an inch, for [`RenderOptions::module_mm`] and
/// [`RenderOptions::dpi`].
pub const MM_PER_INCH: f32 = 25.4;

/// Pixels of background colour around the finished image, per side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Padding {
    /// Pixels on the left.
    pub left: u32,
    /// Pixels on the right.
    pub right: u32,
    /// Pixels at the top.
    pub top: u32,
    /// Pixels at the bottom.
    pub bottom: u32,
}

impl Padding {
    /// The same number of pixels on every side.
    #[must_use]
    pub const fn uniform(pixels: u32) -> Self {
        Self {
            left: pixels,
            right: pixels,
            top: pixels,
            bottom: pixels,
        }
    }

    /// Whether there is no padding.
    #[must_use]
    pub const fn is_none(&self) -> bool {
        self.left == 0 && self.right == 0 && self.top == 0 && self.bottom == 0
    }

    /// Pixels added to the width and to the height.
    fn extra(&self) -> (usize, usize) {
        (
            self.left as usize + self.right as usize,
            self.top as usize + self.bottom as usize,
        )
    }
}

/// Render settings. Start from [`RenderOptions::default`] and set the fields
/// you need.
///
/// The size of the image comes from one of four places: nothing (4 pixels per
/// module), [`module_size`](Self::module_size), a physical size
/// ([`module_mm`](Self::module_mm) at [`dpi`](Self::dpi)), or
/// [`width`](Self::width) and/or [`height`](Self::height). Setting two of
/// these, or `width` or `height` together with `bar_height`, is an
/// [`Error::InvalidOption`].
///
/// With `width` and `height` the image has exactly that size in pixels, after
/// rotation and including the [`padding`](Self::padding); the area the symbol
/// does not cover is background colour. A
/// linear symbol drawn upright or turned by a multiple of 90 degrees fills the
/// image: its bars take the width, and the bar height fills what the text and
/// guard bars leave over. Any other symbol (and any other angle) is drawn as
/// large as fits with square modules, centred in the image. A module is never
/// smaller than 1 pixel; a request that needs it to be is an error, so a
/// linear symbol in a tall narrow image has to be rotated by 90 degrees.
///
/// [`Error::InvalidOption`]: crate::Error::InvalidOption
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RenderOptions {
    /// Pixels per module (the narrowest bar, or one matrix cell); `None` is 4.
    /// Fractional values are allowed; edges are anti-aliased by exact area
    /// coverage. Must be finite and above 0.
    pub module_size: Option<f32>,
    /// Physical size of a module in millimetres, finite and above 0. Needs
    /// [`dpi`](Self::dpi) and sets the module size to `module_mm / 25.4 * dpi`
    /// pixels. An error together with `module_size`, `width` or `height`.
    pub module_mm: Option<f32>,
    /// Resolution in pixels per inch, finite and above 0; needs
    /// [`module_mm`](Self::module_mm). With the SVG output the document gets
    /// the matching physical width and height in millimetres.
    pub dpi: Option<f32>,
    /// Pixels of background colour around the finished image: outside the
    /// quiet zone (which is in modules) and after rotation, so `left` is the
    /// left of the image. `width` and `height` include it. Default none.
    pub padding: Padding,
    /// Quiet zone in modules; `None` uses the symbol's recommended one.
    pub quiet_zone: Option<QuietZone>,
    /// Bar height in modules for linear symbols, finite and above 0; `None`
    /// keeps the default. Fractional heights are drawn exactly.
    pub bar_height: Option<f32>,
    /// Exact width of the image in pixels after rotation. With only `width`
    /// set, the module size follows from it and the height follows the
    /// aspect ratio.
    pub width: Option<u32>,
    /// Exact height of the image in pixels after rotation; see
    /// [`width`](Self::width).
    pub height: Option<u32>,
    /// With `width` or `height`: use a whole number of pixels per module
    /// (rounded down, when that is at least 1) so that every module edge falls
    /// on a pixel. The symbol then often does not fill the image and is
    /// centred on background.
    pub snap: bool,
    /// Print the symbol's [`printed`](Symbol::printed) line in the built-in
    /// font: retail digits in their places around the guard bars, add-on
    /// digits above the add-on, otherwise one line centred below. Matrix
    /// codes have no line.
    pub human_readable: bool,
    /// Let the guard bars of EAN and UPC symbols (and the first and last
    /// characters' bars of UPC-A) reach 5 modules below the others. `None`
    /// lets them reach down, as the GS1 General Specifications require. Other symbols
    /// have no guard bars.
    pub guard_bars: Option<bool>,
    /// Print the start and stop asterisks around a Code 39 line.
    pub asterisks: bool,
    /// Dark color (RGBA).
    pub foreground: [u8; 4],
    /// Light color (RGBA), also used for the quiet zone.
    pub background: [u8; 4],
    /// Clockwise rotation in degrees (finite). Without `width` and `height`
    /// the canvas grows to the bounding box of the rotated symbol and quiet
    /// zone; the corners use `background`. Multiples of 90 are exact pixel
    /// rotations.
    pub rotate: f32,
    /// Look of a QR Code: module and eye shapes, eye color and logo. The
    /// default draws the plain code; any other value is an error for every
    /// other format and is checked as described at [`Style`].
    pub style: Style,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            module_size: None,
            module_mm: None,
            dpi: None,
            padding: Padding::default(),
            quiet_zone: None,
            bar_height: None,
            width: None,
            height: None,
            snap: false,
            human_readable: false,
            guard_bars: None,
            asterisks: false,
            foreground: [0, 0, 0, 255],
            background: [255, 255, 255, 255],
            rotate: 0.0,
            style: Style::default(),
        }
    }
}

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::InvalidOption(message.into()))
}

impl RenderOptions {
    /// Pixels per module when `module_size` or `module_mm` with `dpi` set it.
    fn module_px(&self) -> Option<f32> {
        self.module_size.or_else(|| {
            self.module_mm
                .zip(self.dpi)
                .map(|(mm, dpi)| mm / MM_PER_INCH * dpi)
        })
    }

    /// Everything that can be checked without the symbol.
    fn validate(&self) -> Result<()> {
        if let Some(s) = self.module_size
            && !(s.is_finite() && s > 0.0)
        {
            return invalid("module_size must be a finite number above 0");
        }
        for (name, v) in [("module_mm", self.module_mm), ("dpi", self.dpi)] {
            if let Some(v) = v
                && !(v.is_finite() && v > 0.0)
            {
                return invalid(format!("{name} must be a finite number above 0"));
            }
        }
        match (self.module_mm, self.dpi) {
            (Some(_), None) => return invalid("module_mm needs dpi"),
            (None, Some(_)) => return invalid("dpi needs module_mm"),
            (Some(_), Some(_)) => {
                if self.module_px().is_none_or(|s| !(s.is_finite() && s > 0.0)) {
                    return invalid("module_mm at this dpi is not a usable size in pixels");
                }
                for (name, set) in [
                    ("module_size", self.module_size.is_some()),
                    ("width", self.width.is_some()),
                    ("height", self.height.is_some()),
                ] {
                    if set {
                        return invalid(format!(
                            "module_mm and dpi compute the module size; {name} cannot be set as well"
                        ));
                    }
                }
            }
            (None, None) => {}
        }
        let pad = self.padding;
        for (name, v) in [
            ("left", pad.left),
            ("right", pad.right),
            ("top", pad.top),
            ("bottom", pad.bottom),
        ] {
            if v as usize > MAX_SIDE {
                return invalid(format!("padding {name} is limited to {MAX_SIDE} pixels"));
            }
        }
        if !self.rotate.is_finite() {
            return invalid("rotate must be a finite angle in degrees");
        }
        if let Some(h) = self.bar_height
            && !(h.is_finite() && h > 0.0)
        {
            return invalid("bar_height must be a finite number of modules above 0");
        }
        for (name, side) in [("width", self.width), ("height", self.height)] {
            if let Some(v) = side
                && !(1..=MAX_SIDE).contains(&(v as usize))
            {
                return invalid(format!("{name} must be between 1 and {MAX_SIDE} pixels"));
            }
        }
        if self.width.is_some() || self.height.is_some() {
            for (name, set) in [
                ("module_size", self.module_size.is_some()),
                ("bar_height", self.bar_height.is_some()),
            ] {
                if set {
                    return invalid(format!(
                        "width and height compute the size of the image; {name} cannot be set as well"
                    ));
                }
            }
        } else if self.snap {
            return invalid("snap needs width or height");
        }
        Ok(())
    }
}

/// Module grid of a symbol: matrix codes as they are, linear codes as one
/// row repeated for the bar height (rounded down to whole rows, at least
/// one), four-state bars on a grid of whole modules. `MaxiCode` and `DotCode`
/// are not drawn as square cells and return `None`.
#[must_use]
pub fn grid(symbol: &Symbol, bar_height: Option<f32>) -> Option<BitMatrix> {
    match &symbol.kind {
        SymbolKind::Matrix(m) => Some(m.clone()),
        SymbolKind::Linear(l) => {
            let row = l.modules();
            let height = bar_height.map_or(usize::from(l.height).max(1), |h| {
                (h.floor().clamp(1.0, MAX_SIDE as f32)) as usize
            });
            let mut m = BitMatrix::new(row.len(), height);
            for y in 0..height {
                m.modules[y * row.len()..(y + 1) * row.len()].copy_from_slice(&row);
            }
            Some(m)
        }
        SymbolKind::FourState(f) => {
            let pitch = usize::from(f.pitch);
            let width = (f.bars.len().max(1) - 1) * pitch + 1;
            let mut m = BitMatrix::new(width, usize::from(f.height));
            for (i, &bar) in f.bars.iter().enumerate() {
                let (top, bottom) = f.extent(bar);
                for y in top..bottom {
                    m.set(i * pitch, usize::from(y), true);
                }
            }
            Some(m)
        }
        SymbolKind::Hexagonal(_) | SymbolKind::Dots(_) => None,
    }
}

/// From the symbol to the edges of the image, in modules: the quiet zone,
/// widened where the human-readable text or guard bars of `options` need the
/// room. The image is `margin.left + symbol width + margin.right` modules
/// wide and, with `bar_height` for the symbol height, as high accordingly;
/// the symbol starts `margin.left`, `margin.top` modules in.
///
/// # Errors
///
/// [`Error::InvalidOption`] for the options [`gray`] rejects.
pub fn margins(symbol: &Symbol, options: &RenderOptions) -> Result<QuietZone> {
    Ok(layout(symbol, options)?.art.margin)
}

/// Where everything goes: the module size, the drawing and the canvas it
/// stands on. Raster and SVG output are both made from it, which keeps their
/// sizes the same.
pub(crate) struct Layout {
    pub art: Art,
    /// Pixels per module.
    pub s: f32,
    /// Size in pixels of the rotated drawing, without the padding.
    pub image: (usize, usize),
    /// Padding around it.
    pub pad: Padding,
    /// Clockwise rotation in degrees: a multiple of 90 in `[0, 360)` when the
    /// image is turned in quarters, else the normalized angle.
    pub turn: f32,
    /// Number of quarter turns, `None` for any other angle.
    pub quarters: Option<u8>,
    /// Canvas the drawing stands on before it is turned: for quarter turns
    /// the image turned back, else the size of the drawing.
    pub pivot: (f32, f32),
    /// Top-left corner of the drawing on that canvas, in pixels. Zero unless
    /// `width` and `height` leave room around the symbol.
    pub offset: (f32, f32),
}

/// Image size, module size and drawing for `options`.
pub(crate) fn layout(symbol: &Symbol, options: &RenderOptions) -> Result<Layout> {
    options.validate()?;
    style::plan(symbol, options)?;
    let rotation = options.rotate.rem_euclid(360.0);
    let nearest = (rotation / 90.0).round();
    let quarters = ((rotation - nearest * 90.0).abs() < 1e-3).then_some(nearest as u8 % 4);
    let turn = quarters.map_or(rotation, |q| f32::from(q) * 90.0);
    let sideways = quarters.is_some_and(|q| q % 2 == 1);
    let exact = options.width.is_some() || options.height.is_some();
    let (s, image, art) = if exact {
        solve(symbol, options, quarters, rotation)?
    } else {
        let s = options.module_px().unwrap_or(DEFAULT_MODULE_SIZE);
        precheck(symbol, options, s, quarters.is_some())?;
        let art = hrt::art(symbol, options);
        let (mw, mh) = extent(&art);
        let image = if quarters.is_some() {
            let (w, h) = (pixels(mw, s), pixels(mh, s));
            if sideways { (h, w) } else { (w, h) }
        } else {
            let (cw, ch) = rotated_size(mw * s, mh * s, rotation.to_radians());
            (pixels(cw, 1.0), pixels(ch, 1.0))
        };
        (s, image, art)
    };
    let (extra_w, extra_h) = options.padding.extra();
    if image.0 + extra_w > MAX_SIDE || image.1 + extra_h > MAX_SIDE {
        return invalid(format!("images are limited to {MAX_SIDE} pixels a side"));
    }
    let (mw, mh) = extent(&art);
    let content = (mw * s, mh * s);
    let (pivot, offset) = if quarters.is_some() {
        let canvas = if sideways { (image.1, image.0) } else { image };
        let (cw, ch) = (canvas.0 as f32, canvas.1 as f32);
        ((cw, ch), (centre(cw, content.0), centre(ch, content.1)))
    } else {
        (content, (0.0, 0.0))
    };
    Ok(Layout {
        art,
        s,
        image,
        pad: options.padding,
        turn,
        quarters,
        pivot,
        offset,
    })
}

impl Layout {
    /// Size of the finished image: the drawing and its padding.
    pub(crate) fn full(&self) -> (usize, usize) {
        let (w, h) = self.pad.extra();
        (self.image.0 + w, self.image.1 + h)
    }
}

/// Offset of a drawing `content` pixels long on a canvas `canvas` pixels
/// long: centred, on a whole pixel.
fn centre(canvas: f32, content: f32) -> f32 {
    ((canvas - content) / 2.0 + 1e-3).floor().max(0.0)
}

/// The size check that runs before anything is laid out, from the quiet zone
/// alone: text and bars of a symbol that is already too large would allocate.
fn precheck(symbol: &Symbol, options: &RenderOptions, s: f32, quarters: bool) -> Result<()> {
    let qz = options.quiet_zone.unwrap_or(symbol.quiet_zone);
    let height = match (&symbol.kind, options.bar_height) {
        (SymbolKind::Linear(_), Some(h)) => h,
        _ => symbol.height(),
    };
    let w = f32::from(qz.left) + symbol.width() + f32::from(qz.right);
    let h = f32::from(qz.top) + height + f32::from(qz.bottom);
    // A turned image is never wider or taller than w + h.
    let side = if quarters { w.max(h) } else { w + h };
    let (extra_w, extra_h) = options.padding.extra();
    if side * s + extra_w.max(extra_h) as f32 > MAX_SIDE as f32 {
        return invalid(format!("images are limited to {MAX_SIDE} pixels a side"));
    }
    Ok(())
}

/// Module size, image size and drawing for a request with `width` or
/// `height`.
fn solve(
    symbol: &Symbol,
    options: &RenderOptions,
    quarters: Option<u8>,
    rotation: f32,
) -> Result<(f32, (usize, usize), Art)> {
    // The padding is part of the requested size; the drawing gets the rest.
    let (extra_w, extra_h) = options.padding.extra();
    let room = |side: Option<u32>, extra: usize, name: &str| match side {
        Some(v) if v as usize <= extra => invalid(format!(
            "the padding takes {extra} pixels, which leaves no room in a {name} of {v}"
        )),
        Some(v) => Ok(Some(v as usize - extra)),
        None => Ok(None),
    };
    let (width, height) = (
        room(options.width, extra_w, "width")?,
        room(options.height, extra_h, "height")?,
    );
    let sideways = quarters.is_some_and(|q| q % 2 == 1);
    let fill = width.is_some() && height.is_some() && matches!(symbol.kind, SymbolKind::Linear(_));
    if fill && quarters.is_none() {
        return invalid(format!(
            "a linear symbol cannot fill a width and a height when rotated by {rotation} degrees: \
             rotate by a multiple of 90 or set only one of them"
        ));
    }
    let mut art = hrt::art(symbol, options);
    let (mw, mh) = extent(&art);
    // The drawing's bounding box in the image, in modules.
    let (bw, bh) = match quarters {
        Some(_) if sideways => (mh, mw),
        Some(_) => (mw, mh),
        None => rotated_size(mw, mh, rotation.to_radians()),
    };
    let fit = match (width, height) {
        // The bars run along the width (or, turned, the height).
        (Some(w), Some(h)) if fill => (if sideways { h } else { w }) as f32 / mw,
        (Some(w), Some(h)) => (w as f32 / bw).min(h as f32 / bh),
        (Some(w), None) => w as f32 / bw,
        (None, Some(h)) => h as f32 / bh,
        (None, None) => unreachable!("solve is called with a width or a height"),
    };
    let s = if options.snap && fit >= 1.0 {
        fit.floor()
    } else {
        fit
    };
    if s < 1.0 {
        return invalid(format!(
            "the symbol needs {mw} by {mh} modules, which are {s:.2} pixels at the requested size: \
             modules cannot be smaller than 1 pixel. Ask for a larger image{}",
            if fill {
                ", or rotate by 90 degrees to run the bars along the longer side"
            } else {
                ""
            }
        ));
    }
    if fill {
        // Pixels the bars may take: the canvas before turning, less the quiet
        // zone, text and guard bars, which are fixed in modules. A few rounds
        // settle the add-on case, where the digits' room depends on the bars.
        let canvas = if sideways { width } else { height }.unwrap_or_default() as f32;
        for _ in 0..8 {
            let around = extent(&art).1 - art.size.1;
            let bars = canvas / s - around;
            if bars * s < 1.0 {
                return invalid(format!(
                    "the quiet zone, text and guard bars leave {:.2} pixels for the bars; \
                     ask for a larger image or print less",
                    bars * s
                ));
            }
            if (bars - art.size.1).abs() < 1e-4 {
                break;
            }
            art = hrt::art(
                symbol,
                &RenderOptions {
                    bar_height: Some(bars),
                    ..options.clone()
                },
            );
        }
    }
    let image = match (width, height) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, pixels(bh, s)),
        (None, Some(h)) => (pixels(bw, s), h),
        (None, None) => unreachable!("solve is called with a width or a height"),
    };
    Ok((s, image, art))
}

/// Dark coverage (0 = light, 1 = dark) of every pixel, row-major.
///
/// For a styled code this is the plain black-on-white ink of the shaped
/// modules and eyes: `foreground`, `background`, `eye_color` and the `logo` are
/// ignored (the logo's area stays as the code draws it, not covered by the
/// picture), so the result shows the code a reader has to decode.
///
/// # Errors
///
/// [`Error::InvalidOption`] for options that are not finite, positive or in
/// range (see [`RenderOptions`]), and for images above 16384 pixels a side.
pub fn coverage(symbol: &Symbol, options: &RenderOptions) -> Result<(usize, usize, Vec<f32>)> {
    let l = layout(symbol, options)?;
    if let Some(plan) = style::plan(symbol, options)? {
        // The ink of a styled code, eyes included, without the logo.
        let (black, white) = ([0, 0, 0, 255], [255; 4]);
        let colors = Colors {
            fg: black,
            eye: black,
            bg: white,
        };
        let image = style_draw::raster(&plan, &l, &colors, false);
        let cov = image
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| 1.0 - f32::from(p[0]) / 255.0)
            .collect();
        return Ok((image.width, image.height, cov));
    }
    let (w, h, cov) = match l.quarters {
        Some(0) => upright(symbol, &l),
        Some(q) => {
            let (w, h, cov) = upright(symbol, &l);
            quarter_turns(w, h, &cov, q)
        }
        None => rotated(symbol, &l),
    };
    Ok(pad(w, h, cov, l.pad))
}

/// The coverage of a `w` × `h` image inside the padding, which is light.
fn pad(w: usize, h: usize, cov: Vec<f32>, p: Padding) -> (usize, usize, Vec<f32>) {
    if p.is_none() {
        return (w, h, cov);
    }
    let (extra_w, extra_h) = p.extra();
    let (full_w, full_h) = (w + extra_w, h + extra_h);
    let mut out = vec![0.0; full_w * full_h];
    for (y, row) in cov.chunks_exact(w).enumerate() {
        let start = (y + p.top as usize) * full_w + p.left as usize;
        out[start..start + w].copy_from_slice(row);
    }
    (full_w, full_h, out)
}

/// Size of the unrotated drawing in modules, margins included.
pub(crate) fn extent(art: &Art) -> (f32, f32) {
    let m = art.margin;
    (
        f32::from(m.left) + art.size.0 + f32::from(m.right),
        f32::from(m.top) + art.size.1 + f32::from(m.bottom),
    )
}

/// Whether the point (`u`, `v`), in modules from the symbol's corner, is
/// inked.
#[inline]
fn dark(symbol: &Symbol, art: &Art, u: f32, v: f32) -> bool {
    let bar = match &art.bars {
        Some(m) => {
            u >= 0.0
                && v >= 0.0
                && (u as usize) < m.width
                && art
                    .row_at(v)
                    .is_some_and(|y| y < m.height && m.get(u as usize, y))
        }
        None => symbol.dark_at(u, v),
    };
    bar || art.text.iter().any(|run| run.dark(u, v))
}

/// Canvas size of a `w` × `h` rectangle turned by `angle` radians.
pub(crate) fn rotated_size(w: f32, h: f32, angle: f32) -> (f32, f32) {
    let (sin, cos) = angle.sin_cos();
    (w * cos.abs() + h * sin.abs(), w * sin.abs() + h * cos.abs())
}

/// Exact clockwise rotation by `turns` quarter turns.
fn quarter_turns(w: usize, h: usize, cov: &[f32], turns: u8) -> (usize, usize, Vec<f32>) {
    match turns {
        1 => {
            let mut out = Vec::with_capacity(cov.len());
            for y in 0..w {
                out.extend((0..h).map(|x| cov[(h - 1 - x) * w + y]));
            }
            (h, w, out)
        }
        2 => (w, h, cov.iter().rev().copied().collect()),
        3 => {
            let mut out = Vec::with_capacity(cov.len());
            for y in 0..w {
                out.extend((0..h).map(|x| cov[x * w + (w - 1 - y)]));
            }
            (h, w, out)
        }
        _ => (w, h, cov.to_vec()),
    }
}

/// Any other angle: supersample the symbol through the inverse rotation.
fn rotated(symbol: &Symbol, l: &Layout) -> (usize, usize, Vec<f32>) {
    let (art, s) = (&l.art, l.s);
    let (sin, cos) = l.turn.to_radians().sin_cos();
    let (mw, mh) = extent(art);
    let (w, h) = l.image;
    // Module coordinates of pixel-space offsets from the canvas centre.
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let (ox, oy) = (
        mw / 2.0 - f32::from(art.margin.left),
        mh / 2.0 - f32::from(art.margin.top),
    );
    let dark = |dx: f32, dy: f32| {
        let u = (dx * cos + dy * sin) / s + ox;
        let v = (dy * cos - dx * sin) / s + oy;
        dark(symbol, art, u, v)
    };
    let n = supersampling(s).max(4);
    let step = 1.0 / n as f32;
    let mut out = vec![0.0; w * h];
    for (py, row) in out.chunks_mut(w).enumerate() {
        for (px, value) in row.iter_mut().enumerate() {
            let mut count = 0u32;
            for sy in 0..n {
                let dy = py as f32 + (sy as f32 + 0.5) * step - cy;
                for sx in 0..n {
                    let dx = px as f32 + (sx as f32 + 0.5) * step - cx;
                    count += u32::from(dark(dx, dy));
                }
            }
            *value = count as f32 / (n * n) as f32;
        }
    }
    (w, h, out)
}

/// Unrotated coverage on the canvas before turning.
fn upright(symbol: &Symbol, l: &Layout) -> (usize, usize, Vec<f32>) {
    let (art, s) = (&l.art, l.s);
    let (w, h) = (l.pivot.0 as usize, l.pivot.1 as usize);
    let (ox, oy) = l.offset;
    let (left, top) = (f32::from(art.margin.left), f32::from(art.margin.top));
    let mut out = vec![0.0; w * h];
    if let Some(m) = &art.bars {
        add_grid(
            &mut out,
            w,
            m,
            |c| ox + (left + c as f32) * s,
            |r| oy + (top + art.row_edge(r)) * s,
        );
        for run in &art.text {
            add_grid(
                &mut out,
                w,
                &run.bits,
                |c| ox + (left + run.x + c as f32 * run.px) * s,
                |r| oy + (top + run.y + r as f32 * run.py) * s,
            );
        }
        // Text edges that share a pixel with a bar's add up.
        for v in &mut out {
            *v = v.min(1.0);
        }
        return (w, h, out);
    }
    // MaxiCode hexagons and DotCode dots: supersample the exact geometry.
    let n = supersampling(s);
    let step = 1.0 / n as f32;
    for (py, row) in out.chunks_mut(w).enumerate() {
        for (px, value) in row.iter_mut().enumerate() {
            let mut count = 0u32;
            for sy in 0..n {
                for sx in 0..n {
                    let (u, v) = (
                        ((px as f32 + (sx as f32 + 0.5) * step) - ox) / s - left,
                        ((py as f32 + (sy as f32 + 0.5) * step) - oy) / s - top,
                    );
                    count += u32::from(dark(symbol, art, u, v));
                }
            }
            *value = count as f32 / (n * n) as f32;
        }
    }
    (w, h, out)
}

/// Gray image: the luma of the foreground and background colors.
///
/// # Errors
///
/// [`Error::InvalidOption`] as for [`coverage`].
pub fn gray(symbol: &Symbol, options: &RenderOptions) -> Result<Image> {
    if let Some(plan) = style::plan(symbol, options)? {
        // Like the plain gray image: the luma of the colors, alpha ignored.
        let opaque = |c: [u8; 4]| [c[0], c[1], c[2], 255];
        let colors = Colors {
            fg: opaque(options.foreground),
            eye: opaque(plan.eye),
            bg: opaque(options.background),
        };
        let l = layout(symbol, options)?;
        let image = style_draw::raster(&plan, &l, &colors, true);
        let data = image
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| blend(0.0, luma([p[0], p[1], p[2], 255]), 1.0))
            .collect();
        return Ok(Image {
            width: image.width,
            height: image.height,
            channels: 1,
            data,
        });
    }
    let (width, height, cov) = coverage(symbol, options)?;
    let (fg, bg) = (luma(options.foreground), luma(options.background));
    let data = cov.iter().map(|&c| blend(bg, fg, c)).collect();
    Ok(Image {
        width,
        height,
        channels: 1,
        data,
    })
}

/// RGBA image.
///
/// # Errors
///
/// [`Error::InvalidOption`] as for [`coverage`].
pub fn rgba(symbol: &Symbol, options: &RenderOptions) -> Result<Image> {
    if let Some(plan) = style::plan(symbol, options)? {
        let l = layout(symbol, options)?;
        let colors = Colors {
            fg: options.foreground,
            eye: plan.eye,
            bg: options.background,
        };
        return Ok(style_draw::raster(&plan, &l, &colors, true));
    }
    let (width, height, cov) = coverage(symbol, options)?;
    let (fg, bg) = (options.foreground, options.background);
    let mut data = Vec::with_capacity(cov.len() * 4);
    if fg[3] == 255 && bg[3] == 255 {
        for &c in &cov {
            data.extend(std::array::from_fn::<u8, 4, _>(|k| {
                blend(f32::from(bg[k]), f32::from(fg[k]), c)
            }));
        }
    } else {
        for &c in &cov {
            data.extend(over(fg, bg, c));
        }
    }
    Ok(Image {
        width,
        height,
        channels: 4,
        data,
    })
}

/// Ink `fg` covering `coverage` of a pixel over a `bg` pixel: the straight
/// RGBA of an ink layer (opacity `coverage` times its alpha) composited over
/// the background, which a viewer shows the same as the SVG's layers.
fn over(fg: [u8; 4], bg: [u8; 4], coverage: f32) -> [u8; 4] {
    let ink = coverage * f32::from(fg[3]) / 255.0;
    let under = f32::from(bg[3]) / 255.0 * (1.0 - ink);
    let alpha = ink + under;
    if alpha <= 0.0 {
        return [bg[0], bg[1], bg[2], 0];
    }
    let channel = |k: usize| {
        ((f32::from(fg[k]) * ink + f32::from(bg[k]) * under) / alpha)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [
        channel(0),
        channel(1),
        channel(2),
        (alpha * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

pub(crate) fn luma(c: [u8; 4]) -> f32 {
    luma_f([c[0], c[1], c[2]].map(f32::from))
}

/// Rec. 601 luma of an RGB triple.
pub(crate) fn luma_f(c: [f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

#[inline]
fn blend(light: f32, dark: f32, coverage: f32) -> u8 {
    (light + (dark - light) * coverage)
        .round()
        .clamp(0.0, 255.0) as u8
}

pub(crate) fn pixels(modules: f32, module_size: f32) -> usize {
    (modules * module_size - 1e-3).ceil().max(1.0) as usize
}

fn supersampling(module_size: f32) -> usize {
    (8.0 / module_size).ceil().clamp(3.0, 8.0) as usize
}

/// Per output pixel along one axis: first cell it overlaps and the area
/// weight of each cell it overlaps (weights sum to one inside the grid).
struct AxisWeights {
    first: Vec<usize>,
    offsets: Vec<usize>,
    weights: Vec<f32>,
}

/// `edge(c)` is the pixel coordinate where cell `c` starts (`edge(cells)`
/// where the last one ends), increasing.
fn axis_weights(pixels: usize, cells: usize, edge: &impl Fn(usize) -> f32) -> AxisWeights {
    let mut first = Vec::with_capacity(pixels);
    let mut offsets = Vec::with_capacity(pixels + 1);
    let mut weights = Vec::with_capacity(pixels * 2);
    offsets.push(0);
    let mut c = 0;
    for p in 0..pixels {
        let (lo, hi) = (p as f32, (p + 1) as f32);
        while c < cells && edge(c + 1) <= lo {
            c += 1;
        }
        first.push(c);
        let mut k = c;
        while k < cells && edge(k) < hi {
            weights.push((edge(k + 1).min(hi) - edge(k).max(lo)).max(0.0));
            k += 1;
        }
        offsets.push(weights.len());
    }
    AxisWeights {
        first,
        offsets,
        weights,
    }
}

/// Add the coverage of the cells of `m` to an image `w` pixels wide. Cell
/// column `c` starts at pixel `xe(c)`, cell row `r` at pixel `ye(r)`; the
/// last of each ends at the start of the one after it.
fn add_grid(
    out: &mut [f32],
    w: usize,
    m: &BitMatrix,
    xe: impl Fn(usize) -> f32,
    ye: impl Fn(usize) -> f32,
) {
    let h = out.len() / w;
    // Only the pixels the cells reach.
    let from = |v: f32, limit: usize| (v.max(0.0) as usize).min(limit);
    let to = |v: f32, limit: usize| ((v - 1e-3).ceil().max(0.0) as usize).min(limit);
    let (x0, y0) = (from(xe(0), w), from(ye(0), h));
    let (x1, y1) = (to(xe(m.width), w), to(ye(m.height), h));
    let xs = axis_weights(w, m.width, &xe);
    let ys = axis_weights(h, m.height, &ye);
    let mut blended = vec![0.0f32; m.width];
    let mut last: Option<(usize, &[f32])> = None;
    for (py, row) in out.chunks_mut(w).enumerate().take(y1).skip(y0) {
        let wy = &ys.weights[ys.offsets[py]..ys.offsets[py + 1]];
        let fy = ys.first[py];
        if last != Some((fy, wy)) {
            // Vertical blend of the module rows this pixel row overlaps.
            blended.fill(0.0);
            for (k, &weight) in wy.iter().enumerate() {
                let y = fy + k;
                if y >= m.height || weight == 0.0 {
                    continue;
                }
                let src = &m.modules[y * m.width..(y + 1) * m.width];
                for (b, &d) in blended.iter_mut().zip(src) {
                    if d {
                        *b += weight;
                    }
                }
            }
            last = Some((fy, wy));
        }
        for (px, value) in row.iter_mut().enumerate().take(x1).skip(x0) {
            let wx = &xs.weights[xs.offsets[px]..xs.offsets[px + 1]];
            let fx = xs.first[px];
            let mut acc = 0.0;
            for (k, &weight) in wx.iter().enumerate() {
                if let Some(&b) = blended.get(fx + k) {
                    acc += weight * b;
                }
            }
            *value += acc;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Format, Linear, Options, encode};

    fn bars() -> Symbol {
        Symbol::new(
            Format::Code39,
            SymbolKind::Linear(Linear::new(vec![1, 1, 2, 1], 2)),
            String::new(),
        )
    }

    #[test]
    fn flatten_composites_over_the_background() {
        let img = Image {
            width: 3,
            height: 1,
            channels: 4,
            data: vec![10, 20, 30, 255, 200, 100, 0, 0, 0, 0, 0, 128],
        };
        let flat = img.flatten([255, 255, 255]);
        assert_eq!(
            flat.data,
            vec![10, 20, 30, 255, 255, 255, 255, 255, 127, 127, 127, 255]
        );
        let gray = Image {
            width: 1,
            height: 1,
            channels: 1,
            data: vec![9],
        };
        assert_eq!(gray.flatten([255, 0, 0]), gray);
    }

    fn sized(module_size: f32) -> RenderOptions {
        RenderOptions {
            module_size: Some(module_size),
            quiet_zone: Some(QuietZone::default()),
            ..RenderOptions::default()
        }
    }

    fn gray_of(symbol: &Symbol, options: &RenderOptions) -> Image {
        gray(symbol, options).expect("renders")
    }

    fn ean() -> Symbol {
        encode(Format::Ean13, b"400638133393", &Options::default()).expect("encode")
    }

    fn qr() -> Symbol {
        encode(Format::QrCode, b"hello", &Options::default()).expect("encode")
    }

    fn code128() -> Symbol {
        encode(Format::Code128, b"HELLO", &Options::default()).expect("encode")
    }

    fn exact(width: Option<u32>, height: Option<u32>) -> RenderOptions {
        RenderOptions {
            width,
            height,
            ..RenderOptions::default()
        }
    }

    fn message(result: Result<Image>) -> String {
        match result {
            Err(Error::InvalidOption(m)) => m,
            other => panic!("expected an option error, got {:?}", other.map(|i| i.width)),
        }
    }

    #[test]
    fn integer_scale_is_exact() {
        let img = gray_of(&bars(), &sized(2.0));
        assert_eq!((img.width, img.height), (10, 4));
        assert_eq!(&img.data[..10], &[0, 0, 255, 255, 0, 0, 0, 0, 255, 255]);
    }

    #[test]
    fn fractional_scale_blends_edges() {
        let img = gray_of(&bars(), &sized(1.5));
        assert_eq!(img.width, 8);
        // Module edges at 1.5, 3, 6: pixel 1 is half dark.
        assert_eq!(&img.data[..8], &[0, 128, 255, 0, 0, 0, 255, 255]);
    }

    #[test]
    fn quarter_turns_are_exact() {
        let opts = sized(2.0);
        let base = gray_of(&bars(), &opts);
        let turned = |deg: f32| {
            gray_of(
                &bars(),
                &RenderOptions {
                    rotate: deg,
                    ..opts.clone()
                },
            )
        };
        let r90 = turned(90.0);
        assert_eq!((r90.width, r90.height), (base.height, base.width));
        for y in 0..base.height {
            for x in 0..base.width {
                let v = base.data[y * base.width + x];
                // Clockwise: (x, y) moves to (h - 1 - y, x).
                assert_eq!(r90.data[x * r90.width + (base.height - 1 - y)], v);
            }
        }
        assert_eq!(turned(-270.0), r90);
        let r180 = turned(180.0);
        assert_eq!(
            r180.data,
            base.data.iter().rev().copied().collect::<Vec<_>>()
        );
        assert_eq!(turned(360.0), base);
        let r270 = turned(270.0);
        assert_eq!(r270.data[0], base.data[base.width - 1]);
    }

    #[test]
    fn any_angle_fits_the_canvas() {
        let opts = RenderOptions {
            module_size: Some(4.0),
            rotate: 30.0,
            ..RenderOptions::default()
        };
        let sym = bars();
        let (w0, h0, cov0) = coverage(
            &sym,
            &RenderOptions {
                rotate: 0.0,
                ..opts.clone()
            },
        )
        .expect("renders");
        let (w, h, cov) = coverage(&sym, &opts).expect("renders");
        let (ew, eh) = rotated_size(w0 as f32, h0 as f32, 30f32.to_radians());
        assert_eq!((w, h), (pixels(ew, 1.0), pixels(eh, 1.0)));
        // Rotation keeps the dark area.
        let (a, b): (f32, f32) = (cov0.iter().sum(), cov.iter().sum());
        assert!((a - b).abs() < 0.03 * a, "{a} vs {b}");
        assert!(
            crate::svg::to_svg(&sym, &opts)
                .expect("renders")
                .contains("rotate(30)")
        );
    }

    #[test]
    fn bad_options_are_errors() {
        let sym = qr();
        for (what, options) in [
            (
                "module_size",
                RenderOptions {
                    module_size: Some(0.0),
                    ..RenderOptions::default()
                },
            ),
            (
                "module_size",
                RenderOptions {
                    module_size: Some(-1.0),
                    ..RenderOptions::default()
                },
            ),
            (
                "module_size",
                RenderOptions {
                    module_size: Some(f32::NAN),
                    ..RenderOptions::default()
                },
            ),
            (
                "module_size",
                RenderOptions {
                    module_size: Some(f32::INFINITY),
                    ..RenderOptions::default()
                },
            ),
            (
                "rotate",
                RenderOptions {
                    rotate: f32::NAN,
                    ..RenderOptions::default()
                },
            ),
            (
                "bar_height",
                RenderOptions {
                    bar_height: Some(0.0),
                    ..RenderOptions::default()
                },
            ),
            ("width", exact(Some(0), None)),
            ("height", exact(None, Some(16_385))),
            (
                "snap",
                RenderOptions {
                    snap: true,
                    ..RenderOptions::default()
                },
            ),
            (
                "module_size",
                RenderOptions {
                    module_size: Some(2.0),
                    ..exact(Some(100), None)
                },
            ),
            (
                "bar_height",
                RenderOptions {
                    bar_height: Some(10.0),
                    ..exact(Some(100), Some(100))
                },
            ),
        ] {
            let m = message(gray(&sym, &options));
            assert!(m.contains(what), "{what}: {m}");
            assert!(crate::svg::to_svg(&sym, &options).is_err(), "{what}");
        }
        // The side limit, with and without a width.
        let m = message(gray(&sym, &sized(1000.0)));
        assert!(m.contains("16384"), "{m}");
        let long = RenderOptions {
            module_size: Some(4.0),
            bar_height: Some(1e9),
            ..RenderOptions::default()
        };
        assert!(gray(&code128(), &long).is_err());
    }

    #[test]
    fn svg_and_raster_sizes_agree() {
        let symbols = [ean(), qr(), code128()];
        for symbol in &symbols {
            for module_size in [1.0, 2.5, 3.3, 0.7] {
                for rotation in [0.0, 90.0, 180.0, 270.0, 30.0, 123.0] {
                    for human_readable in [false, true] {
                        let o = RenderOptions {
                            module_size: Some(module_size),
                            rotate: rotation,
                            human_readable,
                            ..RenderOptions::default()
                        };
                        same_size(symbol, &o);
                    }
                }
            }
            for rotation in [0.0, 90.0, 45.0] {
                let o = RenderOptions {
                    rotate: rotation,
                    ..exact(Some(300), Some(200))
                };
                if matches!(symbol.kind, SymbolKind::Linear(_)) && rotation.rem_euclid(90.0) != 0.0
                {
                    assert!(gray(symbol, &o).is_err());
                    continue;
                }
                same_size(symbol, &o);
            }
        }
    }

    fn same_size(symbol: &Symbol, o: &RenderOptions) {
        let image = gray_of(symbol, o);
        let svg = crate::svg::to_svg(symbol, o).expect("renders");
        assert!(
            svg.contains(&format!(
                "width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\"",
                image.width, image.height, image.width, image.height
            )),
            "{:?}: {} x {}\n{}",
            o,
            image.width,
            image.height,
            &svg[..200.min(svg.len())]
        );
    }

    #[test]
    fn a_fractional_module_size_rounds_the_canvas_up() {
        // 113 modules (95 + 2 x 9 quiet zone modules is the EAN-13 default
        // 11 + 7; whatever it is) at 2.5 pixels.
        let o = sized(2.5);
        let image = gray_of(&ean(), &o);
        let (mw, _) = extent(&hrt::art(&ean(), &o));
        assert_eq!(image.width, (mw * 2.5).ceil() as usize);
        let svg = crate::svg::to_svg(&ean(), &o).expect("renders");
        assert!(svg.contains(&format!("width=\"{}\"", image.width)), "{svg}");
    }

    fn dark_box(image: &Image) -> (usize, usize, usize, usize) {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for y in 0..image.height {
            for x in 0..image.width {
                if image.data[y * image.width + x] < 128 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
            }
        }
        (x0, y0, x1 + 1, y1 + 1)
    }

    #[test]
    fn exact_size_of_a_linear_code_fills_the_image() {
        let o = RenderOptions {
            guard_bars: Some(false),
            quiet_zone: Some(QuietZone::default()),
            ..exact(Some(1000), Some(100))
        };
        let image = gray_of(&ean(), &o);
        assert_eq!((image.width, image.height), (1000, 100));
        // The bars run edge to edge in both directions.
        assert_eq!(dark_box(&image), (0, 0, 1000, 100));
        // A turned image has the requested size too, with the bars along the
        // height.
        let turned = gray_of(
            &ean(),
            &RenderOptions {
                rotate: 90.0,
                ..exact(Some(100), Some(1000))
            },
        );
        assert_eq!((turned.width, turned.height), (100, 1000));
        let m = margins(
            &ean(),
            &RenderOptions {
                rotate: 90.0,
                ..exact(Some(100), Some(1000))
            },
        )
        .expect("margins");
        assert_eq!((m.left, m.right), (11, 7));
    }

    #[test]
    fn ean13_1000_by_100_leaves_room_for_text() {
        let o = RenderOptions {
            human_readable: true,
            ..exact(Some(1000), Some(100))
        };
        let a = layout(&ean(), &o).expect("layout");
        let (mw, mh) = extent(&a.art);
        // Fractional bar height: width fixes the module, the rest is bars.
        let s = a.s;
        assert!((s * mw - 1000.0).abs() < 0.01, "{s} {mw}");
        assert!((s * mh - 100.0).abs() < 0.01, "{s} {mh}");
        assert!(a.art.size.1 > 0.0 && a.art.stretch.is_some());
        assert_eq!(gray_of(&ean(), &o).data.len(), 100_000);
    }

    #[test]
    fn narrow_tall_linear_code_needs_a_turn() {
        let o = exact(Some(100), Some(1000));
        let m = message(gray(&ean(), &o));
        assert!(m.contains("smaller than 1 pixel"), "{m}");
        let turned = gray_of(
            &ean(),
            &RenderOptions {
                rotate: 90.0,
                ..o.clone()
            },
        );
        assert_eq!((turned.width, turned.height), (100, 1000));
    }

    #[test]
    fn a_matrix_code_is_centred_on_padding() {
        let o = RenderOptions {
            quiet_zone: Some(QuietZone::default()),
            ..exact(Some(100), Some(1000))
        };
        let sym = qr();
        let image = gray_of(&sym, &o);
        assert_eq!((image.width, image.height), (100, 1000));
        let side = sym.width() as usize;
        let (x0, y0, x1, y1) = dark_box(&image);
        // The symbol is the 100 pixels wide square in the middle.
        assert_eq!((x0, x1), (0, 100));
        assert_eq!((y0, y1), (450, 550));
        assert!(100.0 / side as f32 >= 1.0);
        // Padding is background: nothing dark above and below.
        assert!(image.data[..450 * 100].iter().all(|&v| v == 255));
    }

    #[test]
    fn one_side_follows_the_aspect_ratio() {
        let sym = qr();
        let wide = gray_of(&sym, &exact(Some(210), None));
        assert_eq!((wide.width, wide.height), (210, 210));
        let tall = gray_of(&sym, &exact(None, Some(300)));
        assert_eq!((tall.width, tall.height), (300, 300));
        let linear = gray_of(&ean(), &exact(Some(400), None));
        let base = layout(&ean(), &RenderOptions::default()).expect("layout");
        let (mw, mh) = extent(&base.art);
        assert_eq!(linear.width, 400);
        assert_eq!(linear.height, (mh * 400.0 / mw - 1e-3).ceil() as usize);
        // Turned, the long side is the height.
        let side = gray_of(
            &ean(),
            &RenderOptions {
                rotate: 90.0,
                ..exact(Some(400), None)
            },
        );
        assert_eq!(side.width, 400);
        assert!(side.height > side.width);
    }

    #[test]
    fn snap_uses_whole_pixels_per_module() {
        let sym = qr();
        let side = (sym.width() as usize) + 8;
        let o = RenderOptions {
            snap: true,
            ..exact(Some(side as u32 * 3 + 2), Some(side as u32 * 3 + 2))
        };
        let image = gray_of(&sym, &o);
        assert_eq!(image.width, side * 3 + 2);
        // Whole pixels per module: only black and white.
        assert!(image.data.iter().all(|&v| v == 0 || v == 255));
        let l = layout(&sym, &o).expect("layout");
        assert_eq!(l.s, 3.0);
        assert_eq!(l.offset, (1.0, 1.0));
        // Below one pixel snapping cannot help.
        let small = RenderOptions {
            snap: true,
            ..exact(Some(10), Some(10))
        };
        assert!(gray(&sym, &small).is_err());
    }

    #[test]
    fn other_angles_and_four_state_codes_fit_and_centre() {
        let sym = qr();
        let o = RenderOptions {
            rotate: 45.0,
            ..exact(Some(200), Some(200))
        };
        let image = gray_of(&sym, &o);
        assert_eq!((image.width, image.height), (200, 200));
        // A linear code cannot fill both at a slanted angle.
        let m = message(gray(&code128(), &o));
        assert!(m.contains("multiple of 90"), "{m}");
        // One side is fine.
        assert!(
            gray(
                &code128(),
                &RenderOptions {
                    rotate: 45.0,
                    ..exact(Some(300), None)
                }
            )
            .is_ok()
        );
    }

    #[test]
    fn a_fractional_bar_height_is_drawn_to_the_pixel() {
        let o = RenderOptions {
            module_size: Some(2.0),
            bar_height: Some(10.5),
            quiet_zone: Some(QuietZone::default()),
            ..RenderOptions::default()
        };
        let sym = encode(Format::Code39, b"A", &Options::default()).expect("encode");
        let image = gray_of(&sym, &o);
        assert_eq!(image.height, 21);
        // The first bar is dark all the way down.
        let col = (0..image.height)
            .map(|y| image.data[y * image.width])
            .collect::<Vec<_>>();
        assert!(col.iter().all(|&v| v == 0), "{col:?}");
        let half = RenderOptions {
            bar_height: Some(10.25),
            ..o
        };
        let image = gray_of(&sym, &half);
        assert_eq!(image.height, 21);
        assert_eq!(image.data[20 * image.width], 128);
    }
}
