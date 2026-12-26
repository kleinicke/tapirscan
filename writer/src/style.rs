//! Styled QR Codes: module and eye shapes, an eye color and a logo.
//!
//! The styles only change how a QR Code is drawn, never which modules are
//! dark, so every styled code is still the same symbol and stays readable as
//! long as the drawing keeps the modules' centres and the finder proportions.
//! The guard rails here keep it that way: low contrast, mixed polarity and a
//! logo that would eat the error correction are errors, not warnings.
//!
//! Geometry is defined once, in module units, as a list of [`Item`]s
//! (rectangles, rounded rectangles and circles, with an optional hole). The
//! raster renderer samples them and the SVG writer turns the same items into
//! `<path>` data, so both draw the same picture (see `style_draw.rs`).

// Module counts and coordinates move between `usize` and `f32`; a QR Code has at most 177
// modules a side, far below 2^24.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::fmt::Write as _;

use crate::qr;
use crate::render::RenderOptions;
use crate::symbol::{BitMatrix, QrInfo};
use crate::{Error, Format, Result, Symbol, SymbolKind, Variant};

/// Shape of the data, timing and format modules.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ModuleShape {
    /// Squares (the default, the plain QR Code).
    #[default]
    Square,
    /// Squares whose corner is rounded where neither neighbour in that
    /// corner's two directions is dark, so connected runs stay connected.
    Rounded,
    /// Circles of [`DOT_DIAMETER`] of a module.
    Dots,
}

/// Shape of the finder patterns (7 by 7 modules) and, with them, of the
/// alignment patterns (5 by 5). The proportions through the centre lines stay
/// 1:1:3:1:1 (1:1:1:1:1 for alignment patterns).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum EyeShape {
    /// Squares (the default).
    #[default]
    Square,
    /// Rounded squares.
    Rounded,
    /// Circles.
    Circle,
}

/// A logo drawn over the middle of the code.
///
/// The modules under the logo and its margin are left out on the module grid
/// (a rectangle of whole modules), the logo is drawn into the hole with its
/// aspect ratio kept, and the code relies on its error correction for the
/// rest. [`RenderOptions`] rejects a logo that would touch a finder,
/// separator, timing, format or version module or the bottom-right alignment
/// pattern, or use more than half of the error correction (see
/// [`Style::logo`]); [`Options::logo`](crate::Options::logo) makes the
/// encoder choose level H by default.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Logo {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Straight (non-premultiplied) RGBA, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
    /// The longer side of the logo as a fraction of the symbol's side (the
    /// quiet zone excluded), above 0 and at most 1. Default 0.2.
    pub size: f32,
    /// Modules left empty around the logo, 0-16. Default 1.
    pub margin: f32,
    /// Clip the logo to the ellipse inscribed in its box and leave out the
    /// modules that touch that ellipse grown by `margin`, instead of a
    /// rectangle.
    pub round: bool,
}

impl Logo {
    /// A logo of `width` by `height` pixels (`rgba` has four bytes a pixel)
    /// at the default size of 0.2 and margin of 1 module, rectangular.
    #[must_use]
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        Self {
            width,
            height,
            rgba,
            size: DEFAULT_LOGO_SIZE,
            margin: DEFAULT_LOGO_MARGIN,
            round: false,
        }
    }

    /// The smallest QR Code version from `from` up whose symbols at level
    /// `ecc` (0-3) can carry the logo; `None` if none can. A logo often needs a
    /// larger symbol than the data: pass the result as
    /// [`Options::version`](crate::Options::version).
    #[must_use]
    pub fn version(&self, from: u8, ecc: u8) -> Option<u8> {
        (from..=40).find(|&version| {
            let qr = qr::geometry(version.into(), ecc.into());
            place_logo(self, qr.function.width, &qr).is_ok()
        })
    }
}

/// Default [`Logo::size`].
pub const DEFAULT_LOGO_SIZE: f32 = 0.2;
/// Default [`Logo::margin`] in modules.
pub const DEFAULT_LOGO_MARGIN: f32 = 1.0;
/// Diameter of a dot of [`ModuleShape::Dots`] in modules.
pub const DOT_DIAMETER: f32 = 0.9;

/// Radius of a rounded module corner in modules.
const ROUND_RADIUS: f32 = 0.5;
/// Smallest contrast ratio (WCAG) of the foreground and of the eye color
/// against the background.
pub const MIN_CONTRAST: f32 = 3.0;
/// Largest side of a logo image in pixels.
const MAX_LOGO_SIDE: u32 = 8192;
/// Largest number of pixels (`width * height`) of a logo image.
pub const MAX_LOGO_PIXELS: usize = 4096 * 4096;
/// Part of a block's error capacity (half its check codewords, rounded down)
/// a logo may damage, in quarters of the check codewords.
const LOGO_BLOCK_SHARE: usize = 4;
/// Part of the error-correction level's recoverable share of the code a logo
/// may cover.
const LOGO_AREA_SHARE: f32 = 0.5;
/// Recoverable share of the codewords at the levels L, M, Q and H.
const ECC_FRACTION: [f32; 4] = [0.07, 0.15, 0.25, 0.30];
/// Overlap below this many modules is rounding noise, not a hit.
const EPS: f32 = 1e-4;
const ECC_NAME: [char; 4] = ['L', 'M', 'Q', 'H'];

/// How a QR Code is drawn. The default is the plain code: only a style that
/// differs from it makes [`RenderOptions`] apply the checks below.
///
/// Styles are for [`Format::QrCode`] only; every other format (Micro QR and
/// rMQR included) returns [`Error::InvalidOption`]. For a styled code, the
/// foreground and the eye color need a contrast of at least 3:1 against the
/// background and the eye color must lie on the same side of it as the
/// foreground (both darker or both lighter). The check includes alpha: the
/// background is composited over white, and the foreground and the eye color
/// over that composited background, before the luminance is taken. A fully
/// transparent background therefore counts as white.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Style {
    /// Shape of the data, timing and format modules.
    pub module_shape: ModuleShape,
    /// Shape of the finder and alignment patterns. `Square` (the default)
    /// is the only shape every reader handles. `Rounded` and `Circle` eyes are
    /// read by Tapirscan, zxing-cpp and zbar but not by the detectors of
    /// `OpenCV`, which fail on them with every module shape, so use them only
    /// when the readers are known.
    pub eye_shape: EyeShape,
    /// Color (RGBA) of the finder and alignment patterns; `None` uses the
    /// foreground.
    pub eye_color: Option<[u8; 4]>,
    /// A logo in the middle. The modules it hides must stay clear of the
    /// finder, separator, timing, format and version modules and of the
    /// bottom-right alignment pattern ("logo is too large"
    /// otherwise; the other alignment patterns may be hidden), cover at
    /// most half of the share the error-correction level can recover (3.5 %
    /// of the data and check modules at L, 7.5 % at M, 12.5 % at Q, 15 % at
    /// H), and damage at most a quarter of the check codewords (half the
    /// error capacity) of every Reed-Solomon block.
    pub logo: Option<Logo>,
    /// The Swiss cross of the QR-bill over the middle of the code: a black
    /// square of 7/46 of the symbol's side (7 mm on the 46 mm code) with a
    /// white cross and a thin white edge. The modules it touches, and one
    /// module around them, are left out. Only for a code made with
    /// [`Variant::SwissQr`], and not with a [`logo`](Self::logo); the same
    /// budget checks apply as for a logo.
    pub swiss_cross: bool,
}

/// Side of the Swiss cross as a fraction of the code's side (7 of 46 mm).
pub const SWISS_CROSS_SIZE: f32 = 7.0 / 46.0;
/// Modules left empty around the Swiss cross.
const SWISS_CROSS_MARGIN: f32 = 1.0;

impl Style {
    /// Whether this is the plain, unstyled code.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Name of the first field that differs from the default.
    fn first_set(&self) -> &'static str {
        if self.module_shape != ModuleShape::Square {
            "module_shape"
        } else if self.eye_shape != EyeShape::Square {
            "eye_shape"
        } else if self.eye_color.is_some() {
            "eye_color"
        } else if self.swiss_cross {
            "swiss_cross"
        } else {
            "logo"
        }
    }
}

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::InvalidOption(message.into()))
}

// -------------------------------------------------------------- colors

/// WCAG relative luminance of an sRGB color.
fn luminance(c: [f32; 3]) -> f32 {
    let lin = |v: f32| {
        let v = v / 255.0;
        if v <= 0.039_28 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// `ink` laid over an opaque `background`, as RGB.
fn flattened(ink: [u8; 4], background: [f32; 3]) -> [f32; 3] {
    let a = f32::from(ink[3]) / 255.0;
    std::array::from_fn(|k| f32::from(ink[k]) * a + background[k] * (1.0 - a))
}

/// WCAG contrast ratio of two luminances, 1 to 21.
fn contrast(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Checks the colors as they look on a page: the background is laid over
/// white, then the foreground and the eye color over that, so a transparent
/// background is judged as white and a translucent foreground by the color
/// it actually shows.
fn check_colors(options: &RenderOptions) -> Result<()> {
    let page = flattened(options.background, [255.0; 3]);
    let bg = luminance(page);
    let mut polarity = None;
    for (name, color) in [
        ("foreground", Some(options.foreground)),
        ("eye_color", options.style.eye_color),
    ] {
        let Some(color) = color else { continue };
        let lum = luminance(flattened(color, page));
        let ratio = contrast(lum, bg);
        if ratio < MIN_CONTRAST {
            return invalid(format!(
                "{name} has a contrast of {ratio:.2}:1 against the background; \
                 styled QR Codes need at least {MIN_CONTRAST}:1"
            ));
        }
        let darker = lum < bg;
        if polarity.is_some_and(|p| p != darker) {
            return invalid(
                "eye_color must be darker than the background like the foreground, \
                 or lighter than it if the foreground is lighter",
            );
        }
        polarity = Some(darker);
    }
    Ok(())
}

// ------------------------------------------------------------ geometry

/// A primitive in module units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Prim {
    /// Rectangle `[x0, y0, x1, y1]`.
    Rect([f32; 4]),
    /// Rectangle with corner radii `[top-left, top-right, bottom-right,
    /// bottom-left]`.
    Round([f32; 4], [f32; 4]),
    /// Circle `[cx, cy, r]`.
    Circle([f32; 3]),
    /// Plus sign `[x0, y0, x1, y1]` filling its box, its arms `arm` thick and
    /// centred.
    Plus([f32; 4], f32),
}

impl Prim {
    /// Bounding box `[x0, y0, x1, y1]`.
    pub(crate) fn bounds(&self) -> [f32; 4] {
        match *self {
            Self::Rect(b) | Self::Round(b, _) | Self::Plus(b, _) => b,
            Self::Circle([cx, cy, r]) => [cx - r, cy - r, cx + r, cy + r],
        }
    }

    /// Whether (`u`, `v`) is inside; the right and bottom edges are outside,
    /// so neighbouring primitives never both claim a point.
    pub(crate) fn contains(&self, u: f32, v: f32) -> bool {
        match *self {
            Self::Rect([x0, y0, x1, y1]) => u >= x0 && u < x1 && v >= y0 && v < y1,
            Self::Round([x0, y0, x1, y1], r) => {
                if !(u >= x0 && u < x1 && v >= y0 && v < y1) {
                    return false;
                }
                // The corner whose square the point lies in, if any.
                let corner = [
                    (r[0], x0 + r[0], y0 + r[0], u < x0 + r[0] && v < y0 + r[0]),
                    (r[1], x1 - r[1], y0 + r[1], u > x1 - r[1] && v < y0 + r[1]),
                    (r[2], x1 - r[2], y1 - r[2], u > x1 - r[2] && v > y1 - r[2]),
                    (r[3], x0 + r[3], y1 - r[3], u < x0 + r[3] && v > y1 - r[3]),
                ];
                corner.iter().all(|&(radius, cx, cy, inside)| {
                    !inside || (u - cx).powi(2) + (v - cy).powi(2) <= radius * radius
                })
            }
            Self::Circle([cx, cy, r]) => (u - cx).powi(2) + (v - cy).powi(2) <= r * r,
            Self::Plus([x0, y0, x1, y1], arm) => {
                let (cx, cy) = (f32::midpoint(x0, x1), f32::midpoint(y0, y1));
                u >= x0
                    && u < x1
                    && v >= y0
                    && v < y1
                    && ((u - cx).abs() < arm / 2.0 || (v - cy).abs() < arm / 2.0)
            }
        }
    }

    /// Path data of the outline, clockwise on screen (y down), or
    /// counter-clockwise with `reverse`, which makes a hole under the
    /// non-zero rule.
    fn path(&self, out: &mut String, reverse: bool) {
        match *self {
            Self::Rect([x0, y0, x1, y1]) => {
                let _ = if reverse {
                    write!(out, "M{} {}V{}H{}V{}z", n(x0), n(y0), n(y1), n(x1), n(y0))
                } else {
                    write!(out, "M{} {}H{}V{}H{}z", n(x0), n(y0), n(x1), n(y1), n(x0))
                };
            }
            Self::Round([x0, y0, x1, y1], [tl, tr, br, bl]) => {
                let arc = |out: &mut String, r: f32, x: f32, y: f32| {
                    if r > 0.0 {
                        let _ = write!(
                            out,
                            "A{} {} 0 0 {} {} {}",
                            n(r),
                            n(r),
                            u8::from(!reverse),
                            n(x),
                            n(y)
                        );
                    }
                };
                let _ = write!(out, "M{} {}", n(x0 + tl), n(y0));
                if reverse {
                    arc(out, tl, x0, y0 + tl);
                    let _ = write!(out, "V{}", n(y1 - bl));
                    arc(out, bl, x0 + bl, y1);
                    let _ = write!(out, "H{}", n(x1 - br));
                    arc(out, br, x1, y1 - br);
                    let _ = write!(out, "V{}", n(y0 + tr));
                    arc(out, tr, x1 - tr, y0);
                    let _ = write!(out, "H{}z", n(x0 + tl));
                } else {
                    let _ = write!(out, "H{}", n(x1 - tr));
                    arc(out, tr, x1, y0 + tr);
                    let _ = write!(out, "V{}", n(y1 - br));
                    arc(out, br, x1 - br, y1);
                    let _ = write!(out, "H{}", n(x0 + bl));
                    arc(out, bl, x0, y1 - bl);
                    let _ = write!(out, "V{}", n(y0 + tl));
                    arc(out, tl, x0 + tl, y0);
                    out.push('z');
                }
            }
            Self::Plus([x0, y0, x1, y1], arm) => {
                let (cx, cy) = (f32::midpoint(x0, x1), f32::midpoint(y0, y1));
                let (a, b) = (cx - arm / 2.0, cx + arm / 2.0);
                let (c, d) = (cy - arm / 2.0, cy + arm / 2.0);
                // Twelve corners, clockwise on screen from the top-left of
                // the upper arm.
                let mut points = [
                    (a, y0),
                    (b, y0),
                    (b, c),
                    (x1, c),
                    (x1, d),
                    (b, d),
                    (b, y1),
                    (a, y1),
                    (a, d),
                    (x0, d),
                    (x0, c),
                    (a, c),
                ];
                if reverse {
                    points.reverse();
                }
                for (i, (x, y)) in points.into_iter().enumerate() {
                    let _ = write!(out, "{}{} {}", if i == 0 { 'M' } else { 'L' }, n(x), n(y));
                }
                out.push('z');
            }
            Self::Circle([cx, cy, r]) => {
                let sweep = u8::from(!reverse);
                let _ = write!(
                    out,
                    "M{} {}A{r} {r} 0 1 {sweep} {} {}A{r} {r} 0 1 {sweep} {} {}z",
                    n(cx - r),
                    n(cy),
                    n(cx + r),
                    n(cy),
                    n(cx - r),
                    n(cy),
                    r = n(r),
                );
            }
        }
    }
}

/// A number for path data: up to 3 decimals, no trailing zeros.
pub(crate) fn n(v: f32) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" || text.is_empty() {
        "0".into()
    } else {
        text.to_owned()
    }
}

/// What an [`Item`] is drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ink {
    /// Foreground: data, timing, format and version modules.
    Data,
    /// Eye color: finder and alignment patterns.
    Eye,
}

/// One filled shape: `outer` without `hole`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Item {
    pub ink: Ink,
    pub outer: Prim,
    pub hole: Option<Prim>,
}

impl Item {
    pub(crate) fn contains(&self, u: f32, v: f32) -> bool {
        self.outer.contains(u, v) && !self.hole.is_some_and(|h| h.contains(u, v))
    }

    pub(crate) fn path(&self, out: &mut String) {
        self.outer.path(out, false);
        if let Some(hole) = &self.hole {
            hole.path(out, true);
        }
    }
}

/// Where the logo goes, in modules from the symbol's corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LogoBox {
    /// The drawn image `[x0, y0, x1, y1]`.
    pub rect: [f32; 4],
    /// Clip to the inscribed ellipse.
    pub round: bool,
}

/// A checked style applied to a symbol: everything the renderers need.
pub(crate) struct Plan<'a> {
    pub matrix: &'a BitMatrix,
    pub qr: QrInfo,
    pub style: &'a Style,
    /// Modules left out for the logo.
    pub knock: Vec<bool>,
    pub logo: Option<LogoBox>,
    /// The Swiss cross's outer square `[x0, y0, x1, y1]`.
    pub cross: Option<[f32; 4]>,
    pub fg: [u8; 4],
    pub eye: [u8; 4],
}

/// Check the style of `options` against `symbol`. `None` for the plain
/// code, which keeps its own renderers.
pub(crate) fn plan<'a>(symbol: &'a Symbol, options: &'a RenderOptions) -> Result<Option<Plan<'a>>> {
    let style = &options.style;
    if style.is_default() {
        return Ok(None);
    }
    if symbol.format != Format::QrCode {
        return invalid(format!(
            "{} does not take `{}`",
            symbol.format,
            style.first_set()
        ));
    }
    let (SymbolKind::Matrix(matrix), Some(qr)) = (&symbol.kind, symbol.qr_info()) else {
        return invalid("a styled QR Code needs a symbol made by `encode`");
    };
    check_colors(options)?;
    let mut cross = None;
    let (knock, logo) = match (&style.logo, style.swiss_cross) {
        (Some(_), true) => return invalid("`swiss_cross` and a logo cannot be combined"),
        (Some(logo), false) => place_logo(logo, matrix.width, &qr)?,
        (None, true) => {
            if symbol.variant != Some(Variant::SwissQr) {
                return invalid("`swiss_cross` is for codes made with variant SwissQR");
            }
            let (knock, square) = place_cross(matrix.width, &qr)?;
            cross = Some(square);
            (knock, None)
        }
        (None, false) => (vec![false; matrix.width * matrix.height], None),
    };
    Ok(Some(Plan {
        matrix,
        qr,
        style,
        knock,
        logo,
        cross,
        fg: options.foreground,
        eye: style.eye_color.unwrap_or(options.foreground),
    }))
}

/// The modules a logo hides and where it is drawn; errors for a logo the
/// code cannot carry.
fn place_logo(logo: &Logo, side: usize, qr: &QrInfo) -> Result<(Vec<bool>, Option<LogoBox>)> {
    let pixels = (logo.width as usize)
        .checked_mul(logo.height as usize)
        .and_then(|p| p.checked_mul(4));
    if logo.width == 0
        || logo.height == 0
        || logo.width > MAX_LOGO_SIDE
        || logo.height > MAX_LOGO_SIDE
        || pixels != Some(logo.rgba.len())
    {
        return invalid(format!(
            "the logo needs a width and height of 1-{MAX_LOGO_SIDE} pixels and \
             width * height * 4 bytes of RGBA"
        ));
    }
    if logo.width as usize * logo.height as usize > MAX_LOGO_PIXELS {
        return invalid(format!(
            "the logo has {} pixels but at most {MAX_LOGO_PIXELS} (4096 * 4096) are allowed; \
             scale it down",
            logo.width as usize * logo.height as usize
        ));
    }
    if !(logo.size.is_finite() && logo.size > 0.0 && logo.size <= 1.0) {
        return invalid("the logo size must be a fraction of the symbol above 0 and up to 1");
    }
    if !(logo.margin.is_finite() && (0.0..=16.0).contains(&logo.margin)) {
        return invalid("the logo margin must be 0-16 modules");
    }
    let (w, h) = (logo.width as f32, logo.height as f32);
    let long = logo.size * side as f32;
    let (lw, lh) = if w >= h {
        (long, long * h / w)
    } else {
        (long * w / h, long)
    };
    let c = side as f32 / 2.0;
    let rect = [c - lw / 2.0, c - lh / 2.0, c + lw / 2.0, c + lh / 2.0];
    let (ax, ay) = (lw / 2.0 + logo.margin, lh / 2.0 + logo.margin);
    // A module is knocked out if the area of the hole it overlaps is more
    // than rounding noise.
    let knock = knock_out(side, |fx, fy| {
        if logo.round {
            let dx = (fx - c).max(c - (fx + 1.0)).max(0.0);
            let dy = (fy - c).max(c - (fy + 1.0)).max(0.0);
            (dx / ax).powi(2) + (dy / ay).powi(2) < 1.0 - EPS
        } else {
            fx + 1.0 > c - ax + EPS
                && fx < c + ax - EPS
                && fy + 1.0 > c - ay + EPS
                && fy < c + ay - EPS
        }
    });
    let hint = match (qr.version, qr.ecc) {
        (40, 3) => "use a smaller logo `size` or `margin`",
        (40, _) => "use a smaller logo `size` or `margin` or a higher `ecc`",
        (_, 3) => "use a smaller logo `size` or `margin` or a higher `version`",
        _ => "use a smaller logo `size` or `margin` or a higher `version` or `ecc`",
    };
    check_function_modules(qr, &knock, || {
        format!(
            "logo is too large: at size {} and margin {} it hides function patterns of a \
             version {} code; {hint}",
            logo.size, logo.margin, qr.version
        )
    })?;
    check_budget(qr, &knock, "logo", hint)?;
    Ok((
        knock,
        Some(LogoBox {
            rect,
            round: logo.round,
        }),
    ))
}

/// The modules the Swiss cross hides and its square; errors for a code too
/// small for it.
fn place_cross(side: usize, qr: &QrInfo) -> Result<(Vec<bool>, [f32; 4])> {
    let c = side as f32 / 2.0;
    let half = SWISS_CROSS_SIZE * side as f32 / 2.0;
    let square = [c - half, c - half, c + half, c + half];
    let reach = half + SWISS_CROSS_MARGIN;
    let knock = knock_out(side, |fx, fy| {
        fx + 1.0 > c - reach + EPS
            && fx < c + reach - EPS
            && fy + 1.0 > c - reach + EPS
            && fy < c + reach - EPS
    });
    check_function_modules(qr, &knock, || {
        format!(
            "the Swiss cross hides function patterns of a version {} code",
            qr.version
        )
    })?;
    check_budget(
        qr,
        &knock,
        "the Swiss cross",
        "encode with `Options::swiss_cross` so that the encoder picks a version that carries it",
    )?;
    Ok((knock, square))
}

/// Whether the Swiss cross fits a QR Code of `version` at level M within the
/// guard rails of [`check_budget`]. Used by the encoder to pick the smallest
/// version that can carry the cross.
pub(crate) fn cross_fits(version: usize) -> bool {
    let qr = qr::geometry(version, 1);
    place_cross(qr.function.width, &qr).is_ok()
}

/// A square grid of `side` modules, `true` where `hit` says the module at
/// (column, row) is left out.
fn knock_out(side: usize, hit: impl Fn(f32, f32) -> bool) -> Vec<bool> {
    let mut knock = vec![false; side * side];
    for y in 0..side {
        for x in 0..side {
            knock[y * side + x] = hit(x as f32, y as f32);
        }
    }
    knock
}

/// Errors with `message()` if `knock` hides a module that must stay: a
/// function module other than those of a hideable alignment pattern.
fn check_function_modules(
    qr: &QrInfo,
    knock: &[bool],
    message: impl FnOnce() -> String,
) -> Result<()> {
    let hideable = hideable_alignment(qr);
    if knock
        .iter()
        .zip(&qr.function.modules)
        .zip(&hideable)
        .any(|((&k, &f), &h)| k && f && !h)
    {
        return invalid(message());
    }
    Ok(())
}

/// The modules of the alignment patterns a logo may hide: every pattern but
/// the bottom-right one (the readers anchor on it) and those that share
/// modules with the timing lines. Measured with several QR readers:
/// a logo over an interior alignment pattern reads as well as one beside it.
fn hideable_alignment(qr: &QrInfo) -> Vec<bool> {
    let side = qr.function.width;
    let mut mask = vec![false; side * side];
    for &(cx, cy) in &qr.alignment {
        if cx == 6 || cy == 6 || (cx + 7 == side && cy + 7 == side) {
            continue;
        }
        for y in cy - 2..=cy + 2 {
            for x in cx - 2..=cx + 2 {
                mask[y * side + x] = true;
            }
        }
    }
    mask
}

/// The error-correction guard rails for the `knock`ed modules of a logo.
fn check_budget(qr: &QrInfo, knock: &[bool], what: &str, hint: &str) -> Result<()> {
    let count = knock.iter().filter(|&&k| k).count();
    let ecc = usize::from(qr.ecc);
    let version = usize::from(qr.version);
    let level = ECC_NAME[ecc];
    let allowed = ECC_FRACTION[ecc] * LOGO_AREA_SHARE;
    let share = count as f32 / (qr::codeword_count(version, ecc) * 8) as f32;
    if share > allowed {
        return invalid(format!(
            "{what} is too large: it hides {:.1}% of the code's data and error-correction \
             modules but level {level} allows {:.1}%; {hint}",
            share * 100.0,
            allowed * 100.0
        ));
    }
    let placement = qr::placement(version, ecc);
    let mut hit_codewords = vec![false; placement.block.len()];
    for (module, &k) in knock.iter().enumerate() {
        if let (true, Some(codeword)) = (k, placement.codeword[module]) {
            hit_codewords[codeword] = true;
        }
    }
    let mut per_block = vec![0usize; placement.blocks];
    for (codeword, _) in hit_codewords.iter().enumerate().filter(|&(_, &h)| h) {
        per_block[placement.block[codeword]] += 1;
    }
    let worst = per_block.iter().copied().max().unwrap_or(0);
    let limit = placement.ec_per_block / LOGO_BLOCK_SHARE;
    if worst > limit {
        return invalid(format!(
            "{what} is too large: it damages {worst} codewords of one Reed-Solomon block at \
             level {level}, half its error capacity is {limit}; {hint}"
        ));
    }
    Ok(())
}

impl Plan<'_> {
    /// Centres of the alignment patterns drawn as eyes: those the logo or
    /// cross leaves untouched. One that has any module left out is not drawn
    /// as a whole, which would put its shape into the hole (or, under the
    /// cross, let it show through the openings); a fully hidden one is gone,
    /// a partly hidden one keeps its remaining modules as ordinary data
    /// modules.
    fn alignment_eyes(&self) -> Vec<(usize, usize)> {
        let side = self.matrix.width;
        self.qr
            .alignment
            .iter()
            .copied()
            .filter(|&(cx, cy)| {
                !(cy - 2..=cy + 2).any(|y| (cx - 2..=cx + 2).any(|x| self.knock[y * side + x]))
            })
            .collect()
    }

    /// Every filled shape of the code, in module units from its corner.
    pub(crate) fn items(&self) -> Vec<Item> {
        let side = self.matrix.width;
        // Modules drawn as eyes, and with them out of the module shapes.
        let mut eye = vec![false; side * side];
        let mut items = Vec::new();
        let mut mark = |x0: usize, y0: usize, size: usize| {
            for y in y0..y0 + size {
                for x in x0..x0 + size {
                    eye[y * side + x] = true;
                }
            }
        };
        for (x, y) in self.qr.finders() {
            mark(x, y, 7);
        }
        let alignment = self.alignment_eyes();
        for &(cx, cy) in &alignment {
            mark(cx - 2, cy - 2, 5);
        }
        let at = |x: usize, y: usize, dx: isize, dy: isize| match (
            x.checked_add_signed(dx),
            y.checked_add_signed(dy),
        ) {
            (Some(a), Some(b)) if a < side && b < side => {
                self.matrix.get(a, b) && !self.knock[b * side + a]
            }
            _ => false,
        };
        for y in 0..side {
            let mut x = 0;
            while x < side {
                let skip = |x: usize| eye[y * side + x] || !at(x, y, 0, 0);
                if skip(x) {
                    x += 1;
                    continue;
                }
                let (fx, fy) = (x as f32, y as f32);
                match self.style.module_shape {
                    ModuleShape::Square => {
                        // One rectangle per run.
                        let start = x;
                        while x < side && !skip(x) {
                            x += 1;
                        }
                        items.push(Item {
                            ink: Ink::Data,
                            outer: Prim::Rect([start as f32, fy, x as f32, fy + 1.0]),
                            hole: None,
                        });
                        continue;
                    }
                    ModuleShape::Rounded => {
                        let (up, down) = (at(x, y, 0, -1), at(x, y, 0, 1));
                        let (left, right) = (at(x, y, -1, 0), at(x, y, 1, 0));
                        let r = |round: bool| if round { ROUND_RADIUS } else { 0.0 };
                        items.push(Item {
                            ink: Ink::Data,
                            outer: Prim::Round(
                                [fx, fy, fx + 1.0, fy + 1.0],
                                [
                                    r(!up && !left),
                                    r(!up && !right),
                                    r(!down && !right),
                                    r(!down && !left),
                                ],
                            ),
                            hole: None,
                        });
                    }
                    ModuleShape::Dots => items.push(Item {
                        ink: Ink::Data,
                        outer: Prim::Circle([fx + 0.5, fy + 0.5, DOT_DIAMETER / 2.0]),
                        hole: None,
                    }),
                }
                x += 1;
            }
        }
        for (x, y) in self.qr.finders() {
            eye_items(self.style.eye_shape, x as f32, y as f32, 7, &mut items);
        }
        for &(cx, cy) in &alignment {
            eye_items(
                self.style.eye_shape,
                (cx - 2) as f32,
                (cy - 2) as f32,
                5,
                &mut items,
            );
        }
        if let Some(square) = self.cross {
            items.push(cross_item(square));
        }
        items
    }
}

/// The Swiss cross in its outer square: a black square inside a white edge of
/// 0.7 of 20 parts, with a white plus of arms 11 long and 3.3 thick.
fn cross_item([x0, y0, x1, y1]: [f32; 4]) -> Item {
    let part = (x1 - x0) / 20.0;
    let edge = 0.7 * part;
    let (cx, cy) = (f32::midpoint(x0, x1), f32::midpoint(y0, y1));
    let arm = 11.0 * part / 2.0;
    Item {
        ink: Ink::Data,
        outer: Prim::Rect([x0 + edge, y0 + edge, x1 - edge, y1 - edge]),
        hole: Some(Prim::Plus(
            [cx - arm, cy - arm, cx + arm, cy + arm],
            3.3 * part,
        )),
    }
}

/// The ring and the centre of a finder (`size` 7) or alignment (`size` 5)
/// pattern whose top-left corner is (`x0`, `y0`): a ring one module wide
/// around a square one module in from it, and the centre inside.
fn eye_items(shape: EyeShape, x0: f32, y0: f32, size: usize, out: &mut Vec<Item>) {
    let s = size as f32;
    let at = |inset: usize| {
        let i = inset as f32;
        let b = [x0 + i, y0 + i, x0 + s - i, y0 + s - i];
        match shape {
            EyeShape::Square => Prim::Rect(b),
            EyeShape::Rounded => {
                // Concentric corners, a ring one module wide; the centre of a
                // 5 by 5 pattern is a single module.
                let r = match (size, inset) {
                    (7, 0) => 2.0,
                    (7, _) => 1.0,
                    (_, 0) => 1.5,
                    _ => 0.5,
                };
                Prim::Round(b, [r; 4])
            }
            EyeShape::Circle => Prim::Circle([x0 + s / 2.0, y0 + s / 2.0, s / 2.0 - i]),
        }
    };
    out.push(Item {
        ink: Ink::Eye,
        outer: at(0),
        hole: Some(at(1)),
    });
    out.push(Item {
        ink: Ink::Eye,
        outer: at(2),
        hole: None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, encode};

    #[test]
    fn the_swiss_cross_fits_the_largest_qr_bill_version() {
        // The encoder's version search for SwissQR relies on it.
        assert!(super::cross_fits(25));
    }

    fn options(style: Style) -> RenderOptions {
        RenderOptions {
            style,
            ..RenderOptions::default()
        }
    }

    fn message<T>(r: Result<T>) -> String {
        match r {
            Err(Error::InvalidOption(m)) => m,
            Err(e) => panic!("{e}"),
            Ok(_) => panic!("expected an option error"),
        }
    }

    fn logo(size: f32) -> Logo {
        Logo {
            size,
            ..Logo::new(8, 8, vec![255; 8 * 8 * 4])
        }
    }

    fn with_logo(version: Option<u8>, ecc: Option<u8>) -> Symbol {
        let o = Options {
            logo: true,
            version,
            ecc,
            ..Options::default()
        };
        encode(Format::QrCode, b"x", &o).unwrap()
    }

    #[test]
    fn contrast_ratios_follow_wcag() {
        let black = luminance([0.0; 3]);
        let white = luminance([255.0; 3]);
        assert!((contrast(black, white) - 21.0).abs() < 1e-3);
        // #767676 on white is the classic 4.54:1.
        let gray = luminance([118.0; 3]);
        assert!((contrast(gray, white) - 4.54).abs() < 0.01);
    }

    #[test]
    fn plain_style_has_no_plan() {
        let symbol = encode(Format::QrCode, b"x", &Options::default()).unwrap();
        let o = RenderOptions::default();
        assert!(plan(&symbol, &o).unwrap().is_none());
    }

    #[test]
    fn other_formats_reject_styles() {
        let micro = encode(Format::MicroQrCode, b"1", &Options::default()).unwrap();
        let style = Style {
            eye_shape: EyeShape::Circle,
            ..Style::default()
        };
        let m = message(plan(&micro, &options(style)).map(|_| ()));
        assert!(m.ends_with("does not take `eye_shape`"), "{m}");
        let ean = encode(Format::Ean13, b"400638133393", &Options::default()).unwrap();
        let style = Style {
            module_shape: ModuleShape::Dots,
            ..Style::default()
        };
        let m = message(plan(&ean, &options(style)).map(|_| ()));
        assert!(m.ends_with("does not take `module_shape`"), "{m}");
    }

    #[test]
    fn low_contrast_and_mixed_polarity_are_rejected() {
        let symbol = encode(Format::QrCode, b"x", &Options::default()).unwrap();
        let style = Style {
            eye_shape: EyeShape::Rounded,
            ..Style::default()
        };
        let o = RenderOptions {
            foreground: [200, 200, 200, 255],
            ..options(style.clone())
        };
        assert!(message(plan(&symbol, &o).map(|_| ())).starts_with("foreground has a contrast"));
        let o = options(Style {
            eye_color: Some([240, 240, 240, 255]),
            ..style
        });
        assert!(message(plan(&symbol, &o).map(|_| ())).starts_with("eye_color has a contrast"));
        // Dark and light eyes on mid gray: both contrast enough, but mixed.
        let mixed = RenderOptions {
            background: [128, 128, 128, 255],
            foreground: [0, 0, 0, 255],
            style: Style {
                eye_color: Some([255, 255, 255, 255]),
                ..Style::default()
            },
            ..RenderOptions::default()
        };
        let m = message(plan(&symbol, &mixed).map(|_| ()));
        assert!(m.contains("must be darker"), "{m}");
        // The same side is fine, and so is a light code on a dark ground.
        let light = RenderOptions {
            background: [20, 20, 20, 255],
            foreground: [255, 255, 255, 255],
            style: Style {
                eye_color: Some([255, 200, 0, 255]),
                ..Style::default()
            },
            ..RenderOptions::default()
        };
        assert!(plan(&symbol, &light).is_ok());
    }

    #[test]
    fn logo_needs_a_large_symbol_and_stays_in_the_budget() {
        let style = Style {
            logo: Some(logo(0.2)),
            ..Style::default()
        };
        let v1 = with_logo(None, None);
        let m = message(plan(&v1, &options(style.clone())).map(|_| ()));
        assert!(m.starts_with("logo is too large"), "{m}");

        let v20 = with_logo(Some(20), None);
        assert_eq!(v20.qr_info().unwrap().ecc, 3);
        let r = options(style.clone());
        let p = plan(&v20, &r).unwrap().unwrap();
        assert!(p.knock.iter().any(|&k| k));
        // The same logo is too much for level L.
        let l20 = with_logo(Some(20), Some(0));
        let m = message(plan(&l20, &options(style)).map(|_| ()));
        assert!(m.starts_with("logo is too large"), "{m}");
        let nan = Style {
            logo: Some(Logo {
                margin: f32::NAN,
                ..logo(0.2)
            }),
            ..Style::default()
        };
        assert!(message(plan(&v20, &options(nan)).map(|_| ())).contains("margin"));
    }

    #[test]
    fn logo_knockout_is_symmetric_whole_modules() {
        let symbol = with_logo(Some(20), None);
        for round in [false, true] {
            let style = Style {
                logo: Some(Logo { round, ..logo(0.2) }),
                ..Style::default()
            };
            let r = options(style);
            let p = plan(&symbol, &r).unwrap().unwrap();
            let n = p.matrix.width;
            for y in 0..n {
                for x in 0..n {
                    let k = p.knock[y * n + x];
                    assert_eq!(k, p.knock[(n - 1 - y) * n + (n - 1 - x)]);
                    assert_eq!(k, p.knock[x * n + y]);
                }
            }
        }
    }

    #[test]
    fn eye_items_keep_the_finder_proportions() {
        let runs = |s: &str| {
            let mut out: Vec<(char, usize)> = Vec::new();
            for c in s.chars() {
                match out.last_mut() {
                    Some((l, n)) if *l == c => *n += 1,
                    _ => out.push((c, 1)),
                }
            }
            out.iter().map(|&(_, n)| n).collect::<Vec<_>>()
        };
        for shape in [EyeShape::Square, EyeShape::Rounded, EyeShape::Circle] {
            let mut items = Vec::new();
            eye_items(shape, 0.0, 0.0, 7, &mut items);
            // Along the middle row and column: dark 1, light 1, dark 3, light
            // 1, dark 1 modules.
            for horizontal in [true, false] {
                let line: String = (0..70)
                    .map(|i| {
                        let t = i as f32 / 10.0 + 0.05;
                        let (u, v) = if horizontal { (t, 3.5) } else { (3.5, t) };
                        if items.iter().any(|it| it.contains(u, v)) {
                            '#'
                        } else {
                            '.'
                        }
                    })
                    .collect();
                assert_eq!(runs(&line), [10, 10, 30, 10, 10], "{shape:?}");
            }
        }
    }

    #[test]
    fn paths_close_and_reverse() {
        let mut s = String::new();
        Prim::Round([0.0, 0.0, 2.0, 2.0], [0.5, 0.0, 0.5, 0.0]).path(&mut s, false);
        assert_eq!(
            s,
            "M0.5 0H2V1.5A0.5 0.5 0 0 1 1.5 2H0V0.5A0.5 0.5 0 0 1 0.5 0z"
        );
        s.clear();
        Prim::Rect([0.0, 0.0, 1.0, 2.0]).path(&mut s, true);
        assert_eq!(s, "M0 0V2H1V0z");
    }

    fn rounded() -> Style {
        Style {
            eye_shape: EyeShape::Rounded,
            ..Style::default()
        }
    }

    #[test]
    fn contrast_composites_alpha_over_white() {
        let symbol = encode(Format::QrCode, b"x", &Options::default()).unwrap();
        // A fully transparent background is judged as white: black on it passes ...
        let o = RenderOptions {
            background: [0, 0, 0, 0],
            foreground: [0, 0, 0, 255],
            ..options(rounded())
        };
        assert!(plan(&symbol, &o).is_ok());
        // ... and white on it is white on white.
        let o = RenderOptions {
            background: [0, 0, 0, 0],
            foreground: [255, 255, 255, 255],
            ..options(rounded())
        };
        assert!(message(plan(&symbol, &o).map(|_| ())).starts_with("foreground has a contrast"));
        // A translucent foreground shows as the lighter color it makes over the
        // background: black at alpha 100 is gray 155 on white, 2.78:1.
        let o = RenderOptions {
            foreground: [0, 0, 0, 100],
            ..options(rounded())
        };
        let m = message(plan(&symbol, &o).map(|_| ()));
        assert!(m.starts_with("foreground has a contrast of 2.78:1"), "{m}");
        let o = RenderOptions {
            foreground: [0, 0, 0, 200],
            ..options(rounded())
        };
        assert!(plan(&symbol, &o).is_ok());
        // The eye color is composited too.
        let o = RenderOptions {
            style: Style {
                eye_color: Some([0, 0, 0, 100]),
                ..rounded()
            },
            ..RenderOptions::default()
        };
        assert!(message(plan(&symbol, &o).map(|_| ())).starts_with("eye_color has a contrast"));
        // A half-transparent black background is gray 127 over white; white
        // on it is 4.0:1 and lighter than it, black is darker: mixed.
        let o = RenderOptions {
            background: [0, 0, 0, 128],
            foreground: [255, 255, 255, 255],
            style: Style {
                eye_color: Some([0, 0, 0, 255]),
                ..Style::default()
            },
            ..RenderOptions::default()
        };
        assert!(message(plan(&symbol, &o).map(|_| ())).contains("must be darker"));
    }

    #[test]
    fn tunable_constants_are_pinned() {
        // The documented guard rails (docs/GENERATING_BARCODES.md, "Styled QR
        // codes"); change both together.
        assert_eq!(ECC_FRACTION, [0.07, 0.15, 0.25, 0.30]);
        assert!((LOGO_AREA_SHARE - 0.5).abs() < f32::EPSILON);
        assert_eq!(LOGO_BLOCK_SHARE, 4);
        assert!((MIN_CONTRAST - 3.0).abs() < f32::EPSILON);
        assert!((DEFAULT_LOGO_SIZE - 0.2).abs() < f32::EPSILON);
        assert!((DEFAULT_LOGO_MARGIN - 1.0).abs() < f32::EPSILON);
        assert!((DOT_DIAMETER - 0.9).abs() < f32::EPSILON);
        assert!((SWISS_CROSS_SIZE - 7.0 / 46.0).abs() < f32::EPSILON);
        assert!((SWISS_CROSS_MARGIN - 1.0).abs() < f32::EPSILON);
        assert_eq!(MAX_LOGO_PIXELS, 4096 * 4096);
        assert_eq!(MAX_LOGO_SIDE, 8192);
    }

    #[test]
    fn logo_pixel_count_is_capped() {
        let v20 = with_logo(Some(20), None);
        let big = |w: u32, h: u32| Style {
            logo: Some(Logo::new(w, h, vec![0; w as usize * h as usize * 4])),
            ..Style::default()
        };
        assert!(plan(&v20, &options(big(4096, 4096))).is_ok());
        let m = message(plan(&v20, &options(big(4097, 4096))).map(|_| ()));
        assert!(m.contains("pixels but at most 16777216"), "{m}");
        let m = message(plan(&v20, &options(big(8192, 8192))).map(|_| ()));
        assert!(m.contains("at most"), "{m}");
    }

    /// Whether any item draws at (`u`, `v`).
    fn drawn(items: &[Item], u: f32, v: f32) -> bool {
        items.iter().any(|item| item.contains(u, v))
    }

    #[test]
    fn nothing_is_drawn_in_the_hole_of_a_logo() {
        // Versions whose middle is an alignment pattern or has one nearby, with
        // every eye shape: no item reaches a module the logo knocked out, and an
        // alignment pattern with a knocked module is not drawn as an eye.
        let mut hidden = 0;
        let mut partly = 0;
        for version in [7, 8, 13, 14, 20, 21] {
            let symbol = with_logo(Some(version), None);
            for eye_shape in [EyeShape::Square, EyeShape::Rounded, EyeShape::Circle] {
                for (round, size) in [(false, 0.2), (true, 0.25), (false, 0.3)] {
                    let style = Style {
                        eye_shape,
                        module_shape: ModuleShape::Dots,
                        logo: Some(Logo {
                            round,
                            ..logo(size)
                        }),
                        ..Style::default()
                    };
                    let r = options(style);
                    let Ok(Some(p)) = plan(&symbol, &r) else {
                        continue;
                    };
                    let items = p.items();
                    let side = p.matrix.width;
                    for y in 0..side {
                        for x in 0..side {
                            if p.knock[y * side + x] {
                                let (u, v) = (x as f32 + 0.5, y as f32 + 0.5);
                                assert!(
                                    !drawn(&items, u, v),
                                    "v{version} {eye_shape:?} ({x}, {y})"
                                );
                            }
                        }
                    }
                    let eyes = p.alignment_eyes();
                    for &(cx, cy) in &p.qr.alignment {
                        let knocked = (cy - 2..=cy + 2)
                            .flat_map(|y| (cx - 2..=cx + 2).map(move |x| (x, y)))
                            .filter(|&(x, y)| p.knock[y * side + x])
                            .count();
                        assert_eq!(eyes.contains(&(cx, cy)), knocked == 0);
                        match knocked {
                            25 => hidden += 1,
                            0 => {}
                            _ => partly += 1,
                        }
                    }
                }
            }
        }
        assert!(hidden > 0, "no test covers a hidden alignment pattern");
        assert!(
            partly > 0,
            "no test covers a partly hidden alignment pattern"
        );
    }

    #[test]
    fn circle_plus_and_dot_paths_are_pinned() {
        let mut s = String::new();
        Prim::Circle([1.0, 1.0, 1.0]).path(&mut s, false);
        assert_eq!(s, "M0 1A1 1 0 1 1 2 1A1 1 0 1 1 0 1z");
        s.clear();
        Prim::Circle([1.0, 1.0, 1.0]).path(&mut s, true);
        assert_eq!(s, "M0 1A1 1 0 1 0 2 1A1 1 0 1 0 0 1z");
        // A dot of a module at (3, 2): 0.9 across.
        s.clear();
        Prim::Circle([3.5, 2.5, DOT_DIAMETER / 2.0]).path(&mut s, false);
        assert_eq!(
            s,
            "M3.05 2.5A0.45 0.45 0 1 1 3.95 2.5A0.45 0.45 0 1 1 3.05 2.5z"
        );
        s.clear();
        Prim::Plus([0.0, 0.0, 6.0, 6.0], 2.0).path(&mut s, false);
        assert_eq!(s, "M2 0L4 0L4 2L6 2L6 4L4 4L4 6L2 6L2 4L0 4L0 2L2 2z");
        s.clear();
        Prim::Plus([0.0, 0.0, 6.0, 6.0], 2.0).path(&mut s, true);
        assert_eq!(s, "M2 2L0 2L0 4L2 4L2 6L4 6L4 4L6 4L6 2L4 2L4 0L2 0z");
        // The plus contains its arms and not its corners.
        let plus = Prim::Plus([0.0, 0.0, 6.0, 6.0], 2.0);
        assert!(plus.contains(3.0, 0.5) && plus.contains(0.5, 3.0) && plus.contains(3.0, 3.0));
        assert!(!plus.contains(0.5, 0.5) && !plus.contains(5.5, 5.5));
    }

    #[test]
    fn swiss_cross_versions_are_pinned() {
        // The cross is 7 of 46 mm with one module around it. It passes the
        // guard rails at level M for version 10, 11, 13, 15 and from 17 up to
        // the QR-bill limit of 25 (not every version: the block layouts
        // differ). A module of 46 mm is 0.41 mm at version 24 and 0.39 mm at 25,
        // the specification's own limit.
        let fits: Vec<usize> = (1..=25).filter(|&v| cross_fits(v)).collect();
        assert_eq!(fits, [10, 11, 13, 15, 17, 18, 19, 20, 21, 22, 23, 24, 25]);
        assert!(46.0 / f64::from(17 + 4 * 24) >= 0.4);
    }

    const MINIMAL_BILL: &str = "SPC\n0200\n1\nCH4431999123000889012\nS\nMax Muster\nMusterstrasse\n1\n8000\nZuerich\nCH\n\n\n\n\n\n\n\n100.00\nCHF\n\n\n\n\n\n\n\nNON\n\n\nEPD";

    fn bill(text: &str, cross: bool) -> crate::Result<Symbol> {
        let o = Options {
            variant: Some(Variant::SwissQr),
            swiss_cross: cross,
            ..Options::default()
        };
        encode(Format::QrCode, text.as_bytes(), &o)
    }

    #[test]
    fn swiss_cross_makes_the_encoder_pick_a_version_that_carries_it() {
        let cross = RenderOptions {
            style: Style {
                swiss_cross: true,
                ..Style::default()
            },
            ..RenderOptions::default()
        };
        // Without the option a minimal bill is too small for the cross.
        let natural = bill(MINIMAL_BILL, false).unwrap();
        let version = usize::from(natural.qr_info().unwrap().version);
        assert!(version < 10, "a minimal bill is a small code: {version}");
        let m = message(plan(&natural, &cross).map(|_| ()));
        assert!(m.starts_with("the Swiss cross is too large"), "{m}");
        assert!(m.contains("Options::swiss_cross"), "{m}");
        // With it the encoder takes the smallest version that fits.
        let fitted = bill(MINIMAL_BILL, true).unwrap();
        let info = fitted.qr_info().unwrap();
        assert_eq!((info.version, info.ecc), (10, 1));
        assert!(plan(&fitted, &cross).unwrap().is_some());
        // Texts of other lengths: every result passes, and no smaller version
        // from the natural one up would have.
        for extra in [0, 40, 120, 250, 400, 600] {
            let text = format!("{MINIMAL_BILL}\n{}", "X".repeat(extra));
            let natural = bill(&text, false).unwrap().qr_info().unwrap().version;
            let fitted = bill(&text, true).unwrap();
            let v = fitted.qr_info().unwrap().version;
            assert!(plan(&fitted, &cross).is_ok(), "{extra}");
            assert!((usize::from(natural)..usize::from(v)).all(|k| !cross_fits(k)));
            assert!(v >= natural);
        }
    }

    #[test]
    fn swiss_cross_option_is_only_for_swiss_qr() {
        let o = Options {
            swiss_cross: true,
            ..Options::default()
        };
        assert!(message(encode(Format::QrCode, b"x", &o).map(|_| ())).contains("SwissQR"));
        let epc = Options {
            variant: Some(Variant::EpcQr),
            ..o.clone()
        };
        assert!(encode(Format::QrCode, b"BCD\n", &epc).is_err());
        let ean = Options { variant: None, ..o };
        assert!(encode(Format::Ean13, b"400638133393", &ean).is_err());
        // Too much text for version 25 stays an error, with or without the cross.
        let long = format!("{MINIMAL_BILL}\n{}", "X".repeat(1500));
        for cross in [false, true] {
            assert!(matches!(bill(&long, cross), Err(Error::DataTooLong)));
        }
    }
}
