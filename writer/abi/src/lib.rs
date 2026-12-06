//! Import-free C and WebAssembly ABI of `tapirscan-write`, shared by the
//! JavaScript (`tapirscan/write`) and Python (`tapirscan.write`) bindings.
//!
//! A call passes a request as UTF-8 `key=value` lines (see [`run`]) plus an
//! optional pixel buffer for a background image. The result is a JSON
//! description and a byte buffer (pixels, SVG text or module flags) that stay
//! valid until the next call on the same thread. An error result carries one
//! of the [`ERROR_CODES`] and a message.
//!
//! ```text
//! tw_run(request, request_len, pixels, pixels_len) -> 0 ok | 1 error
//! tw_meta_ptr() / tw_meta_len()   JSON result, or {"code", "message"}
//! tw_data_ptr() / tw_data_len()   output bytes
//! tw_alloc(len) / tw_free(ptr, len)   buffers for WebAssembly callers
//! ```

use std::cell::RefCell;
use std::fmt::Write as _;
use std::str::FromStr;

use tapirscan_write::{
    BitMatrix, Format, Options, QuietZone, RenderOptions, Shape, StructuredAppend, Symbol,
    SymbolKind, Variant, encode, render, svg,
};

mod registry;

pub use registry::{ABI_VERSION, ERROR_CODES};

thread_local! {
    static OUTPUT: RefCell<(String, Vec<u8>)> = const { RefCell::new((String::new(), Vec::new())) };
}

/// ABI version of this library.
#[unsafe(no_mangle)]
pub extern "C" fn tw_abi_version() -> u32 {
    ABI_VERSION
}

/// Whether the library was built with the augmentation pipeline.
#[unsafe(no_mangle)]
pub extern "C" fn tw_has_augment() -> u32 {
    u32::from(cfg!(feature = "augment"))
}

/// Allocate `len` zeroed bytes (for WebAssembly callers).
#[unsafe(no_mangle)]
pub extern "C" fn tw_alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast()
}

/// Free a buffer from [`tw_alloc`].
///
/// # Safety
///
/// `ptr` and `len` must come from one [`tw_alloc`] call, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tw_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        // SAFETY: the caller passes back a pointer and length from tw_alloc.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
    }
}

/// Run one request; see [`run`].
///
/// # Safety
///
/// Each pointer must be valid for reads of its length, or null with length 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tw_run(
    request: *const u8,
    request_len: usize,
    pixels: *const u8,
    pixels_len: usize,
) -> i32 {
    // SAFETY: forwarded caller guarantees.
    let (request, pixels) = unsafe { (bytes(request, request_len), bytes(pixels, pixels_len)) };
    let result = std::panic::catch_unwind(|| run(request, pixels)).unwrap_or_else(|_| {
        Err(Failure {
            code: "internal",
            message: "internal error".into(),
        })
    });
    let (status, out) = match result {
        Ok(out) => (0, out),
        Err(failure) => (1, (failure.to_json(), Vec::new())),
    };
    OUTPUT.with(|o| *o.borrow_mut() = out);
    status
}

unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        // SAFETY: guaranteed by the caller of tw_run.
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }
}

/// Result JSON of the last call (or its error code and message).
#[unsafe(no_mangle)]
pub extern "C" fn tw_meta_ptr() -> *const u8 {
    OUTPUT.with(|o| o.borrow().0.as_ptr())
}

/// Length of [`tw_meta_ptr`] in bytes.
#[unsafe(no_mangle)]
pub extern "C" fn tw_meta_len() -> usize {
    OUTPUT.with(|o| o.borrow().0.len())
}

/// Output bytes of the last call.
#[unsafe(no_mangle)]
pub extern "C" fn tw_data_ptr() -> *const u8 {
    OUTPUT.with(|o| o.borrow().1.as_ptr())
}

/// Length of [`tw_data_ptr`] in bytes.
#[unsafe(no_mangle)]
pub extern "C" fn tw_data_len() -> usize {
    OUTPUT.with(|o| o.borrow().1.len())
}

type Out = (String, Vec<u8>);
type Res<T> = Result<T, Failure>;

/// A failed request: one of [`ERROR_CODES`] and a message.
#[derive(Debug)]
pub struct Failure {
    /// Machine-readable cause.
    pub code: &'static str,
    /// Human-readable detail.
    pub message: String,
}

impl Failure {
    fn to_json(&self) -> String {
        format!(
            "{{\"code\":{},\"message\":{}}}",
            json(self.code),
            json(&self.message)
        )
    }
}

/// Malformed requests and out-of-range values are option errors.
impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self {
            code: "invalid_option",
            message,
        }
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

impl From<tapirscan_write::Error> for Failure {
    fn from(error: tapirscan_write::Error) -> Self {
        Self {
            code: error.code(),
            message: error.to_string(),
        }
    }
}

/// Keys of one section of a request.
struct Keys<'a>(Vec<(&'a str, &'a str)>);

impl<'a> Keys<'a> {
    fn get(&self, key: &str) -> Option<&'a str> {
        self.0
            .iter()
            .rev()
            .find(|(k, _)| *k == key)
            .map(|&(_, v)| v)
    }

    /// Every value of a repeated key, in request order.
    #[cfg(feature = "augment")]
    fn all(&self, key: &str) -> Vec<&'a str> {
        self.0
            .iter()
            .filter(|(k, _)| *k == key)
            .map(|&(_, v)| v)
            .collect()
    }

    fn num<T: FromStr>(&self, key: &str) -> Res<Option<T>> {
        self.get(key)
            .map(|v| {
                v.trim()
                    .parse()
                    .map_err(|_| Failure::from(format!("bad {key}: {v}")))
            })
            .transpose()
    }

    /// A whole number, with the error of the scene option ranges when it
    /// lies outside `lo..=hi`.
    #[cfg(feature = "augment")]
    fn int<T>(&self, key: &str, lo: T, hi: T) -> Res<Option<T>>
    where
        T: Copy + Into<i64> + TryFrom<i64>,
    {
        let (lo, hi): (i64, i64) = (lo.into(), hi.into());
        self.num::<i64>(key)?
            .map(|v| {
                T::try_from(v)
                    .ok()
                    .filter(|_| (lo..=hi).contains(&v))
                    .ok_or_else(|| format!("`{key}` must be between {lo} and {hi}, got {v}").into())
            })
            .transpose()
    }

    fn flag(&self, key: &str) -> Res<bool> {
        match self.get(key) {
            None | Some("0" | "false") => Ok(false),
            Some("1" | "true") => Ok(true),
            Some(v) => Err(format!("bad {key}: {v}").into()),
        }
    }

    fn list<T: FromStr>(&self, key: &str) -> Res<Option<Vec<T>>> {
        self.get(key)
            .map(|v| {
                v.split(',')
                    .map(|p| {
                        p.trim()
                            .parse()
                            .map_err(|_| Failure::from(format!("bad {key}: {v}")))
                    })
                    .collect()
            })
            .transpose()
    }

    fn check(&self, allowed: &[&[&str]]) -> Res<()> {
        for (k, _) in &self.0 {
            if !allowed.iter().any(|set| set.contains(k)) {
                return Err(format!("unknown key: {k}").into());
            }
        }
        Ok(())
    }
}

const SYMBOL_KEYS: &[&str] = &[
    "format",
    "data",
    "ecc",
    "version",
    "layers",
    "rows",
    "columns",
    "mask",
    "eci",
    "gs1",
    "gs1_strict",
    "shape",
    "dmre",
    "compact",
    "mode",
    "check_digits",
    "add_on",
    "reader_init",
    "structured_append",
    "primary",
    "multibyte",
    "composite",
    "composite_type",
    "variant",
    "bearer",
];
const RENDER_KEYS: &[&str] = &[
    "op",
    "module_size",
    "width",
    "height",
    "snap",
    "rotate",
    "quiet_zone",
    "bar_height",
    "human_readable",
    "guard_bars",
    "asterisks",
    "foreground",
    "background",
];

/// Run a request. Lines are `key=value`; blank lines are ignored. The `op` key
/// (default `encode`) selects the operation:
///
/// - `encode`, `gray`, `rgba`, `svg`: one symbol from the symbol keys
///   (`format`, `data` as hex, and the [`Options`] fields), drawn with
///   `module_size`, `width`, `height`, `snap`, `quiet_zone` (`n` or
///   `left,right,top,bottom`), `bar_height`, `human_readable`, `guard_bars`,
///   `asterisks` (the fields of [`RenderOptions`], which checks and explains
///   them; flags are `true` or `false`), `rotate` (clockwise degrees),
///   `foreground` and `background` (hex RGB or RGBA). The result
///   names the symbol's `text` and `printed` line, and as `quiet_zone` the
///   margins around the symbol as drawn, which text and extended guard bars
///   widen. `encode` returns the module grid, one byte per module: bars at
///   their nominal height, without text.
/// - `png`: `width`, `height` and `channels` (1 or 4) describe the pixel
///   bytes passed alongside the request; returns them as a PNG file.
/// - `scene` (with the `augment` feature): scene keys, then one block per code,
///   each starting with a line `code`. The keys are named after the fields of
///   `Scene`, `Effects` and `Code` in `tapirscan_write::augment`, which give
///   their units and ranges; values outside them are `invalid_option` errors.
///   `at` and `tilt` are pairs `x,y`; `glare` is `strength,x,y,radius`,
///   `specular` is `strength,position,width`, `damage_mix` six and
///   `halftone_angles` four numbers; `occluder=kind,x,y,size` lines place
///   occluders exactly (`occluders=N` has `random` draw N); `bottle` is an
///   opaque hex RGB color, with `cap`, `bottle_top`, `bottle_bottom`,
///   `shoulder`, `neck`, `neck_length` and `cap_length` for its look;
///   `damage_kind` and `occluder_kind` are the names of `Damage` and
///   `Occluder`. A key that is left out keeps the default (and, for the
///   options `random` draws, leaves them to it).
///
/// # Errors
///
/// A message for malformed requests and encoder errors.
pub fn run(request: &[u8], pixels: &[u8]) -> Res<Out> {
    let text = std::str::from_utf8(request).map_err(|_| "request is not UTF-8")?;
    let mut sections = vec![Keys(Vec::new())];
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line == "code" {
            sections.push(Keys(Vec::new()));
            continue;
        }
        let (k, v) = line
            .split_once('=')
            .ok_or_else(|| format!("expected key=value: {line}"))?;
        if let Some(s) = sections.last_mut() {
            s.0.push((k.trim(), v));
        }
    }
    let head = sections.remove(0);
    match head.get("op").unwrap_or("encode") {
        "scene" => scene(&head, &sections, pixels),
        "png" => {
            head.check(&[&["op", "width", "height", "channels"]])?;
            let need = |key: &str| -> Res<usize> {
                head.num(key)?
                    .ok_or_else(|| format!("png needs {key}").into())
            };
            let (width, height, channels) = (need("width")?, need("height")?, need("channels")?);
            if channels != 1 && channels != 4 {
                return Err("png channels must be 1 or 4".into());
            }
            if width == 0
                || height == 0
                || width
                    .checked_mul(height)
                    .and_then(|n| n.checked_mul(channels))
                    != Some(pixels.len())
            {
                return Err("png pixels must be width * height * channels bytes".into());
            }
            let image = tapirscan_write::Image {
                width,
                height,
                channels,
                data: pixels.to_vec(),
            };
            Ok((
                format!("{{\"width\":{width},\"height\":{height},\"channels\":{channels}}}"),
                image.to_png(),
            ))
        }
        op @ ("encode" | "gray" | "rgba" | "svg") => {
            head.check(&[SYMBOL_KEYS, RENDER_KEYS])?;
            let symbol = symbol(&head)?;
            let options = render_options(&head)?;
            output(op, &symbol, &options)
        }
        other => Err(format!("unknown op: {other}").into()),
    }
}

fn symbol(k: &Keys) -> Res<Symbol> {
    let name = k.get("format").ok_or("missing format")?;
    let format = Format::from_name(name).ok_or_else(|| format!("unknown format: {name}"))?;
    let data = hex(k.get("data").unwrap_or(""))?;
    let shape = match k.get("shape") {
        None | Some("auto") => Shape::Auto,
        Some("square") => Shape::Square,
        Some("rectangular") => Shape::Rectangular,
        Some(v) => return Err(format!("bad shape: {v}").into()),
    };
    let structured_append = match k.list::<u16>("structured_append")? {
        None => None,
        Some(v) if v.len() == 3 => Some(StructuredAppend::new(
            u8::try_from(v[0]).map_err(|_| "bad structured_append")?,
            u8::try_from(v[1]).map_err(|_| "bad structured_append")?,
            v[2],
        )),
        Some(_) => return Err("structured_append is index,count,id".into()),
    };
    let mut options = Options::default();
    options.ecc = k.num("ecc")?;
    options.version = k.num("version")?;
    options.layers = k.num("layers")?;
    options.rows = k.num("rows")?;
    options.columns = k.num("columns")?;
    options.mask = k.num("mask")?;
    options.eci = k.num("eci")?;
    options.gs1 = k.flag("gs1")?;
    options.gs1_strict = k.flag("gs1_strict")?;
    options.shape = shape;
    options.dmre = k.flag("dmre")?;
    options.compact = k.get("compact").map(|_| k.flag("compact")).transpose()?;
    options.mode = k.num("mode")?;
    options.check_digits = k.num("check_digits")?;
    options.add_on = k.get("add_on").map(str::to_owned);
    options.reader_init = k.flag("reader_init")?;
    options.structured_append = structured_append;
    options.primary = k.get("primary").map(str::to_owned);
    options.multibyte = k.flag("multibyte")?;
    options.composite = k.get("composite").map(str::to_owned);
    options.composite_type = k.num("composite_type")?;
    options.variant = k
        .get("variant")
        .map(|v| Variant::from_name(v).ok_or_else(|| format!("unknown variant: {v}")))
        .transpose()?;
    options.bearer = k.num("bearer")?;
    Ok(encode(format, &data, &options)?)
}

fn hex(s: &str) -> Res<Vec<u8>> {
    let nibble = |c: u8| char::from(c).to_digit(16);
    let s = s.trim().as_bytes();
    if !s.len().is_multiple_of(2) {
        return Err("data must be hex".into());
    }
    s.as_chunks::<2>()
        .0
        .iter()
        .map(|&[h, l]| match (nibble(h), nibble(l)) {
            (Some(h), Some(l)) => Ok(u8::try_from(h * 16 + l).expect("two hex digits fit a byte")),
            _ => Err("data must be hex".into()),
        })
        .collect()
}

fn color(s: &str) -> Res<[u8; 4]> {
    let s = s.trim().trim_start_matches('#');
    let v = hex(s).map_err(|_| format!("bad color: {s}"))?;
    match v.len() {
        3 => Ok([v[0], v[1], v[2], 255]),
        4 => Ok([v[0], v[1], v[2], v[3]]),
        _ => Err(format!("bad color: {s}").into()),
    }
}

/// A scene color. Scenes are opaque, so any other alpha is an error.
#[cfg(feature = "augment")]
fn rgb(s: &str) -> Res<[u8; 3]> {
    match color(s)? {
        [r, g, b, 255] => Ok([r, g, b]),
        _ => Err(format!("scene colors are opaque: {s}").into()),
    }
}

fn quiet_zone(k: &Keys) -> Res<Option<QuietZone>> {
    Ok(match k.list::<u16>("quiet_zone")?.as_deref() {
        None => None,
        Some(&[n]) => Some(QuietZone::uniform(n)),
        Some(&[left, right, top, bottom]) => Some(QuietZone {
            left,
            right,
            top,
            bottom,
        }),
        Some(_) => return Err("quiet_zone is n or left,right,top,bottom".into()),
    })
}

/// Left out, EAN/UPC guard bars are extended.
fn guard_bars(k: &Keys) -> Res<Option<bool>> {
    k.get("guard_bars")
        .map(|_| k.flag("guard_bars"))
        .transpose()
}

fn render_options(k: &Keys) -> Res<RenderOptions> {
    let mut o = RenderOptions::default();
    o.quiet_zone = quiet_zone(k)?;
    o.human_readable = k.flag("human_readable")?;
    o.guard_bars = guard_bars(k)?;
    o.asterisks = k.flag("asterisks")?;
    // Ranges are the renderer's to check.
    o.bar_height = k.num("bar_height")?;
    o.module_size = k.num("module_size")?;
    o.width = k.num("width")?;
    o.height = k.num("height")?;
    o.snap = k.flag("snap")?;
    if let Some(r) = k.num::<f32>("rotate")? {
        o.rotation = r;
    }
    if let Some(c) = k.get("foreground") {
        o.foreground = color(c)?;
    }
    if let Some(c) = k.get("background") {
        o.background = color(c)?;
    }
    Ok(o)
}

fn output(op: &str, symbol: &Symbol, options: &RenderOptions) -> Res<Out> {
    let mut meta = format!(
        "{{\"format\":{},\"text\":{},\"printed\":{},\"modules_wide\":{},\"modules_high\":{}",
        json(symbol.format.name()),
        json(&symbol.text),
        json(&symbol.printed),
        symbol.width(),
        symbol.height(),
    );
    if let Some(v) = symbol.variant {
        let _ = write!(meta, ",\"variant\":{}", json(v.name()));
    }
    let qz = render::margins(symbol, options)?;
    let _ = write!(
        meta,
        ",\"quiet_zone\":[{},{},{},{}]",
        qz.left, qz.right, qz.top, qz.bottom
    );
    let data = match op {
        "svg" => svg::to_svg(symbol, options)?.into_bytes(),
        "gray" | "rgba" => {
            let img = if op == "gray" {
                render::gray(symbol, options)?
            } else {
                render::rgba(symbol, options)?
            };
            let _ = write!(
                meta,
                ",\"width\":{},\"height\":{},\"channels\":{}",
                img.width, img.height, img.channels
            );
            img.data
        }
        _ => {
            let (kind, grid) = match &symbol.kind {
                SymbolKind::Hexagonal(m) => ("hexagonal", m.clone()),
                SymbolKind::Dots(m) => ("dots", m.clone()),
                kind => (
                    match kind {
                        SymbolKind::Matrix(_) => "matrix",
                        SymbolKind::Linear(_) => "linear",
                        _ => "four_state",
                    },
                    render::grid(symbol, options.bar_height)
                        .unwrap_or_else(|| BitMatrix::new(0, 0)),
                ),
            };
            let _ = write!(
                meta,
                ",\"kind\":\"{kind}\",\"grid_width\":{},\"grid_height\":{}",
                grid.width, grid.height
            );
            grid.modules.iter().map(|&d| u8::from(d)).collect()
        }
    };
    meta.push('}');
    Ok((meta, data))
}

fn json(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(not(feature = "augment"))]
fn scene(_: &Keys, _: &[Keys], _: &[u8]) -> Res<Out> {
    Err(Failure {
        code: "unsupported",
        message: "this build has no augmentation (feature augment)".into(),
    })
}

#[cfg(feature = "augment")]
use tapirscan_write::augment::{
    Background, Bottle, Code, Damage, Effects, Glare, Loose, Occluder, Occlusion, RandomScene,
    Scene,
};

#[cfg(feature = "augment")]
const SCENE_KEYS: &[&str] = &[
    "op",
    "width",
    "height",
    "seed",
    "color",
    "background",
    "image_width",
    "image_height",
    "image_channels",
    "decoys",
    "random_effects",
    "gradient",
    "gradient_angle",
    "vignette",
    "shadow",
    "shadow_angle",
    "shadow_offset",
    "shadow_softness",
    "glare",
    "defocus",
    "blur",
    "motion_blur",
    "motion_angle",
    "downsample",
    "noise",
    "shot_noise",
    "salt_pepper",
    "gamma",
    "jpeg_quality",
    "chromatic",
    "warmth",
    "tint",
];

#[cfg(feature = "augment")]
const CODE_KEYS: &[&str] = &[
    "at",
    "seed",
    "module_px",
    "rotate",
    "tilt",
    "distance",
    "curve",
    "warp",
    "crumple",
    "mirror",
    "invert",
    "foreground",
    "background",
    "contrast",
    "print_growth",
    "quiet_zone",
    "bar_height",
    "human_readable",
    "guard_bars",
    "asterisks",
    "damage",
    "damage_kind",
    "damage_mix",
    "occluder",
    "occluders",
    "occluder_kind",
    "occluder_size",
    "halftone",
    "halftone_angles",
    "screen",
    "specular",
    "side_shade",
    "grain",
    "rough_edges",
    "fade",
    "bottle",
    "cap",
    "bottle_top",
    "bottle_bottom",
    "shoulder",
    "neck",
    "neck_length",
    "cap_length",
    "samples",
    "off_canvas",
    "random",
];

#[cfg(feature = "augment")]
fn scene(head: &Keys, codes: &[Keys], pixels: &[u8]) -> Res<Out> {
    head.check(&[SCENE_KEYS])?;
    let width: usize = head.num("width")?.ok_or("missing width")?;
    let height: usize = head.num("height")?.ok_or("missing height")?;
    if width > 16_384 || height > 16_384 {
        return Err("canvas sides are limited to 16384 pixels".into());
    }
    let seed = head.num("seed")?.unwrap_or(0);
    let mut s = Scene::new(width, height)
        .seed(seed)
        .background(scene_background(head, pixels)?)
        .effects(effects(head, seed)?);
    s.color = head.flag("color")?;
    s.decoys = head.int("decoys", 0, u8::MAX)?.unwrap_or(0);
    let mut scene = RandomScene::new(s);
    for k in codes {
        scene = scene.add(code(k)?);
    }
    let sample = scene.render()?;
    let img = &sample.image;
    let mut meta = format!(
        "{{\"width\":{},\"height\":{},\"channels\":{},\"codes\":[",
        img.width, img.height, img.channels
    );
    for (i, t) in sample.codes.iter().enumerate() {
        if i > 0 {
            meta.push(',');
        }
        let _ = write!(
            meta,
            "{{\"format\":{},\"text\":{},\"printed\":{},\"corners\":[",
            json(t.format.name()),
            json(&t.text),
            json(&t.printed)
        );
        for (j, (x, y)) in t.corners.iter().enumerate() {
            let sep = if j > 0 { "," } else { "" };
            let _ = write!(meta, "{sep}[{x},{y}]");
        }
        meta.push_str("],\"outline\":[");
        for (j, (x, y)) in t.outline.iter().enumerate() {
            let sep = if j > 0 { "," } else { "" };
            let _ = write!(meta, "{sep}[{x},{y}]");
        }
        let _ = write!(
            meta,
            "],\"covered\":{},\"module_px\":{},\"element_px\":{},\"mirrored\":{},\"inverted\":{},\
             \"margin\":{},\"margin_p5\":{},\"errors\":{},\"contrast\":{},\
             \"visible\":{}}}",
            t.covered,
            t.module_px,
            t.element_px,
            t.mirrored,
            t.inverted,
            t.margin,
            t.margin_p5,
            t.errors,
            t.contrast,
            t.visible
        );
    }
    meta.push_str("],\"decoys\":[");
    for (i, quad) in sample.decoys.iter().enumerate() {
        meta.push_str(if i > 0 { ",[" } else { "[" });
        for (j, (x, y)) in quad.iter().enumerate() {
            let sep = if j > 0 { "," } else { "" };
            let _ = write!(meta, "{sep}[{x},{y}]");
        }
        meta.push(']');
    }
    meta.push_str("]}");
    Ok((meta, sample.image.data))
}

#[cfg(feature = "augment")]
fn scene_background(head: &Keys, pixels: &[u8]) -> Res<Background> {
    let Some(spec) = head.get("background") else {
        return Ok(Background::default());
    };
    Ok(match spec.split_once(':').unwrap_or((spec, "")) {
        ("solid", c) => Background::Solid(rgb(c)?),
        ("gradient", c) => {
            let parts: Vec<&str> = c.split(',').collect();
            let angle = match parts[..] {
                [_, _] => 0.0,
                [_, _, angle] => angle.trim().parse().map_err(|_| "bad gradient angle")?,
                _ => return Err("gradient:from,to[,angle]".into()),
            };
            Background::Gradient {
                from: rgb(parts[0])?,
                to: rgb(parts[1])?,
                angle,
            }
        }
        ("texture", c) => {
            let (c, amount) = c.split_once(',').unwrap_or((c, "0.3"));
            Background::Texture {
                color: rgb(c)?,
                amount: amount.trim().parse().map_err(|_| "bad texture amount")?,
            }
        }
        ("clutter", _) => Background::Clutter,
        ("transparent", _) => Background::Transparent,
        ("image", _) => {
            let w: usize = head.num("image_width")?.ok_or("missing image_width")?;
            let h: usize = head.num("image_height")?.ok_or("missing image_height")?;
            let c: usize = head.num("image_channels")?.unwrap_or(1);
            if !matches!(c, 1 | 3 | 4)
                || w == 0
                || h == 0
                || w.checked_mul(h).and_then(|n| n.checked_mul(c)) != Some(pixels.len())
            {
                return Err(
                    "background image needs width*height*channels bytes, 1, 3 or 4 channels".into(),
                );
            }
            Background::Image(tapirscan_write::Image {
                width: w,
                height: h,
                channels: c,
                data: pixels.to_vec(),
            })
        }
        (other, _) => return Err(format!("unknown background: {other}").into()),
    })
}

#[cfg(feature = "augment")]
fn effects(head: &Keys, seed: u64) -> Res<Effects> {
    let mut effects = match head.num::<f32>("random_effects")? {
        Some(s) => Effects::random(seed, s)?,
        None => Effects::default(),
    };
    macro_rules! effect {
        ($($f:ident),*) => {$(
            if let Some(v) = head.num(stringify!($f))? {
                effects.$f = v;
            }
        )*};
    }
    effect!(
        gradient,
        gradient_angle,
        vignette,
        shadow,
        shadow_angle,
        shadow_offset,
        shadow_softness,
        defocus,
        blur,
        motion_blur,
        motion_angle,
        downsample,
        noise,
        shot_noise,
        salt_pepper,
        gamma,
        chromatic,
        warmth,
        tint
    );
    if let Some(v) = head.list::<f32>("glare")? {
        let [strength, x, y, radius] = v[..] else {
            return Err("`glare` takes four numbers strength,x,y,radius".into());
        };
        effects.glare = Glare {
            strength,
            x,
            y,
            radius,
        };
    }
    if let Some(v) = head.int("jpeg_quality", 0, 100)? {
        effects.jpeg_quality = v;
    }
    Ok(effects)
}

/// A list of exactly `N` numbers.
#[cfg(feature = "augment")]
fn numbers<const N: usize>(k: &Keys, key: &str, what: &str) -> Res<Option<[f32; N]>> {
    k.list::<f32>(key)?
        .map(|v| {
            <[f32; N]>::try_from(v).map_err(|_| Failure::from(format!("`{key}` takes {what}")))
        })
        .transpose()
}

/// The bottle of a code: explicit proportions from the keys, or, with
/// `random` above 0 and none of them given, random ones.
#[cfg(feature = "augment")]
fn bottle(k: &Keys, loose: &mut Loose) -> Res<()> {
    const PARTS: [&str; 7] = [
        "cap",
        "bottle_top",
        "bottle_bottom",
        "shoulder",
        "neck",
        "neck_length",
        "cap_length",
    ];
    let Some(color) = k.get("bottle") else {
        return match PARTS.iter().find(|p| k.get(p).is_some()) {
            Some(part) => Err(format!("`{part}` needs `bottle`").into()),
            None => Ok(()),
        };
    };
    let color = rgb(color)?;
    if loose.random > 0.0 && PARTS.iter().all(|p| k.get(p).is_none()) {
        loose.bottle = Some(color);
        return Ok(());
    }
    let mut b = Bottle::new(color);
    if let Some(v) = k.get("cap") {
        b.cap = rgb(v)?;
    }
    for (key, field) in [
        ("bottle_top", &mut b.top),
        ("bottle_bottom", &mut b.bottom),
        ("shoulder", &mut b.shoulder),
        ("neck", &mut b.neck),
        ("neck_length", &mut b.neck_length),
        ("cap_length", &mut b.cap_length),
    ] {
        if let Some(v) = k.num(key)? {
            *field = v;
        }
    }
    loose.code.bottle = Some(b);
    Ok(())
}

#[cfg(feature = "augment")]
fn code(k: &Keys) -> Res<Loose> {
    k.check(&[SYMBOL_KEYS, CODE_KEYS])?;
    let mut c = Code::new(symbol(k)?, 0.0, 0.0);
    let at = numbers::<2>(k, "at", "two numbers x,y")?.map(|[x, y]| (x, y));
    let tilt = numbers::<2>(k, "tilt", "two numbers x,y")?.map(|[x, y]| (x, y));
    if let Some((x, y)) = at {
        c.at = (x, y);
    }
    c.seed = k.num("seed")?;
    macro_rules! field {
        ($($f:ident),*) => {$(
            if let Some(v) = k.num(stringify!($f))? {
                c.$f = v;
            }
        )*};
    }
    field!(
        module_px,
        rotate,
        distance,
        halftone,
        screen,
        side_shade,
        grain,
        rough_edges,
        fade
    );
    if let Some(v) = k.int("samples", 1, 8)? {
        c.samples = v;
    }
    if let Some(v) = numbers::<6>(k, "damage_mix", "six numbers")? {
        c.damage_mix = v;
    }
    if let Some(v) = numbers::<4>(k, "halftone_angles", "four numbers")? {
        c.halftone_angles = v;
    }
    if let Some([strength, position, width]) = numbers::<3>(k, "specular", "three numbers")? {
        c = c.specular(strength, position, width);
    }
    c.mirror = k.flag("mirror")?;
    c.invert = k.flag("invert")?;
    c.human_readable = k.flag("human_readable")?;
    c.guard_bars = guard_bars(k)?;
    c.asterisks = k.flag("asterisks")?;
    if let Some(v) = k.get("foreground") {
        c.foreground = rgb(v)?;
    }
    match k.get("background") {
        None => {}
        Some("none") => c.background = None,
        Some(v) => c.background = Some(rgb(v)?),
    }
    if let Some(v) = k.get("damage_kind") {
        c.damage_kind = Damage::from_name(v).ok_or_else(|| format!("unknown damage_kind: {v}"))?;
    }
    c.quiet_zone = quiet_zone(k)?;
    c.bar_height = k.int("bar_height", 1, u16::MAX)?;

    // Options `random` draws when they are left out.
    let mut loose = Loose::new(c);
    loose.at = at;
    loose.tilt = tilt;
    loose.off_canvas = k.num("off_canvas")?.unwrap_or(0.0);
    loose.random = k.num("random")?.unwrap_or(0.0);
    loose.curve = k.num("curve")?;
    loose.warp = k.num("warp")?;
    loose.crumple = k.num("crumple")?;
    loose.contrast = k.num("contrast")?;
    loose.print_growth = k.num("print_growth")?;
    loose.damage = k.num("damage")?;
    loose.occluder_size = k.num("occluder_size")?.unwrap_or(1.0);
    if let Some(v) = k.get("occluder_kind") {
        loose.occluder_kind =
            Some(Occluder::from_name(v).ok_or_else(|| format!("unknown occluder_kind: {v}"))?);
    }
    loose.occluders = k.int("occluders", 0, 20)?;
    for spec in k.all("occluder") {
        let parts: Vec<&str> = spec.split(',').map(str::trim).collect();
        let [kind, x, y, size] = parts[..] else {
            return Err("`occluder` takes kind,x,y,size".into());
        };
        let kind = Occluder::from_name(kind).ok_or_else(|| format!("unknown occluder: {kind}"))?;
        let num = |v: &str| {
            v.parse::<f32>()
                .map_err(|_| Failure::from(format!("bad occluder: {spec}")))
        };
        loose
            .code
            .occluders
            .push(Occlusion::new(kind, num(x)?, num(y)?, num(size)?));
    }
    // Explicit occluders without a count draw no more.
    if loose.occluders.is_none() && !loose.code.occluders.is_empty() {
        loose.occluders = Some(0);
    }
    if let Some(v) = k.get("specular") {
        let strength = v.split(',').next().unwrap_or_default();
        loose.shine = Some(strength.trim().parse().map_err(|_| "bad specular")?);
    }
    bottle(k, &mut loose)?;
    Ok(loose)
}

#[cfg(test)]
mod tests {
    use super::{ERROR_CODES, run, tw_meta_len, tw_meta_ptr, tw_run};

    #[test]
    fn text_widens_the_margins_not_the_grid() {
        let ean = "op=OP\nformat=EAN13\ndata=343030363338313333333933\nmodule_size=2";
        let meta = |op: &str, extra: &str| {
            let request = format!("{}\n{extra}", ean.replace("OP", op));
            run(request.as_bytes(), &[]).expect("renders").0
        };
        let plain = meta("gray", "guard_bars=false");
        assert!(plain.contains("\"printed\":\"4 006381 333931\""), "{plain}");
        assert!(plain.contains("\"quiet_zone\":[11,7,0,0]"), "{plain}");
        assert!(plain.contains("\"height\":138"), "{plain}");
        let guards = meta("gray", "");
        assert!(guards.contains("\"quiet_zone\":[11,7,0,5]"), "{guards}");
        let text = meta("gray", "human_readable=true");
        assert!(text.contains("\"quiet_zone\":[11,7,0,10]"), "{text}");
        assert!(text.contains("\"height\":158"), "{text}");
        let bare = meta("gray", "human_readable=true\nguard_bars=false");
        assert!(bare.contains("\"quiet_zone\":[11,7,0,10]"), "{bare}");
        let grid = meta("encode", "human_readable=true");
        assert!(grid.contains("\"grid_height\":69"), "{grid}");
    }

    #[test]
    fn errors_carry_codes() {
        let code = |request: &str| run(request.as_bytes(), &[]).unwrap_err().code;
        assert_eq!(code("format=EAN13\ndata=3132ab"), "invalid_data");
        assert_eq!(code("format=EAN8\ndata=313233343536373839"), "invalid_data");
        let long = "41".repeat(8000);
        assert_eq!(
            code(&format!("format=QRCode\ndata={long}")),
            "data_too_long"
        );
        assert_eq!(code("format=QRCode\ndata=41\nversion=41"), "invalid_option");
        assert_eq!(code("format=Nope\ndata=41"), "invalid_option");
        for error in [
            tapirscan_write::Error::InvalidData(String::new()),
            tapirscan_write::Error::DataTooLong,
            tapirscan_write::Error::InvalidOption(String::new()),
        ] {
            assert!(ERROR_CODES.contains(&error.code()), "{error:?}");
        }
        let request = b"format=Nope\ndata=41";
        // SAFETY: valid buffers; the meta pointer is read before the next call.
        let meta = unsafe {
            assert_eq!(
                tw_run(request.as_ptr(), request.len(), std::ptr::null(), 0),
                1
            );
            std::slice::from_raw_parts(tw_meta_ptr(), tw_meta_len())
        };
        assert_eq!(
            std::str::from_utf8(meta).unwrap(),
            r#"{"code":"invalid_option","message":"unknown format: Nope"}"#
        );
    }

    #[test]
    fn encodes_and_renders() {
        let (meta, data) = run(
            b"op=gray\nformat=EAN13\ndata=343030363338313333333933\nmodule_size=2",
            &[],
        )
        .unwrap();
        assert!(meta.contains("\"text\":\"4006381333931\""), "{meta}");
        assert!(meta.contains("\"channels\":1"));
        assert_ne!(data.len(), 0);
        let (meta, data) = run(b"op=encode\nformat=Code128\ndata=4142", &[]).unwrap();
        assert!(meta.contains("\"kind\":\"linear\""), "{meta}");
        assert!(data.iter().all(|&b| b <= 1));
        let (_, svg) = run(b"op=svg\nformat=Code128\ndata=4142", &[]).unwrap();
        assert!(svg.starts_with(b"<svg") || svg.starts_with(b"<?xml"));
        let (meta, data) = run(
            b"op=gray\nformat=QRCode\ndata=41\nmodule_size=3\nrotate=90",
            &[],
        )
        .unwrap();
        assert!(meta.contains("\"width\":"), "{meta}");
        let (meta, png) = run(b"op=png\nwidth=4\nheight=3\nchannels=1", &[7; 12]).unwrap();
        assert_eq!(meta, "{\"width\":4,\"height\":3,\"channels\":1}");
        assert!(png.starts_with(b"\x89PNG") && data.len() > 12);
        assert!(run(b"op=png\nwidth=4\nheight=3\nchannels=1", &[7; 11]).is_err());
        assert!(run(b"format=QRCode\ndata=41\nrotate=inf", &[]).is_err());
    }

    #[test]
    fn rejects_bad_requests() {
        assert!(
            run(b"format=Nope\ndata=41", &[])
                .unwrap_err()
                .message
                .contains("unknown format")
        );
        assert!(run(b"format=Code128\ndata=4\n", &[]).is_err());
        assert!(
            run(b"format=Code128\ndata=41\nmodul_size=2", &[])
                .unwrap_err()
                .message
                .contains("unknown key")
        );
        // Non-ASCII and signed hex must be errors, not panics (a panic traps
        // in WebAssembly).
        assert!(run("format=Code128\ndata=4\u{e9}".as_bytes(), &[]).is_err());
        assert!(run(b"format=Code128\ndata=+f", &[]).is_err());
        assert!(
            run(b"op=gray\nformat=QRCode\ndata=41\nmodule_size=1000", &[])
                .unwrap_err()
                .message
                .contains("16384")
        );
    }

    fn size_of(req: &str) -> crate::Res<(u32, u32)> {
        let (meta, _) = run(req.as_bytes(), &[])?;
        let field = |name: &str| -> u32 {
            let key = format!("\"{name}\":");
            let at = meta.find(&key).unwrap() + key.len();
            let end = meta[at..].find([',', '}']).unwrap();
            meta[at..at + end].parse().unwrap()
        };
        Ok((field("width"), field("height")))
    }

    #[test]
    fn exact_sizes() {
        const EAN: &str = "op=gray\nformat=EAN13\ndata=343030363338313333333933\n";
        const C128: &str = "op=gray\nformat=Code128\ndata=414243444546474849505152\n";
        assert_eq!(
            size_of(&format!("{EAN}width=1000\nheight=100")).unwrap(),
            (1000, 100)
        );
        let w = size_of(&format!("{EAN}width=400")).unwrap();
        assert_eq!(w.0, 400);
        let h = size_of(&format!("{EAN}height=100")).unwrap();
        assert_eq!(h.1, 100);
        let err = size_of(&format!("{C128}width=100\nheight=1000")).unwrap_err();
        assert!(err.message.contains("module"), "{}", err.message);
        assert_eq!(
            size_of(&format!("{C128}width=100\nheight=1000\nrotate=90")).unwrap(),
            (100, 1000)
        );
        let qr = "op=gray\nformat=QRCode\ndata=41424344\nwidth=100\nheight=1000";
        assert_eq!(size_of(qr).unwrap(), (100, 1000));
        let err = size_of(&format!("{EAN}width=400\nmodule_size=2")).unwrap_err();
        assert!(err.message.contains("module_size"), "{}", err.message);
        assert!(size_of(&format!("{EAN}snap=true")).is_err());
        assert!(size_of(&format!("{EAN}module_size=0")).is_err());
        assert!(size_of(&format!("{EAN}rotate=nan")).is_err());
        let (_, svg) = run(b"op=svg\nformat=QRCode\ndata=41\nwidth=300", &[]).unwrap();
        assert!(String::from_utf8(svg).unwrap().contains("width=\"300\""));
    }

    #[cfg(feature = "augment")]
    #[test]
    fn scene_with_two_codes() {
        let req = "op=scene\nwidth=400\nheight=300\nseed=7\nnoise=3\n\
                   code\nformat=EAN13\ndata=343030363338313333333933\nat=110,150\nmodule_px=2\n\
                   code\nformat=Code128\ndata=4142\nat=300,150\nrotate=20";
        let (meta, data) = run(req.as_bytes(), &[]).unwrap();
        assert_eq!(data.len(), 400 * 300);
        assert!(
            meta.contains("\"format\":\"EAN13\"") && meta.contains("\"format\":\"Code128\""),
            "{meta}"
        );
        let bg = vec![128u8; 8 * 8];
        let req = "op=scene\nwidth=200\nheight=120\nbackground=image\nimage_width=8\nimage_height=8\n\
                   code\nformat=Code128\ndata=41\nmodule_px=1";
        run(req.as_bytes(), &bg).unwrap();
        let req = "op=scene\nwidth=200\nheight=120\nbackground=solid:ffffff80\n\
                   code\nformat=Code128\ndata=41\nmodule_px=1";
        assert!(
            run(req.as_bytes(), &[])
                .unwrap_err()
                .message
                .contains("opaque")
        );
        run(req.replace("ffffff80", "ffffffff").as_bytes(), &[]).unwrap();
        // A transparent scene is RGBA even without `color`.
        let req = req.replace("solid:ffffff80", "transparent");
        let (meta, data) = run(req.as_bytes(), &[]).unwrap();
        assert!(meta.contains("\"channels\":4"), "{meta}");
        assert_eq!(data[3], 0);
    }

    #[cfg(feature = "augment")]
    #[test]
    #[allow(clippy::too_many_lines)] // one table of keys
    fn scene_options_and_names() {
        use super::{Keys, code};

        let req = "op=scene\nwidth=400\nheight=300\nseed=5\ncolor=1\nchromatic=1.5\n\
                   warmth=0.5\ntint=-0.2\nglare=0.5,0.3,0.6,0.2\ngradient=0.4\n\
                   gradient_angle=30\nshadow=0.4\nshadow_angle=90\nshadow_offset=0.1\n\
                   shadow_softness=0.2\n\
                   code\nformat=QRCode\ndata=41\nat=200,150\nmodule_px=4\n\
                   distance=3\ncurve=40\ncrumple=0.5\nscreen=0.4\nbottle=285a32\ncap=ff0000\n\
                   bottle_top=0.5\ndamage=0.05\ndamage_kind=scratches\n\
                   occluder=tape,0.5,0.5,2\noccluder=dirt,0.2,0.8,1\ngrain=0.3\n\
                   rough_edges=0.3\nfade=0.3\nhalftone=0.5\nhalftone_angles=10,20,30,40\n\
                   specular=0.4,0.2,0.3\nside_shade=0.2\nsamples=2\nseed=9";
        let (meta, data) = run(req.as_bytes(), &[]).unwrap();
        assert_eq!(data.len(), 400 * 300 * 4);
        assert!(meta.contains("\"visible\":1}"), "{meta}");
        assert!(meta.contains("\"outline\":[[") && meta.contains("\"covered\":"));
        // Every key reaches its field.
        let parsed = code(&Keys(vec![
            ("format", "QRCode"),
            ("data", "41"),
            ("at", "10,20"),
            ("seed", "77"),
            ("crumple", "0.5"),
            ("screen", "0.4"),
            ("bottle", "285a32"),
            ("cap", "ff0000"),
            ("bottle_top", "0.5"),
            ("neck_length", "0.8"),
            ("off_canvas", "0.2"),
            ("damage_kind", "dropout"),
            ("damage_mix", "1,2,3,4,5,6"),
            ("occluder", "finger,0.5,-1,2"),
            ("occluder", "sticker,0.1,0.2,1.5"),
            ("occluder_size", "2"),
            ("grain", "0.1"),
            ("rough_edges", "0.2"),
            ("fade", "0.3"),
            ("damage", "0"),
            ("specular", "0.4,-0.5,0.2"),
            ("side_shade", "0.1"),
            ("halftone_angles", "1,2,3,4"),
            ("samples", "5"),
        ]))
        .unwrap();
        let c = &parsed.code;
        assert_eq!(parsed.crumple, Some(0.5));
        // Present keys are explicit, even at the default; absent ones are
        // left to `random`.
        assert_eq!(parsed.damage, Some(0.0));
        assert_eq!(parsed.occluders, Some(0));
        assert_eq!(parsed.warp, None);
        assert_eq!(parsed.at, Some((10.0, 20.0)));
        assert_eq!(c.seed, Some(77));
        assert_eq!(c.occluders.len(), 2);
        assert_eq!(c.occluders[0].at, (0.5, -1.0));
        assert_eq!(c.occluders[1].kind.name(), "sticker");
        assert_eq!([c.grain, c.rough_edges, c.fade], [0.1, 0.2, 0.3]);
        assert!((c.screen - 0.4).abs() < 1e-6);
        assert!((parsed.off_canvas - 0.2).abs() < 1e-6);
        let b = c.bottle.unwrap();
        assert_eq!((b.color, b.cap), ([40, 90, 50], [255, 0, 0]));
        assert!((b.top - 0.5).abs() < 1e-6 && (b.neck_length - 0.8).abs() < 1e-6);
        assert!((b.shoulder - 0.7).abs() < 1e-6, "defaults stay explicit");
        assert_eq!(c.damage_kind.name(), "dropout");
        assert_eq!(c.damage_mix, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert_eq!(c.halftone_angles, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(c.samples, 5);
        assert_eq!(parsed.shine, Some(0.4));
        assert_eq!((c.specular.position, c.specular.width), (-0.5, 0.2));
        assert!((c.side_shade - 0.1).abs() < 1e-6);
        for (bad, message) in [
            ("damage_kind=scratch", "unknown damage_kind: scratch"),
            ("occluder=thumb,0,0,1", "unknown occluder: thumb"),
            ("occluder=tape,0,0", "`occluder` takes kind,x,y,size"),
            ("occlude=1", "unknown key: occlude"),
            ("shine=1", "unknown key: shine"),
            ("damage=5", "damage"),
            (
                "occluders=-1",
                "`occluders` must be between 0 and 20, got -1",
            ),
            (
                "occluders=300",
                "`occluders` must be between 0 and 20, got 300",
            ),
            (
                "bar_height=0",
                "`bar_height` must be between 1 and 65535, got 0",
            ),
            ("curve=170", "curve"),
            ("at=1", "`at` takes two numbers x,y"),
            ("specular=0.5", "`specular` takes three numbers"),
            ("specular=0.5,2,0.3", "specular position"),
            (
                "halftone_angles=1,2",
                "`halftone_angles` takes four numbers",
            ),
            ("damage_mix=1,2", "`damage_mix` takes six numbers"),
            ("cap=ff0000", "`cap` needs `bottle`"),
            ("samples=9", "`samples` must be between 1 and 8, got 9"),
            ("bottle=285a3280", "opaque"),
        ] {
            let req = format!(
                "op=scene\nwidth=200\nheight=120\ncode\nformat=Code128\ndata=41\nat=100,60\nmodule_px=1\n{bad}"
            );
            let error = run(req.as_bytes(), &[]).unwrap_err();
            assert_eq!(error.code, "invalid_option", "{bad}");
            assert!(error.message.contains(message), "{}", error.message);
        }
    }

    #[cfg(feature = "augment")]
    #[test]
    fn explicit_scene_is_exact_and_codes_keep_their_seeds() {
        let one = "code\nformat=Code128\ndata=41\nat=60,60\nmodule_px=1\nwarp=1\ndamage=0.05";
        let two = "code\nformat=Code128\ndata=42\nat=300,60\nmodule_px=1\nwarp=1\ndamage=0.05";
        let head = "op=scene\nwidth=360\nheight=120\nseed=3\n";
        let a = run(format!("{head}{one}\n{two}").as_bytes(), &[]).unwrap();
        let b = run(format!("{head}{two}\n{one}").as_bytes(), &[]).unwrap();
        assert_eq!(a.1, b.1, "reordering codes changes nothing");
        // A code without `at` is drawn at random.
        let req = format!("{head}code\nformat=Code128\ndata=41\nmodule_px=1\nrandom=1");
        assert!(run(req.as_bytes(), &[]).is_ok());
        // Gradient background with an angle.
        let req = "op=scene\nwidth=40\nheight=20\nbackground=gradient:000000,ffffff,0";
        let (_, px) = run(req.as_bytes(), &[]).unwrap();
        assert!(px[39] > px[0] + 200, "{} {}", px[0], px[39]);
    }

    #[cfg(feature = "augment")]
    #[test]
    fn scene_effects_are_checked() {
        for (bad, message) in [
            ("glare=0.5", "`glare` takes four numbers"),
            ("glare=0.5,2,0.5,0.1", "glare x"),
            ("white_balance=0.5", "unknown key: white_balance"),
            ("noise=nan", "`noise` must be between 0 and 255, got NaN"),
            (
                "jpeg_quality=200",
                "`jpeg_quality` must be between 0 and 100, got 200",
            ),
            ("decoys=256", "`decoys` must be between 0 and 255, got 256"),
            (
                "random_effects=2",
                "`random_effects` must be between 0 and 1, got 2",
            ),
        ] {
            let req = format!("op=scene\nwidth=20\nheight=20\n{bad}");
            let error = run(req.as_bytes(), &[]).unwrap_err();
            assert_eq!(error.code, "invalid_option");
            assert!(error.message.contains(message), "{}", error.message);
        }
    }
}
