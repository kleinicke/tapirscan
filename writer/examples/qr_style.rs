//! Gallery of styled QR Codes: a PNG and an SVG of every combination of
//! module shape, eye shape and eye color, and of logos, with a `manifest.json`
//! that lists what each file shows.
//!
//! `cargo run -p tapirscan-write --example qr_style -- OUTDIR`

use std::fmt::Write as _;
use std::path::PathBuf;

use tapirscan_write::{
    EyeShape, Format, Logo, ModuleShape, Options, RenderOptions, Style, encode_str, render, svg,
};

const SHORT: &str = "https://example.com";
const LONG: &str = "Styled QR Codes keep the modules where they are and only change how they are \
drawn, so every one of these still reads with any scanner: https://example.com/styles?id=1234567890";
const ORANGE: [u8; 4] = [214, 70, 20, 255];

const MODULES: [(ModuleShape, &str); 3] = [
    (ModuleShape::Square, "square"),
    (ModuleShape::Rounded, "rounded"),
    (ModuleShape::Dots, "dots"),
];
const EYES: [(EyeShape, &str); 3] = [
    (EyeShape::Square, "square"),
    (EyeShape::Rounded, "rounded"),
    (EyeShape::Circle, "circle"),
];

/// A round badge, blue with a white ring and a transparent corner.
fn badge(diameter: u16) -> Logo {
    let side = i32::from(diameter);
    let mut rgba = Vec::with_capacity(usize::from(diameter) * usize::from(diameter) * 4);
    for y in 0..side {
        for x in 0..side {
            // Squared distance from the centre in half pixels, against the
            // squared radius `side * side`.
            let d2 = (2 * x + 1 - side).pow(2) + (2 * y + 1 - side).pow(2);
            let full = side * side;
            rgba.extend(if d2 > full {
                [0, 0, 0, 0]
            } else if d2 * 25 > full * 16 {
                [255, 255, 255, 255]
            } else {
                // Lighter towards the rim.
                let green = u8::try_from(90 + 150 * d2 / full).unwrap_or(255);
                [20, green, 190, 255]
            });
        }
    }
    Logo::new(u32::from(diameter), u32::from(diameter), rgba)
}

fn style(
    module: ModuleShape,
    eye: EyeShape,
    eye_color: Option<[u8; 4]>,
    logo: Option<Logo>,
) -> Style {
    let mut style = Style::default();
    style.module_shape = module;
    style.eye_shape = eye;
    style.eye_color = eye_color;
    style.logo = logo;
    style
}

fn options(ecc: Option<u8>, version: Option<u8>, logo: bool) -> Options {
    let mut options = Options::default();
    options.ecc = ecc;
    options.version = version;
    options.logo = logo;
    options
}

fn color(c: Option<[u8; 4]>) -> String {
    c.map_or("null".into(), |c| {
        format!("\"#{:02x}{:02x}{:02x}\"", c[0], c[1], c[2])
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(std::env::args().nth(1).ok_or("usage: qr_style OUTDIR")?);
    std::fs::create_dir_all(&dir)?;
    let mut entries = Vec::new();
    let mut write = |name: String,
                     payload: &str,
                     ecc: char,
                     module: &str,
                     eye: &str,
                     eye_color: Option<[u8; 4]>,
                     logo: bool,
                     style: Style,
                     options: &Options|
     -> Result<(), Box<dyn std::error::Error>> {
        let symbol = encode_str(Format::QrCode, payload, options)?;
        let mut render_options = RenderOptions::default();
        render_options.module_size = Some(8.0);
        render_options.style = style;
        std::fs::write(
            dir.join(format!("{name}.png")),
            render::rgba(&symbol, &render_options)?.to_png(None),
        )?;
        std::fs::write(
            dir.join(format!("{name}.svg")),
            svg::to_svg(&symbol, &render_options)?,
        )?;
        let mut entry = String::new();
        let _ = write!(
            entry,
            "  {{\"file\": \"{name}\", \"payload\": {payload:?}, \"ecc\": \"{ecc}\", \
             \"module_shape\": \"{module}\", \"eye_shape\": \"{eye}\", \"eye_color\": {}, \
             \"logo\": {logo}}}",
            color(eye_color)
        );
        entries.push(entry);
        Ok(())
    };
    for (payload_name, payload) in [("short", SHORT), ("long", LONG)] {
        for (ecc_name, ecc) in [('M', 1), ('H', 3)] {
            for (module, module_name) in MODULES {
                for (eye, eye_name) in EYES {
                    for eye_color in [None, Some(ORANGE)] {
                        let style = style(module, eye, eye_color, None);
                        let tint = if eye_color.is_some() {
                            "orange"
                        } else {
                            "plain"
                        };
                        write(
                            format!("{payload_name}-{ecc_name}-{module_name}-{eye_name}-{tint}"),
                            payload,
                            ecc_name,
                            module_name,
                            eye_name,
                            eye_color,
                            false,
                            style,
                            &options(Some(ecc), None, false),
                        )?;
                    }
                }
            }
        }
    }
    // Logos need a large symbol and level H; the encoder picks H for them.
    for (size_name, size, version) in [
        ("small", 0.10, 20),
        ("medium", 0.15, 20),
        ("large", 0.20, 20),
        ("xlarge", 0.25, 32),
    ] {
        for round in [false, true] {
            let mut logo = badge(96);
            logo.size = size;
            logo.round = round;
            let style = style(
                ModuleShape::Rounded,
                EyeShape::Square,
                Some(ORANGE),
                Some(logo),
            );
            let shape = if round { "round" } else { "box" };
            write(
                format!("logo-{size_name}-{shape}"),
                LONG,
                'H',
                "rounded",
                "square",
                Some(ORANGE),
                true,
                style,
                &options(None, Some(version), true),
            )?;
        }
    }
    let manifest = format!("[\n{}\n]\n", entries.join(",\n"));
    std::fs::write(dir.join("manifest.json"), manifest)?;
    println!("wrote {} styled codes to {}", entries.len(), dir.display());
    Ok(())
}
