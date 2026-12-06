//! Ranges of the scene options. Values outside them are errors, never clamped
//! or ignored; the C ABI and the JavaScript and Python bindings rely on these
//! checks.

use super::background::Background;
use super::{Code, Effects};
use crate::{Error, Result};
use std::fmt::Display;

fn invalid(message: String) -> Error {
    Error::InvalidOption(message)
}

/// `value` must lie in `lo..=hi` (which also rejects NaN).
pub(super) fn within<T: PartialOrd + Display + Copy>(
    name: &str,
    value: T,
    lo: T,
    hi: T,
) -> Result<()> {
    if (lo..=hi).contains(&value) {
        Ok(())
    } else {
        Err(invalid(format!(
            "`{name}` must be between {lo} and {hi}, got {value}"
        )))
    }
}

/// Zero (off) or within `lo..=hi`.
fn off_or(name: &str, value: f32, lo: f32, hi: f32) -> Result<()> {
    if value == 0.0 || (lo..=hi).contains(&value) {
        Ok(())
    } else {
        Err(invalid(format!(
            "`{name}` must be 0 (off) or between {lo} and {hi}, got {value}"
        )))
    }
}

fn finite(name: &str, value: f32) -> Result<()> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(invalid(format!("`{name}` must be finite, got {value}")))
    }
}

pub(super) fn background(background: &Background) -> Result<()> {
    if let Background::Texture { amount, .. } = background {
        within("amount", *amount, 0.0, 1.0)?;
    }
    Ok(())
}

pub(super) fn effects(e: &Effects) -> Result<()> {
    for (name, value, hi) in [
        ("gradient", e.gradient, 1.0),
        ("vignette", e.vignette, 1.0),
        ("shadow", e.shadow, 1.0),
        ("defocus", e.defocus, 50.0),
        ("blur", e.blur, 50.0),
        ("motion_blur", e.motion_blur, 200.0),
        ("noise", e.noise, 255.0),
        ("shot_noise", e.shot_noise, 100.0),
        ("salt_pepper", e.salt_pepper, 1.0),
        ("chromatic", e.chromatic, 50.0),
    ] {
        within(name, value, 0.0, hi)?;
    }
    finite("gradient_angle", e.gradient_angle)?;
    finite("shadow_angle", e.shadow_angle)?;
    within("shadow_offset", e.shadow_offset, -0.5, 0.5)?;
    within("shadow_softness", e.shadow_softness, 0.001, 1.0)?;
    within("glare strength", e.glare.strength, 0.0, 1.0)?;
    within("glare x", e.glare.x, 0.0, 1.0)?;
    within("glare y", e.glare.y, 0.0, 1.0)?;
    within("glare radius", e.glare.radius, 0.01, 1.0)?;
    within("warmth", e.warmth, -1.0, 1.0)?;
    within("tint", e.tint, -1.0, 1.0)?;
    finite("motion_angle", e.motion_angle)?;
    off_or("downsample", e.downsample, 1.0, 16.0)?;
    off_or("gamma", e.gamma, 0.1, 10.0)?;
    within("jpeg_quality", e.jpeg_quality, 0, 100)
}

pub(super) fn code(c: &Code) -> Result<()> {
    if !(c.module_size > 0.0 && c.module_size <= 1000.0) {
        return Err(invalid(format!(
            "`module_size` must be above 0 and at most 1000, got {}",
            c.module_size
        )));
    }
    finite("at", c.at.0)?;
    finite("at", c.at.1)?;
    finite("rotate", c.rotate)?;
    within("tilt", c.tilt.0, -85.0, 85.0)?;
    within("tilt", c.tilt.1, -85.0, 85.0)?;
    for (name, value, lo, hi) in [
        ("distance", c.distance, 0.5, 100.0),
        ("curve", c.curve, 0.0, 80.0),
        ("warp", c.warp, 0.0, 10.0),
        ("crumple", c.crumple, 0.0, 5.0),
        ("contrast", c.contrast, 0.0, 1.0),
        ("print_growth", c.print_growth, -1.0, 1.0),
        ("damage", c.damage, 0.0, 1.0),
        ("halftone", c.halftone, 0.0, 10.0),
        ("screen", c.screen, 0.0, 10.0),
        ("specular strength", c.specular.strength, 0.0, 1.0),
        ("specular position", c.specular.position, -1.0, 1.0),
        ("specular width", c.specular.width, 0.01, 2.0),
        ("side_shade", c.side_shade, 0.0, 1.0),
        ("grain", c.grain, 0.0, 1.0),
        ("rough_edges", c.rough_edges, 0.0, 1.0),
        ("fade", c.fade, 0.0, 1.0),
    ] {
        within(name, value, lo, hi)?;
    }
    for angle in c.halftone_angles {
        finite("halftone_angles", angle)?;
    }
    within("samples", c.samples, 1, 8)?;
    for weight in c.damage_mix {
        within("damage_mix", weight, 0.0, 1000.0)?;
    }
    if c.damage_mix[..5].iter().sum::<f32>() <= 0.0 {
        return Err(invalid(
            "`damage_mix` needs a weight above 0 for a kind other than tears".into(),
        ));
    }
    within("occluders", c.occluders.len(), 0, 20)?;
    for o in &c.occluders {
        within("occluder at", o.at.0, -5.0, 5.0)?;
        within("occluder at", o.at.1, -5.0, 5.0)?;
        within("occluder size", o.size, 0.1, 5.0)?;
    }
    if let Some(h) = c.bar_height {
        within("bar_height", h, 1, u16::MAX)?;
    }
    if let Some(b) = &c.bottle {
        if c.curve < 1.0 {
            return Err(invalid(
                "`bottle` needs a curved label: set `curve` to at least 1".into(),
            ));
        }
        for (name, value, lo, hi) in [
            ("bottle top", b.top, 0.0, 3.0),
            ("bottle bottom", b.bottom, 0.0, 5.0),
            ("bottle shoulder", b.shoulder, 0.05, 3.0),
            ("bottle neck", b.neck, 0.1, 0.95),
            ("bottle neck_length", b.neck_length, 0.0, 3.0),
            ("bottle cap_length", b.cap_length, 0.05, 2.0),
        ] {
            within(name, value, lo, hi)?;
        }
    }
    if c.grain > 0.0 && c.background.is_none() {
        return Err(invalid(
            "`grain` is grain of the label: it needs a `background` color".into(),
        ));
    }
    Ok(())
}
