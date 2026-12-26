//! Drawing of a styled QR Code ([`crate::style`]): the raster renderer,
//! which samples the shapes of the plan through the same module-to-pixel
//! mapping as the plain renderer, and the SVG layers made of the same shapes.

// Pixel and module coordinates move between `usize`, `u32` and `f32`; images are limited to
// 16384 pixels a side and symbols to 177 modules, far below 2^24.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::fmt::Write as _;

use crate::png;
use crate::render::{Image, Layout};
use crate::style::{Ink, Item, Logo, LogoBox, Plan, n};
use crate::svg::paint;

/// Samples per pixel along each axis: at least 4, more for small modules.
fn samples(module_size: f32) -> usize {
    (8.0 / module_size).ceil().clamp(4.0, 8.0) as usize
}

/// A logo scaled to about the size it is drawn at, premultiplied, 0-255.
struct Texture {
    w: usize,
    h: usize,
    texels: Vec<[f32; 4]>,
}

impl Texture {
    /// Box-filter `logo` down by whole factors to between 1 and 2 times
    /// `target` pixels, so that bilinear lookups see every source pixel.
    fn new(logo: &Logo, target: (f32, f32)) -> Self {
        let (sw, sh) = (logo.width as usize, logo.height as usize);
        let factor = |source: usize, wanted: f32| {
            ((source as f32 / wanted.max(1.0)).floor() as usize).max(1)
        };
        let (fx, fy) = (factor(sw, target.0), factor(sh, target.1));
        let (w, h) = (sw.div_ceil(fx), sh.div_ceil(fy));
        let mut texels = vec![[0.0; 4]; w * h];
        for (ty, row) in texels.chunks_mut(w).enumerate() {
            for (tx, texel) in row.iter_mut().enumerate() {
                let (x1, y1) = (((tx + 1) * fx).min(sw), ((ty + 1) * fy).min(sh));
                let mut sum = [0.0f32; 4];
                for y in ty * fy..y1 {
                    for x in tx * fx..x1 {
                        let p = &logo.rgba[(y * sw + x) * 4..][..4];
                        let a = f32::from(p[3]) / 255.0;
                        for k in 0..3 {
                            sum[k] += f32::from(p[k]) * a;
                        }
                        sum[3] += f32::from(p[3]);
                    }
                }
                let count = ((x1 - tx * fx) * (y1 - ty * fy)) as f32;
                *texel = sum.map(|v| v / count);
            }
        }
        Self { w, h, texels }
    }

    /// Bilinear lookup at (`s`, `t`) in 0..1 across the image, premultiplied.
    fn sample(&self, s: f32, t: f32) -> [f32; 4] {
        let x = (s * self.w as f32 - 0.5).clamp(0.0, (self.w - 1) as f32);
        let y = (t * self.h as f32 - 0.5).clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let at = |x: usize, y: usize| self.texels[y * self.w + x];
        let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
        std::array::from_fn(|k| {
            let top = a[k] + (b[k] - a[k]) * fx;
            let bottom = c[k] + (d[k] - c[k]) * fx;
            top + (bottom - top) * fy
        })
    }
}

/// Which shapes touch each module cell.
struct Index<'a> {
    items: &'a [Item],
    side: usize,
    cells: Vec<Vec<u32>>,
}

impl<'a> Index<'a> {
    fn new(items: &'a [Item], side: usize) -> Self {
        let mut cells = vec![Vec::new(); side * side];
        let last = side as f32;
        for (i, item) in items.iter().enumerate() {
            let [x0, y0, x1, y1] = item.outer.bounds();
            let range = |lo: f32, hi: f32| {
                (lo.clamp(0.0, last).floor() as usize)..(hi.clamp(0.0, last).ceil() as usize)
            };
            for y in range(y0, y1) {
                for x in range(x0, x1) {
                    cells[y * side + x].push(i as u32);
                }
            }
        }
        Self { items, side, cells }
    }

    /// The ink at (`u`, `v`) in modules from the symbol's corner.
    fn ink_at(&self, u: f32, v: f32) -> Option<Ink> {
        if !(u >= 0.0 && v >= 0.0 && u < self.side as f32 && v < self.side as f32) {
            return None;
        }
        self.cells[v as usize * self.side + u as usize]
            .iter()
            .map(|&i| &self.items[i as usize])
            .find(|item| item.contains(u, v))
            .map(|item| item.ink)
    }
}

/// Whether (`u`, `v`) is inside the logo.
fn in_logo(b: &LogoBox, u: f32, v: f32) -> bool {
    let [x0, y0, x1, y1] = b.rect;
    if !(u >= x0 && u < x1 && v >= y0 && v < y1) {
        return false;
    }
    if !b.round {
        return true;
    }
    let (cx, cy) = (f32::midpoint(x0, x1), f32::midpoint(y0, y1));
    let (rx, ry) = ((x1 - x0) / 2.0, (y1 - y0) / 2.0);
    ((u - cx) / rx).powi(2) + ((v - cy) / ry).powi(2) <= 1.0
}

/// Colors a styled render draws in; alpha is straight.
pub(crate) struct Colors {
    pub fg: [u8; 4],
    pub eye: [u8; 4],
    pub bg: [u8; 4],
}

/// Pixel (`fx`, `fy`) of the finished image, padding included, to module
/// coordinates from the symbol's corner; `None` outside the drawing. It
/// inverts the transforms of the plain renderer: padding, the turn about the
/// canvas centre (or by quarters) and the offset of the drawing.
fn mapper(l: &Layout) -> impl Fn(f32, f32) -> Option<(f32, f32)> + '_ {
    let (w, h) = l.image;
    let s = l.s;
    let art = &l.art;
    let (left, top) = (f32::from(art.margin.left), f32::from(art.margin.top));
    let (mw, mh) = crate::render::extent(art);
    let (sin, cos) = l.turn.to_radians().sin_cos();
    let (pad_x, pad_y) = (l.pad.left as f32, l.pad.top as f32);
    move |fx, fy| {
        let (x, y) = (fx - pad_x, fy - pad_y);
        if !(x >= 0.0 && y >= 0.0 && x < w as f32 && y < h as f32) {
            return None;
        }
        let (a, b) = match l.quarters {
            Some(0) => (x, y),
            Some(1) => (y, l.pivot.1 - x),
            Some(2) => (l.pivot.0 - x, l.pivot.1 - y),
            Some(_) => (l.pivot.0 - y, x),
            None => {
                let (dx, dy) = (x - w as f32 / 2.0, y - h as f32 / 2.0);
                let (ox, oy) = (mw / 2.0 - left, mh / 2.0 - top);
                return Some((
                    (dx * cos + dy * sin) / s + ox,
                    (dy * cos - dx * sin) / s + oy,
                ));
            }
        };
        Some(((a - l.offset.0) / s - left, (b - l.offset.1) / s - top))
    }
}

/// The styled code as an RGBA image of the size of `l` with its padding. The
/// logo is left out without `logo`.
pub(crate) fn raster(plan: &Plan, l: &Layout, colors: &Colors, logo: bool) -> Image {
    let items = plan.items();
    let index = Index::new(&items, plan.matrix.width);
    let texture = match (&plan.style.logo, &plan.logo) {
        (Some(src), Some(b)) if logo => {
            let [x0, y0, x1, y1] = b.rect;
            Some((Texture::new(src, ((x1 - x0) * l.s, (y1 - y0) * l.s)), b))
        }
        _ => None,
    };
    let (full_w, full_h) = l.full();
    let s = l.s;
    let to_module = mapper(l);
    let premultiplied = |c: [u8; 4]| {
        let a = f32::from(c[3]) / 255.0;
        [
            f32::from(c[0]) * a,
            f32::from(c[1]) * a,
            f32::from(c[2]) * a,
            f32::from(c[3]),
        ]
    };
    let (bg, fg, eye) = (
        premultiplied(colors.bg),
        premultiplied(colors.fg),
        premultiplied(colors.eye),
    );
    // `top` over `under`, both premultiplied.
    let cover = |top: [f32; 4], under: [f32; 4]| -> [f32; 4] {
        let keep = 1.0 - top[3] / 255.0;
        std::array::from_fn(|k| top[k] + under[k] * keep)
    };
    let n = samples(s);
    let step = 1.0 / n as f32;
    let total = (n * n) as f32;
    let mut data = Vec::with_capacity(full_w * full_h * 4);
    for py in 0..full_h {
        for px in 0..full_w {
            let mut sum = [0.0f32; 4];
            for sy in 0..n {
                let fy = py as f32 + (sy as f32 + 0.5) * step;
                for sx in 0..n {
                    let fx = px as f32 + (sx as f32 + 0.5) * step;
                    let mut colour = bg;
                    if let Some((u, v)) = to_module(fx, fy) {
                        match index.ink_at(u, v) {
                            Some(Ink::Data) => colour = cover(fg, bg),
                            Some(Ink::Eye) => colour = cover(eye, bg),
                            None => {}
                        }
                        if let Some((tex, b)) = texture.as_ref().filter(|(_, b)| in_logo(b, u, v)) {
                            let [x0, y0, x1, y1] = b.rect;
                            let t = tex.sample((u - x0) / (x1 - x0), (v - y0) / (y1 - y0));
                            colour = cover(t, colour);
                        }
                    }
                    for k in 0..4 {
                        sum[k] += colour[k];
                    }
                }
            }
            let alpha = sum[3] / total;
            if alpha <= 0.0 {
                data.extend([colors.bg[0], colors.bg[1], colors.bg[2], 0]);
                continue;
            }
            let scale = 255.0 / sum[3];
            let channel = |k: usize| (sum[k] * scale).round().clamp(0.0, 255.0) as u8;
            data.extend([
                channel(0),
                channel(1),
                channel(2),
                alpha.round().clamp(0.0, 255.0) as u8,
            ]);
        }
    }
    Image {
        width: full_w,
        height: full_h,
        channels: 4,
        data,
    }
}

/// The SVG layers of the code in module units: the data shapes, the eyes and
/// the logo. The caller's group sets the foreground fill.
pub(crate) fn svg_layers(plan: &Plan, out: &mut String) {
    let items = plan.items();
    for (ink, color) in [(Ink::Data, plan.fg), (Ink::Eye, plan.eye)] {
        let mut d = String::new();
        for item in items.iter().filter(|i| i.ink == ink) {
            item.path(&mut d);
        }
        if !d.is_empty() {
            let _ = write!(out, "<path {} d=\"{d}\"/>", paint("fill", color));
        }
    }
    let (Some(logo), Some(b)) = (&plan.style.logo, &plan.logo) else {
        return;
    };
    let [x0, y0, x1, y1] = b.rect;
    let image = Image {
        width: logo.width as usize,
        height: logo.height as usize,
        channels: 4,
        data: logo.rgba.clone(),
    };
    let uri = base64(&png::png(&image, None));
    let (w, h) = (n(x1 - x0), n(y1 - y0));
    let (x, y) = (n(x0), n(y0));
    // The clip's id comes from everything the logo layer is made of, so two
    // different SVGs inlined in one page never share an id (identical logos
    // share one, and then also one clip path).
    let mut clip = String::new();
    let mut attr = String::new();
    if b.round {
        let (cx, cy) = (f32::midpoint(x0, x1), f32::midpoint(y0, y1));
        let (rx, ry) = ((x1 - x0) / 2.0, (y1 - y0) / 2.0);
        let (cy, left, right) = (n(cy), n(cx - rx), n(cx + rx));
        let (rx, ry) = (n(rx), n(ry));
        let d = format!("M{left} {cy}A{rx} {ry} 0 1 1 {right} {cy}A{rx} {ry} 0 1 1 {left} {cy}z");
        let id = format!("logo-{:016x}", fnv1a(&[d.as_bytes(), uri.as_bytes()]));
        let _ = write!(clip, "<clipPath id=\"{id}\"><path d=\"{d}\"/></clipPath>");
        let _ = write!(attr, " clip-path=\"url(#{id})\"");
    }
    let _ = write!(
        out,
        "{clip}<image x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" preserveAspectRatio=\"none\"{attr} href=\"data:image/png;base64,{uri}\" xlink:href=\"data:image/png;base64,{uri}\"/>"
    );
}

/// 64-bit FNV-1a over the concatenation of `parts`: a stable, dependency-free
/// hash for element ids.
fn fnv1a(parts: &[&[u8]]) -> u64 {
    parts
        .iter()
        .flat_map(|p| p.iter())
        .fold(0xcbf2_9ce4_8422_2325, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
}

/// Standard base64 with padding.
pub(crate) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let v = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, &b)| acc | u32::from(b) << (16 - 8 * i));
        for k in 0..=chunk.len() {
            out.push(char::from(ALPHABET[(v >> (18 - 6 * k) & 63) as usize]));
        }
        for _ in chunk.len()..3 {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::{Colors, Index, base64, raster};
    use crate::render::{RenderOptions, layout};
    use crate::style::{EyeShape, Ink, Logo, ModuleShape, Plan, Style, plan};
    use crate::symbol::Symbol;
    use crate::{Format, Options, Variant, encode, svg};

    #[test]
    fn base64_matches_the_rfc_vectors() {
        for (input, want) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), want);
        }
    }

    // ---- path data back into geometry

    /// The polygons of path data made of the absolute commands `M H V L A z`
    /// the writer emits; circular arcs are flattened.
    fn polygons(d: &str) -> Vec<Vec<(f32, f32)>> {
        let mut tokens = Vec::new();
        let mut number = String::new();
        let flush = |number: &mut String, tokens: &mut Vec<String>| {
            if !number.is_empty() {
                tokens.push(std::mem::take(number));
            }
        };
        for c in d.chars() {
            match c {
                '0'..='9' | '.' | '-' => number.push(c),
                ' ' | ',' => flush(&mut number, &mut tokens),
                _ => {
                    flush(&mut number, &mut tokens);
                    tokens.push(c.to_string());
                }
            }
        }
        flush(&mut number, &mut tokens);
        let mut out: Vec<Vec<(f32, f32)>> = Vec::new();
        let mut at = (0.0, 0.0);
        let mut i = 0;
        let num = |i: &mut usize| {
            *i += 1;
            tokens[*i - 1].parse::<f32>().expect("number")
        };
        while i < tokens.len() {
            let command = tokens[i].clone();
            i += 1;
            match command.as_str() {
                "M" => {
                    at = (num(&mut i), num(&mut i));
                    out.push(vec![at]);
                }
                "H" => {
                    at.0 = num(&mut i);
                    out.last_mut().unwrap().push(at);
                }
                "V" => {
                    at.1 = num(&mut i);
                    out.last_mut().unwrap().push(at);
                }
                "L" => {
                    at = (num(&mut i), num(&mut i));
                    out.last_mut().unwrap().push(at);
                }
                "A" => {
                    let (r, _ry, _rot) = (num(&mut i), num(&mut i), num(&mut i));
                    let (large, sweep) = (num(&mut i) > 0.5, num(&mut i) > 0.5);
                    let to = (num(&mut i), num(&mut i));
                    // Centre of the circle through both points (SVG 1.1, F.6.5).
                    let (hx, hy) = ((at.0 - to.0) / 2.0, (at.1 - to.1) / 2.0);
                    let d2 = hx * hx + hy * hy;
                    let coef = ((r * r - d2) / d2).max(0.0).sqrt();
                    let sign = if large == sweep { -1.0 } else { 1.0 };
                    let (cx, cy) = (
                        sign * coef * hy + f32::midpoint(at.0, to.0),
                        -sign * coef * hx + f32::midpoint(at.1, to.1),
                    );
                    let start = (at.1 - cy).atan2(at.0 - cx);
                    let mut delta = (to.1 - cy).atan2(to.0 - cx) - start;
                    if !sweep && delta > 0.0 {
                        delta -= TAU;
                    } else if sweep && delta < 0.0 {
                        delta += TAU;
                    }
                    for k in 1..=48 {
                        let a = start + delta * k as f32 / 48.0;
                        out.last_mut()
                            .unwrap()
                            .push((cx + r * a.cos(), cy + r * a.sin()));
                    }
                    at = to;
                }
                "z" => {}
                other => panic!("unexpected path command {other}"),
            }
        }
        out
    }

    /// A polygon with its bounding box `[x0, y0, x1, y1]`.
    struct Poly {
        points: Vec<(f32, f32)>,
        bounds: [f32; 4],
    }

    fn with_bounds(polys: Vec<Vec<(f32, f32)>>) -> Vec<Poly> {
        polys
            .into_iter()
            .map(|points| {
                let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                for &(x, y) in &points {
                    bounds = [
                        bounds[0].min(x),
                        bounds[1].min(y),
                        bounds[2].max(x),
                        bounds[3].max(y),
                    ];
                }
                Poly { points, bounds }
            })
            .collect()
    }

    /// Non-zero winding of `polys` at (`u`, `v`).
    fn winding(polys: &[Poly], u: f32, v: f32) -> i32 {
        let mut w = 0;
        for Poly { points, bounds } in polys {
            if u < bounds[0] || u > bounds[2] || v < bounds[1] || v > bounds[3] {
                continue;
            }
            for (k, &(x0, y0)) in points.iter().enumerate() {
                let (x1, y1) = points[(k + 1) % points.len()];
                let side = (x1 - x0) * (v - y0) - (u - x0) * (y1 - y0);
                if y0 <= v && y1 > v && side > 0.0 {
                    w += 1;
                } else if y0 > v && y1 <= v && side < 0.0 {
                    w -= 1;
                }
            }
        }
        w
    }

    fn sample_symbol(version: u8) -> Symbol {
        let o = Options {
            version: Some(version),
            ecc: Some(3),
            ..Options::default()
        };
        encode(
            Format::QrCode,
            b"styled sample https://example.com/x?y=1",
            &o,
        )
        .unwrap()
    }

    const EYE: [u8; 4] = [200, 0, 0, 255];

    /// Styles that between them use every primitive: rectangles, rounded
    /// rectangles, circles (dots and circle eyes) and the plus of the cross.
    fn styles() -> Vec<(String, Symbol, RenderOptions)> {
        let mut cases = Vec::new();
        for (module_shape, eye_shape) in [
            (ModuleShape::Square, EyeShape::Square),
            (ModuleShape::Rounded, EyeShape::Rounded),
            (ModuleShape::Dots, EyeShape::Circle),
            (ModuleShape::Dots, EyeShape::Rounded),
        ] {
            let style = Style {
                module_shape,
                eye_shape,
                eye_color: Some(EYE),
                ..Style::default()
            };
            cases.push((
                format!("{module_shape:?}/{eye_shape:?}"),
                sample_symbol(7),
                RenderOptions {
                    module_size: Some(4.0),
                    style,
                    ..RenderOptions::default()
                },
            ));
        }
        let cross = Options {
            variant: Some(Variant::SwissQr),
            swiss_cross: true,
            ..Options::default()
        };
        let text = "SPC\n0200\n1\nCH4431999123000889012\nS\nMax Muster\nMusterstrasse\n1\n8000\nZuerich\nCH\n\n\n\n\n\n\n\n100.00\nCHF\n\n\n\n\n\n\n\nNON\n\n\nEPD";
        cases.push((
            "swiss cross".into(),
            encode(Format::QrCode, text.as_bytes(), &cross).unwrap(),
            RenderOptions {
                module_size: Some(4.0),
                style: Style {
                    module_shape: ModuleShape::Dots,
                    eye_shape: EyeShape::Circle,
                    eye_color: Some(EYE),
                    swiss_cross: true,
                    ..Style::default()
                },
                ..RenderOptions::default()
            },
        ));
        cases
    }

    #[test]
    fn svg_paths_and_the_shared_items_cover_the_same_points() {
        for (name, symbol, options) in styles() {
            let p: Plan = plan(&symbol, &options).unwrap().unwrap();
            let items = p.items();
            let side = p.matrix.width as f32;
            for ink in [Ink::Data, Ink::Eye] {
                let mut d = String::new();
                for item in items.iter().filter(|i| i.ink == ink) {
                    item.path(&mut d);
                }
                let polys = with_bounds(polygons(&d));
                let index = Index::new(&items, p.matrix.width);
                let (mut points, mut wrong) = (0, 0);
                // A grid off the module edges, so no point sits on an outline.
                let steps = (side * 7.0) as usize;
                for iy in 0..steps {
                    for ix in 0..steps {
                        let (u, v) = (ix as f32 / 7.0 + 0.031, iy as f32 / 7.0 + 0.047);
                        let inside = index.ink_at(u, v) == Some(ink);
                        points += 1;
                        wrong += usize::from(inside != (winding(&polys, u, v) != 0));
                    }
                }
                assert!(
                    wrong * 2000 <= points,
                    "{name} {ink:?}: {wrong} of {points} differ"
                );
            }
        }
    }

    #[test]
    fn the_raster_fills_what_the_items_cover() {
        let colors = Colors {
            fg: [0, 0, 0, 255],
            eye: EYE,
            bg: [255, 255, 255, 255],
        };
        for (name, symbol, options) in styles() {
            let p = plan(&symbol, &options).unwrap().unwrap();
            let items = p.items();
            let l = layout(&symbol, &options).unwrap();
            let image = raster(&p, &l, &colors, true);
            let to_module = super::mapper(&l);
            let index = Index::new(&items, p.matrix.width);
            let ink_at = |fx: f32, fy: f32| to_module(fx, fy).and_then(|(u, v)| index.ink_at(u, v));
            let (mut checked, mut wrong) = (0, 0);
            for py in 0..image.height {
                for px in 0..image.width {
                    let (cx, cy) = (px as f32 + 0.5, py as f32 + 0.5);
                    let probes = [
                        (0.0, 0.0),
                        (-0.45, -0.45),
                        (0.45, -0.45),
                        (-0.45, 0.45),
                        (0.45, 0.45),
                    ];
                    let inks: Vec<_> = probes
                        .iter()
                        .map(|&(dx, dy)| ink_at(cx + dx, cy + dy))
                        .collect();
                    if inks.iter().any(|&i| i != inks[0]) {
                        continue; // an edge pixel: blended
                    }
                    let want = match inks[0] {
                        Some(Ink::Data) => colors.fg,
                        Some(Ink::Eye) => colors.eye,
                        None => colors.bg,
                    };
                    let got = &image.data[(py * image.width + px) * 4..][..4];
                    checked += 1;
                    wrong += usize::from(got.iter().zip(want).any(|(&g, w)| g.abs_diff(w) > 2));
                }
            }
            assert!(checked > 10_000, "{name}: only {checked} pixels checked");
            assert_eq!(wrong, 0, "{name}: {wrong} of {checked} pixels differ");
        }
    }

    // ---- SVG text

    fn logo_svg(rgba: [u8; 4], round: bool) -> String {
        let symbol = sample_symbol(20);
        let mut logo = Logo::new(4, 4, rgba.repeat(16));
        logo.round = round;
        let options = RenderOptions {
            module_mm: Some(0.41),
            dpi: Some(300.0),
            style: Style {
                logo: Some(logo),
                eye_shape: EyeShape::Rounded,
                ..Style::default()
            },
            ..RenderOptions::default()
        };
        svg::to_svg(&symbol, &options).unwrap()
    }

    fn clip_ids(svg: &str) -> Vec<&str> {
        svg.match_indices("<clipPath id=\"")
            .map(|(i, m)| {
                let rest = &svg[i + m.len()..];
                &rest[..rest.find('"').unwrap()]
            })
            .collect()
    }

    #[test]
    fn logo_clip_ids_are_unique_per_svg_and_deterministic() {
        let a = logo_svg([200, 30, 30, 255], true);
        let b = logo_svg([30, 30, 200, 255], true);
        assert_eq!(a, logo_svg([200, 30, 30, 255], true), "deterministic");
        let (ida, idb) = (clip_ids(&a), clip_ids(&b));
        assert_eq!((ida.len(), idb.len()), (1, 1));
        assert_ne!(
            ida[0], idb[0],
            "two SVGs in one page must not share a clip id"
        );
        assert!(a.contains(&format!("url(#{})", ida[0])));
        // A rectangular logo needs no clip path.
        assert_eq!(clip_ids(&logo_svg([200, 30, 30, 255], false)).len(), 0);
    }

    #[test]
    fn styled_svg_rounds_path_data_to_three_decimals_and_transforms_to_six() {
        for svg in [
            logo_svg([1, 2, 3, 255], true),
            logo_svg([1, 2, 3, 255], false),
        ] {
            // Path data and the logo's own box: 3 decimals at most.
            for attr in [" d=\"", " x=\"", " y=\"", " width=\"", " height=\""] {
                for (i, m) in svg.match_indices(attr) {
                    let value = &svg[i + m.len()..];
                    let value = &value[..value.find('"').unwrap()];
                    if attr != " width=\"" || !value.ends_with('%') {
                        for number in value.split(|c: char| !c.is_ascii_digit() && c != '.') {
                            let decimals = number.split_once('.').map_or(0, |(_, d)| d.len());
                            assert!(decimals <= 3, "{attr}{number}");
                        }
                    }
                }
            }
            // Transforms: 6 decimals at most.
            for (i, _) in svg.match_indices("transform=\"") {
                let value = &svg[i + 11..];
                let value = &value[..value.find('"').unwrap()];
                for number in value.split(|c: char| !c.is_ascii_digit() && c != '.') {
                    let decimals = number.split_once('.').map_or(0, |(_, d)| d.len());
                    assert!(decimals <= 6, "{value}");
                }
            }
        }
        // The scale of a module size that is not a round number keeps its
        // precision (0.41 mm at 300 dpi is 4.84251968 pixels), so it stays
        // consistent with the viewBox.
        assert!(logo_svg([1, 2, 3, 255], true).contains("scale(4.84252)"));
    }

    #[test]
    fn the_logo_image_has_href_and_xlink_href() {
        let svg = logo_svg([1, 2, 3, 255], false);
        let uri = |attr: &str| {
            let rest = &svg[svg.find(attr).unwrap() + attr.len()..];
            rest[..rest.find('"').unwrap()].to_owned()
        };
        let (href, xlink) = (uri(" href=\""), uri(" xlink:href=\""));
        assert!(href.starts_with("data:image/png;base64,"));
        assert_eq!(href, xlink);
        assert!(svg.contains("xmlns:xlink=\"http://www.w3.org/1999/xlink\""));
    }
}
