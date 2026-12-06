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
use crate::symbol::{BitMatrix, QuietZone, Symbol, SymbolKind};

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
    /// The image as a PNG file (gray or RGBA, 8 bits per channel).
    #[must_use]
    pub fn to_png(&self) -> Vec<u8> {
        crate::png::png(self)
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

/// Raster settings. Start from [`RenderOptions::default`] and set the fields
/// you need.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct RenderOptions {
    /// Pixels per module (the narrowest bar, or one matrix cell). Fractional
    /// values are allowed; edges are anti-aliased by exact area coverage.
    pub module_size: f32,
    /// Quiet zone in modules; `None` uses the symbol's recommended one.
    pub quiet_zone: Option<QuietZone>,
    /// Bar height in modules for linear symbols; `None` keeps the default.
    pub bar_height: Option<u16>,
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
    /// Clockwise rotation in degrees. The canvas grows to the bounding box of
    /// the rotated symbol and quiet zone; the corners use `background`.
    /// Multiples of 90 are exact pixel rotations.
    pub rotation: f32,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            module_size: 4.0,
            quiet_zone: None,
            bar_height: None,
            human_readable: false,
            guard_bars: None,
            asterisks: false,
            foreground: [0, 0, 0, 255],
            background: [255, 255, 255, 255],
            rotation: 0.0,
        }
    }
}

/// Module grid of a symbol: matrix codes as they are, linear codes as one
/// row repeated `bar_height` times, four-state bars on a grid of whole modules.
/// `MaxiCode` and `DotCode` are not drawn as square cells and return `None`.
#[must_use]
pub fn grid(symbol: &Symbol, bar_height: Option<u16>) -> Option<BitMatrix> {
    match &symbol.kind {
        SymbolKind::Matrix(m) => Some(m.clone()),
        SymbolKind::Linear(l) => {
            let row = l.modules();
            let height = usize::from(bar_height.unwrap_or(l.height).max(1));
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
#[must_use]
pub fn margins(symbol: &Symbol, options: &RenderOptions) -> QuietZone {
    hrt::art(symbol, options).margin
}

/// Dark coverage (0 = light, 1 = dark) of every pixel, row-major.
#[must_use]
pub fn coverage(symbol: &Symbol, options: &RenderOptions) -> (usize, usize, Vec<f32>) {
    let r = if options.rotation.is_finite() {
        options.rotation.rem_euclid(360.0)
    } else {
        0.0
    };
    let art = hrt::art(symbol, options);
    let s = options.module_size.max(1e-3);
    let quarter = (r / 90.0).round();
    if (r - quarter * 90.0).abs() < 1e-3 {
        let (w, h, cov) = upright(symbol, &art, s);
        return quarter_turns(w, h, &cov, quarter as u8 % 4);
    }
    rotated(symbol, &art, s, r.to_radians())
}

/// Size of the unrotated drawing in modules, margins included.
fn extent(art: &Art) -> (f32, f32) {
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
                && (v as usize) < m.height
                && m.get(u as usize, v as usize)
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
fn rotated(symbol: &Symbol, art: &Art, s: f32, angle: f32) -> (usize, usize, Vec<f32>) {
    let (mw, mh) = extent(art);
    let (cw, ch) = rotated_size(mw * s, mh * s, angle);
    let (w, h) = (pixels(cw, 1.0), pixels(ch, 1.0));
    let (sin, cos) = angle.sin_cos();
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

/// Unrotated coverage.
fn upright(symbol: &Symbol, art: &Art, s: f32) -> (usize, usize, Vec<f32>) {
    let (mw, mh) = extent(art);
    let (w, h) = (pixels(mw, s), pixels(mh, s));
    let (left, top) = (f32::from(art.margin.left), f32::from(art.margin.top));
    let mut out = vec![0.0; w * h];
    if let Some(m) = &art.bars {
        add_grid(&mut out, w, m, (s, s), (left, top));
        for run in &art.text {
            let offset = ((left + run.x) / run.px, (top + run.y) / run.py);
            add_grid(&mut out, w, &run.bits, (s * run.px, s * run.py), offset);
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
                        (px as f32 + (sx as f32 + 0.5) * step) / s - left,
                        (py as f32 + (sy as f32 + 0.5) * step) / s - top,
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
#[must_use]
pub fn gray(symbol: &Symbol, options: &RenderOptions) -> Image {
    let (width, height, cov) = coverage(symbol, options);
    let (fg, bg) = (luma(options.foreground), luma(options.background));
    let data = cov.iter().map(|&c| blend(bg, fg, c)).collect();
    Image {
        width,
        height,
        channels: 1,
        data,
    }
}

/// RGBA image.
#[must_use]
pub fn rgba(symbol: &Symbol, options: &RenderOptions) -> Image {
    let (width, height, cov) = coverage(symbol, options);
    let mut data = Vec::with_capacity(cov.len() * 4);
    for &c in &cov {
        for k in 0..4 {
            data.push(blend(
                f32::from(options.background[k]),
                f32::from(options.foreground[k]),
                c,
            ));
        }
    }
    Image {
        width,
        height,
        channels: 4,
        data,
    }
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

/// Per output pixel along one axis: first module index and the area weight of
/// each module the pixel overlaps (weights sum to one).
struct AxisWeights {
    first: Vec<isize>,
    offsets: Vec<usize>,
    weights: Vec<f32>,
}

fn axis_weights(pixels: usize, s: f32, margin: f32) -> AxisWeights {
    let mut first = Vec::with_capacity(pixels);
    let mut offsets = Vec::with_capacity(pixels + 1);
    let mut weights = Vec::with_capacity(pixels * 2);
    offsets.push(0);
    for p in 0..pixels {
        let a = p as f32 / s - margin;
        let b = (p + 1) as f32 / s - margin;
        let span = b - a;
        let start = a.floor() as isize;
        first.push(start);
        let mut m = start;
        loop {
            let (lo, hi) = (m as f32, (m + 1) as f32);
            if lo >= b {
                break;
            }
            weights.push(((hi.min(b) - lo.max(a)) / span).max(0.0));
            m += 1;
        }
        offsets.push(weights.len());
    }
    AxisWeights {
        first,
        offsets,
        weights,
    }
}

/// Add the coverage of the cells of `m`, `s.0` pixels wide and `s.1` high,
/// with the first one `margin` cells from the image's top-left corner, to an
/// image `w` pixels wide.
fn add_grid(out: &mut [f32], w: usize, m: &BitMatrix, s: (f32, f32), margin: (f32, f32)) {
    let h = out.len() / w;
    // Only the pixels the cells reach.
    let end = |from: f32, cells: usize, size: f32, limit: usize| {
        pixels(from + cells as f32, size).min(limit)
    };
    let (x0, y0) = (
        ((margin.0 * s.0).max(0.0) as usize).min(w),
        ((margin.1 * s.1).max(0.0) as usize).min(h),
    );
    let (x1, y1) = (
        end(margin.0, m.width, s.0, w),
        end(margin.1, m.height, s.1, h),
    );
    let xs = axis_weights(w, s.0, margin.0);
    let ys = axis_weights(h, s.1, margin.1);
    let mut blended = vec![0.0f32; m.width];
    let mut last: Option<(isize, &[f32])> = None;
    for (py, row) in out.chunks_mut(w).enumerate().take(y1).skip(y0) {
        let wy = &ys.weights[ys.offsets[py]..ys.offsets[py + 1]];
        let fy = ys.first[py];
        if last != Some((fy, wy)) {
            // Vertical blend of the module rows this pixel row overlaps.
            blended.fill(0.0);
            for (k, &weight) in wy.iter().enumerate() {
                let Ok(y) = usize::try_from(fy + k.cast_signed()) else {
                    continue;
                };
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
                if let Ok(x) = usize::try_from(fx + k.cast_signed())
                    && x < m.width
                {
                    acc += weight * blended[x];
                }
            }
            *value += acc;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Format, Linear};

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

    #[test]
    fn integer_scale_is_exact() {
        let opts = RenderOptions {
            module_size: 2.0,
            quiet_zone: Some(QuietZone::default()),
            ..RenderOptions::default()
        };
        let img = gray(&bars(), &opts);
        assert_eq!((img.width, img.height), (10, 4));
        assert_eq!(&img.data[..10], &[0, 0, 255, 255, 0, 0, 0, 0, 255, 255]);
    }

    #[test]
    fn fractional_scale_blends_edges() {
        let opts = RenderOptions {
            module_size: 1.5,
            quiet_zone: Some(QuietZone::default()),
            ..RenderOptions::default()
        };
        let img = gray(&bars(), &opts);
        assert_eq!(img.width, 8);
        // Module edges at 1.5, 3, 6: pixel 1 is half dark.
        assert_eq!(&img.data[..8], &[0, 128, 255, 0, 0, 0, 255, 255]);
    }

    #[test]
    fn quarter_turns_are_exact() {
        let opts = RenderOptions {
            module_size: 2.0,
            quiet_zone: Some(QuietZone::default()),
            ..RenderOptions::default()
        };
        let base = gray(&bars(), &opts);
        let turned = |deg: f32| {
            gray(
                &bars(),
                &RenderOptions {
                    rotation: deg,
                    ..opts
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
            module_size: 4.0,
            rotation: 30.0,
            ..RenderOptions::default()
        };
        let sym = bars();
        let (w0, h0, cov0) = coverage(
            &sym,
            &RenderOptions {
                rotation: 0.0,
                ..opts
            },
        );
        let (w, h, cov) = coverage(&sym, &opts);
        let (ew, eh) = rotated_size(w0 as f32, h0 as f32, 30f32.to_radians());
        assert_eq!((w, h), (pixels(ew, 1.0), pixels(eh, 1.0)));
        // Rotation keeps the dark area.
        let (a, b): (f32, f32) = (cov0.iter().sum(), cov.iter().sum());
        assert!((a - b).abs() < 0.03 * a, "{a} vs {b}");
        assert!(crate::svg::to_svg(&sym, &opts).contains("rotate(30)"));
    }
}
