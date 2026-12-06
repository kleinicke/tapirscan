//! SVG output. Coordinates are in modules scaled by `module_size`, so the
//! document is exact at any zoom; dark runs of each row become one rectangle.

use std::fmt::Write as _;

use crate::Result;
use crate::render::{Layout, RenderOptions, layout};
use crate::symbol::{
    BULLSEYE, BULLSEYE_RADII, BitMatrix, DOT_FILL, HEX_FILL, HEX_HEIGHT, HEX_ROW, Symbol,
    SymbolKind,
};

/// SVG document of `symbol`, drawn as [`crate::render`] draws it with all of
/// `options`; color alpha becomes opacity. The text is paths, so no font is
/// needed. The document is as many user units wide and high as the raster
/// image is pixels, at the same module size and position.
///
/// # Errors
///
/// [`crate::Error::InvalidOption`] for the options [`crate::render::gray`]
/// rejects.
pub fn to_svg(symbol: &Symbol, options: &RenderOptions) -> Result<String> {
    let l = layout(symbol, options)?;
    let (s, art) = (l.s, &l.art);
    let qz = art.margin;
    let mut out = header(&l, options.background);
    let _ = write!(
        out,
        r#"<g {} transform="translate({} {}) scale({s})">"#,
        paint("fill", options.foreground),
        l.offset.0 + f32::from(qz.left) * s,
        l.offset.1 + f32::from(qz.top) * s
    );
    if let Some(m) = &art.bars {
        out.push_str("<path d=\"");
        runs(&mut out, m, |r| art.row_edge(r));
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
                r#"<circle cx="{cx}" cy="{cy}" r="{r}" fill="none" {} stroke-width="{}"/>"#,
                paint("stroke", options.foreground),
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
        runs(&mut out, &run.bits, to_f32);
        out.push_str("\"/>");
    }
    out.push_str("</g>");
    if l.turn != 0.0 {
        out.push_str("</g>");
    }
    out.push_str("</svg>");
    Ok(out)
}

/// Path data for the dark cells of `m`, one rectangle per run in a row; row
/// `r` starts `edge(r)` cells from the top.
fn runs(out: &mut String, m: &BitMatrix, edge: impl Fn(usize) -> f32) {
    for y in 0..m.height {
        let (top, high) = (edge(y), edge(y + 1) - edge(y));
        let mut x = 0;
        while x < m.width {
            if m.get(x, y) {
                let start = x;
                while x < m.width && m.get(x, y) {
                    x += 1;
                }
                let _ = write!(out, "M{start} {top}h{}v{high}h-{}z", x - start, x - start);
            } else {
                x += 1;
            }
        }
    }
}

/// The `<svg>` element and background; for a rotation also the opening of a
/// group that turns the canvas of the drawing about the centre of the image.
fn header(l: &Layout, background: [u8; 4]) -> String {
    let (w, h) = l.image;
    let mut out = String::new();
    let _ = write!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"{}>"#,
        if l.turn == 0.0 {
            r#" shape-rendering="crispEdges""#
        } else {
            ""
        }
    );
    let _ = write!(
        out,
        r#"<rect width="100%" height="100%" {}/>"#,
        paint("fill", background)
    );
    if l.turn != 0.0 {
        let _ = write!(
            out,
            r#"<g transform="translate({} {}) rotate({}) translate({} {})">"#,
            to_f32(w) / 2.0,
            to_f32(h) / 2.0,
            l.turn,
            -l.pivot.0 / 2.0,
            -l.pivot.1 / 2.0
        );
    }
    out
}

// Symbol sizes stay far below 2^24, so the conversion is exact.
#[allow(clippy::cast_precision_loss)]
fn to_f32(v: usize) -> f32 {
    v as f32
}

/// A `fill` or `stroke` attribute of the color, with `-opacity` for a
/// partly transparent one (SVG 1.1 has no `rgba()` notation).
fn paint(property: &str, c: [u8; 4]) -> String {
    let mut out = format!("{property}=\"#{:02x}{:02x}{:02x}\"", c[0], c[1], c[2]);
    if c[3] != 255 {
        let _ = write!(
            out,
            " {property}-opacity=\"{:.3}\"",
            f32::from(c[3]) / 255.0
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::paint;

    #[test]
    fn opaque_paint_has_no_opacity() {
        assert_eq!(
            paint("fill", [0x12, 0xab, 0xff, 255]),
            r##"fill="#12abff""##
        );
    }

    #[test]
    fn partly_transparent_paint_uses_opacity() {
        assert_eq!(
            paint("stroke", [0, 0, 0, 128]),
            r##"stroke="#000000" stroke-opacity="0.502""##
        );
        assert_eq!(
            paint("fill", [255, 255, 255, 0]),
            r##"fill="#ffffff" fill-opacity="0.000""##
        );
    }
}
