//! SVG output. Coordinates are in modules scaled by `module_size`, so the
//! document is exact at any zoom; dark runs of each row become one rectangle.

use std::fmt::Write as _;

use crate::hrt;
use crate::render::{RenderOptions, pixels, rotated_size};
use crate::symbol::{
    BULLSEYE, BULLSEYE_RADII, BitMatrix, DOT_FILL, HEX_FILL, HEX_HEIGHT, HEX_ROW, Symbol,
    SymbolKind,
};

/// SVG document of `symbol`, drawn as [`crate::render`] draws it with all of
/// `options`; color alpha becomes opacity. The text is paths, so no font is
/// needed.
#[must_use]
pub fn to_svg(symbol: &Symbol, options: &RenderOptions) -> String {
    let s = options.module_size;
    let art = hrt::art(symbol, options);
    let (qz, (w, h)) = (art.margin, art.size);
    let total_w = (f32::from(qz.left) + w + f32::from(qz.right)) * s;
    let total_h = (f32::from(qz.top) + h + f32::from(qz.bottom)) * s;
    let rotation = if options.rotation.is_finite() {
        options.rotation.rem_euclid(360.0)
    } else {
        0.0
    };
    let mut out = header(total_w, total_h, rotation, options.background);
    let _ = write!(
        out,
        r#"<g fill="{}" transform="translate({} {}) scale({s})">"#,
        color(options.foreground),
        f32::from(qz.left) * s,
        f32::from(qz.top) * s
    );
    if let Some(m) = &art.bars {
        out.push_str("<path d=\"");
        runs(&mut out, m);
        out.push_str("\"/>");
    } else if let SymbolKind::Dots(m) = &symbol.kind {
        // Each dot is a full circle drawn as two arcs.
        out.push_str("<path d=\"");
        let r = DOT_FILL / 2.0;
        for y in 0..m.height {
            for x in 0..m.width {
                if m.get(x, y) {
                    let (cx, cy) = (to_f32(x) + 0.5, to_f32(y) + 0.5);
                    let _ = write!(
                        out,
                        "M{} {cy}a{r} {r} 0 1 0 {} 0a{r} {r} 0 1 0 -{} 0z",
                        cx - r,
                        2.0 * r,
                        2.0 * r
                    );
                }
            }
        }
        out.push_str("\"/>");
    } else if let SymbolKind::Hexagonal(m) = &symbol.kind {
        out.push_str("<path d=\"");
        let (hw, q) = (0.5 * HEX_FILL, HEX_HEIGHT * HEX_FILL / 4.0);
        for row in 0..m.height {
            for col in 0..m.width {
                if !m.get(col, row) {
                    continue;
                }
                let shift = if row % 2 == 1 { 1.0 } else { 0.5 };
                let cx = to_f32(col) + shift;
                let cy = to_f32(row) * HEX_ROW + HEX_HEIGHT / 2.0;
                let _ = write!(
                    out,
                    "M{} {}l{hw} {q}v{}l-{hw} {q}l-{hw} -{q}v-{}z",
                    cx,
                    cy - 2.0 * q,
                    2.0 * q,
                    2.0 * q
                );
            }
        }
        out.push_str("\"/>");
        let (cx, cy) = BULLSEYE;
        // Dark rings lie between consecutive radii, starting from the outside.
        for k in [1, 3, 5] {
            let outer = BULLSEYE_RADII[k - 1];
            let inner = BULLSEYE_RADII[k];
            let r = f32::midpoint(outer, inner);
            let _ = write!(
                out,
                r#"<circle cx="{cx}" cy="{cy}" r="{r}" fill="none" stroke="{}" stroke-width="{}"/>"#,
                color(options.foreground),
                outer - inner
            );
        }
    }
    for run in &art.text {
        // Font pixels need not fall on pixels of the image, so smooth them.
        let _ = write!(
            out,
            r#"<path shape-rendering="geometricPrecision" transform="translate({} {}) scale({} {})" d=""#,
            run.x, run.y, run.px, run.py
        );
        runs(&mut out, &run.bits);
        out.push_str("\"/>");
    }
    out.push_str("</g>");
    if rotation != 0.0 {
        out.push_str("</g>");
    }
    out.push_str("</svg>");
    out
}

/// Path data for the dark cells of `m`, one rectangle per run in a row.
fn runs(out: &mut String, m: &BitMatrix) {
    for y in 0..m.height {
        let mut x = 0;
        while x < m.width {
            if m.get(x, y) {
                let start = x;
                while x < m.width && m.get(x, y) {
                    x += 1;
                }
                let _ = write!(out, "M{start} {y}h{}v1h-{}z", x - start, x - start);
            } else {
                x += 1;
            }
        }
    }
}

/// The `<svg>` element and background; for a rotation also the opening of a
/// group that turns the drawing about the centre of its bounding box.
fn header(w: f32, h: f32, rotation: f32, background: [u8; 4]) -> String {
    let mut out = String::new();
    if rotation == 0.0 {
        let _ = write!(
            out,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" shape-rendering="crispEdges">"#
        );
    } else {
        // Same canvas as the raster renderer: the rotated bounding box.
        let (cw, ch) = rotated_size(w, h, rotation.to_radians());
        let (cw, ch) = (pixels(cw, 1.0), pixels(ch, 1.0));
        let _ = write!(
            out,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{cw}" height="{ch}" viewBox="0 0 {cw} {ch}">"#
        );
    }
    let _ = write!(
        out,
        r#"<rect width="100%" height="100%" fill="{}"/>"#,
        color(background)
    );
    if rotation != 0.0 {
        let (cw, ch) = rotated_size(w, h, rotation.to_radians());
        let _ = write!(
            out,
            r#"<g transform="translate({} {}) rotate({rotation}) translate({} {})">"#,
            to_f32(pixels(cw, 1.0)) / 2.0,
            to_f32(pixels(ch, 1.0)) / 2.0,
            -w / 2.0,
            -h / 2.0
        );
    }
    out
}

// Symbol sizes stay far below 2^24, so the conversion is exact.
#[allow(clippy::cast_precision_loss)]
fn to_f32(v: usize) -> f32 {
    v as f32
}

fn color(c: [u8; 4]) -> String {
    if c[3] == 255 {
        format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
    } else {
        format!(
            "rgba({},{},{},{:.3})",
            c[0],
            c[1],
            c[2],
            f32::from(c[3]) / 255.0
        )
    }
}
