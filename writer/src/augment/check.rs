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
        ("glare", e.glare, 1.0),
        ("defocus", e.defocus, 50.0),
        ("blur", e.blur, 50.0),
        ("motion_blur", e.motion_blur, 200.0),
        ("noise", e.noise, 255.0),
        ("shot_noise", e.shot_noise, 100.0),
        ("salt_pepper", e.salt_pepper, 1.0),
        ("chromatic", e.chromatic, 50.0),
        ("white_balance", e.white_balance, 1.0),
    ] {
        within(name, value, 0.0, hi)?;
    }
    finite("motion_angle", e.motion_angle)?;
    off_or("downsample", e.downsample, 1.0, 16.0)?;
    off_or("gamma", e.gamma, 0.1, 10.0)?;
    within("jpeg_quality", e.jpeg_quality, 0, 100)
}

pub(super) fn code(c: &Code) -> Result<()> {
    if !(c.module_px > 0.0 && c.module_px <= 1000.0) {
        return Err(invalid(format!(
            "`module_px` must be above 0 and at most 1000, got {}",
            c.module_px
        )));
    }
    if let Some((x, y)) = c.at {
        finite("at", x)?;
        finite("at", y)?;
    }
    finite("rotate", c.rotate)?;
    if let Some((yaw, pitch)) = c.tilt {
        within("tilt", yaw, -85.0, 85.0)?;
        within("tilt", pitch, -85.0, 85.0)?;
    }
    if let Some((x, y)) = c.occluder_at {
        within("occluder_at", x, -5.0, 5.0)?;
        within("occluder_at", y, -5.0, 5.0)?;
    }
    for (name, value, lo, hi) in [
        ("distance", Some(c.distance), 0.5, 100.0),
        ("curve", c.curve, 0.0, 80.0),
        ("warp", c.warp, 0.0, 10.0),
        ("crumple", c.crumple, 0.0, 5.0),
        ("contrast", c.contrast, 0.0, 1.0),
        ("print_growth", c.print_growth, -1.0, 1.0),
        ("damage", c.damage, 0.0, 1.0),
        ("occluder_size", Some(c.occluder_size), 0.1, 5.0),
        ("halftone", Some(c.halftone), 0.0, 10.0),
        ("screen", Some(c.screen), 0.0, 10.0),
        ("shine", c.shine, 0.0, 1.0),
        ("grain", Some(c.grain), 0.0, 1.0),
        ("rough_edges", Some(c.rough_edges), 0.0, 1.0),
        ("fade", Some(c.fade), 0.0, 1.0),
        ("off_canvas", Some(c.off_canvas), 0.0, 1.0),
        ("random", Some(c.random), 0.0, 1.0),
    ] {
        if let Some(v) = value {
            within(name, v, lo, hi)?;
        }
    }
    if let Some(n) = c.occluders {
        within("occluders", n, 0, 20)?;
    }
    if let Some(h) = c.bar_height {
        within("bar_height", h, 1, u16::MAX)?;
    }
    if c.bottle.is_some() && c.curve.is_none_or(|v| v < 1.0) {
        return Err(invalid(
            "`bottle` needs a curved label: set `curve` to at least 1".into(),
        ));
    }
    if c.grain > 0.0 && c.background.is_none() {
        return Err(invalid(
            "`grain` is grain of the label: it needs a `background` color".into(),
        ));
    }
    Ok(())
}
