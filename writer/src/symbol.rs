// Sampling converts between module coordinates in `f32` and module indices; symbol sizes
// stay far below 2^24 and out-of-range indices read as light.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use crate::Format;

/// Row-major grid of modules; `true` is dark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BitMatrix {
    /// Columns.
    pub width: usize,
    /// Rows.
    pub height: usize,
    /// `width * height` modules, row by row.
    pub modules: Vec<bool>,
}

impl BitMatrix {
    /// All-light matrix.
    #[must_use]
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            modules: vec![false; width * height],
        }
    }

    /// Module at column `x`, row `y`.
    #[must_use]
    #[inline]
    pub fn get(&self, x: usize, y: usize) -> bool {
        self.modules[y * self.width + x]
    }

    /// Set the module at column `x`, row `y`.
    #[inline]
    pub fn set(&mut self, x: usize, y: usize, dark: bool) {
        self.modules[y * self.width + x] = dark;
    }

    /// Rows as strings of `#` (dark) and `.` (light), one per line.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut out = String::with_capacity((self.width + 1) * self.height);
        for row in self.modules.chunks(self.width.max(1)) {
            out.extend(row.iter().map(|&d| if d { '#' } else { '.' }));
            out.push('\n');
        }
        out
    }
}

/// Linear (1D) symbol: alternating bar and space widths in modules, starting
/// with a bar. A symbol that starts with a space (Korea Post) has a first
/// bar of width 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linear {
    /// Bar, space, bar, ... widths in modules.
    pub widths: Vec<u8>,
    /// Default bar height in modules.
    pub height: u16,
}

impl Linear {
    /// Bar height in modules for formats without a specified height.
    pub(crate) const DEFAULT_HEIGHT: u16 = 50;

    pub(crate) fn new(widths: Vec<u8>, height: u16) -> Self {
        Self { widths, height }
    }

    /// Build from one flag per module (`true` = bar); must start with a bar.
    pub(crate) fn from_modules(modules: &[bool], height: u16) -> Self {
        let mut widths: Vec<u8> = Vec::new();
        let mut current = true;
        let mut run = 0u8;
        for &m in modules {
            if m == current {
                run += 1;
            } else {
                widths.push(run);
                current = m;
                run = 1;
            }
        }
        if run > 0 && current {
            widths.push(run);
        }
        Self::new(widths, height)
    }

    /// Width in modules.
    #[must_use]
    pub fn width(&self) -> usize {
        self.widths.iter().map(|&w| usize::from(w)).sum()
    }

    /// One flag per module across the symbol; `true` is a bar.
    #[must_use]
    pub fn modules(&self) -> Vec<bool> {
        let mut out = Vec::with_capacity(self.width());
        for (i, &w) in self.widths.iter().enumerate() {
            out.extend(std::iter::repeat_n(i % 2 == 0, usize::from(w)));
        }
        out
    }
}

/// One bar of a four-state postal code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FourStateBar {
    /// Short bar covering the tracker region only.
    Tracker,
    /// Tracker plus the upper half.
    Ascender,
    /// Tracker plus the lower half.
    Descender,
    /// Full height.
    Full,
}

/// Four-state postal symbol: one bar per entry, each one module wide.
#[derive(Clone, Debug, PartialEq)]
pub struct FourState {
    /// Bars from left to right.
    pub bars: Vec<FourStateBar>,
    /// Distance between bar starts in modules (the gap is `pitch - 1`).
    pub pitch: u16,
    /// Full bar height in modules.
    pub height: u16,
    /// Tracker (centre band) height in modules.
    pub tracker: u16,
}

impl FourState {
    /// Vertical extent (top, bottom) of a bar in modules from the top.
    #[must_use]
    pub fn extent(&self, bar: FourStateBar) -> (u16, u16) {
        let lo = (self.height - self.tracker) / 2;
        let hi = lo + self.tracker;
        match bar {
            FourStateBar::Tracker => (lo, hi),
            FourStateBar::Ascender => (0, hi),
            FourStateBar::Descender => (lo, self.height),
            FourStateBar::Full => (0, self.height),
        }
    }
}

/// Geometry of a symbol.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum SymbolKind {
    /// Square modules: 2D matrix codes and stacked codes (PDF417 rows are
    /// several modules high).
    Matrix(BitMatrix),
    /// Bars and spaces.
    Linear(Linear),
    /// Four-state postal bars.
    FourState(FourState),
    /// `MaxiCode`: 33 rows of 30 hexagons, odd rows shifted right by half a
    /// module, around a bullseye. The module size is the hexagon width.
    Hexagonal(BitMatrix),
    /// `DotCode`: round dots centred in the cells of a grid, `DOT_FILL` of a
    /// module across. The module size is the grid pitch.
    Dots(BitMatrix),
}

/// Quiet zone in modules.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuietZone {
    /// Left.
    pub left: u16,
    /// Right.
    pub right: u16,
    /// Top.
    pub top: u16,
    /// Bottom.
    pub bottom: u16,
}

impl QuietZone {
    /// The same margin on every side.
    #[must_use]
    pub const fn uniform(modules: u16) -> Self {
        Self {
            left: modules,
            right: modules,
            top: modules,
            bottom: modules,
        }
    }
}

/// Vertical distance between `MaxiCode` hexagon rows, in hexagon widths.
pub const HEX_ROW: f32 = 0.866_025_4;
/// Height of a `MaxiCode` hexagon (corner to corner) in hexagon widths.
pub const HEX_HEIGHT: f32 = 1.154_700_5;
/// Size of a drawn hexagon relative to the tiling hexagon. Zint draws 0.87;
/// the standard's printed hexagons tile completely. 0.9 keeps neighbouring
/// dark modules apart like Zint and gave the most reliable reads.
pub const HEX_FILL: f32 = 0.9;
/// Diameter of a `DotCode` dot relative to the grid pitch (Zint's default 0.8).
pub const DOT_FILL: f32 = 0.8;
/// Centre of the `MaxiCode` bullseye in module units from the symbol's top-left.
pub const BULLSEYE: (f32, f32) = (14.5, 16.0 * HEX_ROW + HEX_HEIGHT / 2.0);
/// Bullseye ring edges (from the outside in), in hexagon widths. Six equal
/// bands of 0.7845 around a light core of radius 1/sqrt(3); the rings are dark
/// between edges 0 and 1, 2 and 3, 4 and 5 (Zint's drawing of ISO/IEC 16023).
pub const BULLSEYE_RADII: [f32; 6] = [4.5, 3.7155, 2.931, 2.1465, 1.362, 0.5775];

/// An encoded barcode, independent of resolution.
#[derive(Clone, Debug, PartialEq)]
pub struct Symbol {
    /// Format.
    pub format: Format,
    /// Geometry.
    pub kind: SymbolKind,
    /// What the symbol says: the encoded data as text, as a reader reports it
    /// (for retail codes, the digits including the check digit; separators of
    /// GS1 data and add-on digits have their own rules, see the format).
    pub text: String,
    /// The line [`crate::RenderOptions::human_readable`] prints, which can
    /// differ from [`text`](Self::text): grouped retail digits (with the
    /// add-on's), GS1 application identifiers in parentheses, prefixes such
    /// as `PZN - `. Empty for matrix codes. Replace it to print something
    /// else; retail codes keep their digit layout as long as the groups
    /// between the spaces keep their lengths.
    pub printed: String,
    /// Recommended quiet zone.
    pub quiet_zone: QuietZone,
    /// Application variant the symbol was encoded as ([`crate::Options::variant`]).
    pub variant: Option<crate::Variant>,
}

/// What a renderer needs to know about a QR Code symbol (not Micro QR or
/// rMQR); see [`Symbol::qr_info`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct QrInfo {
    /// Version 1-40; the symbol is `17 + 4 * version` modules square.
    pub version: u8,
    /// Error-correction level: 0-3 = L, M, Q, H, as [`crate::Options::ecc`].
    pub ecc: u8,
    /// `true` for every function module: finder patterns with their
    /// separators, alignment patterns, timing patterns, format and version
    /// information and the dark module. The rest carries codewords.
    pub function: BitMatrix,
    /// Centres (column, row) of the alignment patterns.
    pub alignment: Vec<(usize, usize)>,
}

impl QrInfo {
    /// Top-left module (column, row) of the three 7 by 7 finder patterns.
    #[must_use]
    pub fn finders(&self) -> [(usize, usize); 3] {
        let far = self.function.width - 7;
        [(0, 0), (far, 0), (0, far)]
    }
}

impl Symbol {
    /// Version, error-correction level and function modules of a QR Code
    /// symbol, read from its matrix; `None` for every other format (Micro QR
    /// and rMQR included).
    #[must_use]
    pub fn qr_info(&self) -> Option<QrInfo> {
        match (&self.kind, self.format) {
            (SymbolKind::Matrix(m), Format::QrCode) => crate::qr::info(m),
            _ => None,
        }
    }

    pub(crate) fn new(format: Format, kind: SymbolKind, text: String) -> Self {
        let (left, right, top, bottom) = format.quiet_zone();
        let mut quiet_zone = QuietZone {
            left,
            right,
            top,
            bottom,
        };
        if format == Format::DataBarExpanded && matches!(kind, SymbolKind::Linear(_)) {
            quiet_zone.top = 0;
            quiet_zone.bottom = 0;
        }
        let printed = crate::hrt::printed(format, &text);
        Self {
            format,
            kind,
            text,
            printed,
            quiet_zone,
            variant: None,
        }
    }

    /// Width in modules, without the quiet zone.
    #[must_use]
    pub fn width(&self) -> f32 {
        match &self.kind {
            SymbolKind::Matrix(m) | SymbolKind::Dots(m) => m.width as f32,
            SymbolKind::Linear(l) => l.width() as f32,
            SymbolKind::FourState(f) => f32::from(f.pitch) * (f.bars.len().max(1) - 1) as f32 + 1.0,
            SymbolKind::Hexagonal(m) => m.width as f32 + 0.5,
        }
    }

    /// Height in modules, without the quiet zone.
    #[must_use]
    pub fn height(&self) -> f32 {
        match &self.kind {
            SymbolKind::Matrix(m) | SymbolKind::Dots(m) => m.height as f32,
            SymbolKind::Linear(l) => f32::from(l.height),
            SymbolKind::FourState(f) => f32::from(f.height),
            SymbolKind::Hexagonal(m) => (m.height - 1) as f32 * HEX_ROW + HEX_HEIGHT,
        }
    }

    /// Whether the point (`u`, `v`), in modules from the symbol's top-left
    /// corner (quiet zone excluded), is dark. Points outside are light.
    #[must_use]
    pub fn dark_at(&self, u: f32, v: f32) -> bool {
        if u < 0.0 || v < 0.0 {
            return false;
        }
        match &self.kind {
            SymbolKind::Matrix(m) => matrix_dark(m, u, v),
            SymbolKind::Linear(l) => {
                if v >= f32::from(l.height) {
                    return false;
                }
                linear_dark(&l.widths, u)
            }
            SymbolKind::FourState(f) => four_state_dark(f, u, v),
            SymbolKind::Hexagonal(m) => hex_dark(m, u, v),
            SymbolKind::Dots(m) => dot_dark(m, u, v),
        }
    }
}

#[inline]
fn matrix_dark(m: &BitMatrix, u: f32, v: f32) -> bool {
    let (x, y) = (u as usize, v as usize);
    x < m.width && y < m.height && m.get(x, y)
}

fn dot_dark(m: &BitMatrix, u: f32, v: f32) -> bool {
    let (x, y) = (u as usize, v as usize);
    if x >= m.width || y >= m.height || !m.get(x, y) {
        return false;
    }
    let (dx, dy) = (u.fract() - 0.5, v.fract() - 0.5);
    dx * dx + dy * dy <= DOT_FILL * DOT_FILL / 4.0
}

fn linear_dark(widths: &[u8], u: f32) -> bool {
    let mut x = u as usize;
    for (i, &w) in widths.iter().enumerate() {
        let w = usize::from(w);
        if x < w {
            return i % 2 == 0;
        }
        x -= w;
    }
    false
}

fn four_state_dark(f: &FourState, u: f32, v: f32) -> bool {
    let pitch = f32::from(f.pitch);
    let i = (u / pitch) as usize;
    if i >= f.bars.len() || u - i as f32 * pitch >= 1.0 {
        return false;
    }
    let (top, bottom) = f.extent(f.bars[i]);
    v >= f32::from(top) && v < f32::from(bottom)
}

fn hex_dark(m: &BitMatrix, u: f32, v: f32) -> bool {
    let (cx, cy) = BULLSEYE;
    let r = ((u - cx).powi(2) + (v - cy).powi(2)).sqrt();
    if r < BULLSEYE_RADII[0] {
        // The bullseye; the nearest data hexagon centre is 5 modules away.
        let ring = BULLSEYE_RADII.iter().position(|&edge| r > edge);
        return matches!(ring, Some(1 | 3 | 5));
    }
    // Nearest hexagon centre among the two candidate rows.
    let row_f = (v - HEX_HEIGHT / 2.0) / HEX_ROW;
    let base = row_f.floor() as isize;
    let mut best = (f32::INFINITY, 0usize, 0usize);
    for row in [base, base + 1] {
        if row < 0 || row as usize >= m.height {
            continue;
        }
        let shift = if row % 2 == 1 { 1.0 } else { 0.5 };
        let col = (u - shift).round();
        if col < 0.0 || col as usize >= m.width {
            continue;
        }
        let (hx, hy) = (col + shift, row as f32 * HEX_ROW + HEX_HEIGHT / 2.0);
        let d = (u - hx).powi(2) + (v - hy).powi(2);
        if d < best.0 {
            best = (d, col as usize, row as usize);
        }
    }
    if best.0.is_infinite() || !m.get(best.1, best.2) {
        return false;
    }
    // Pointy-top hexagon centred on the nearest centre, `HEX_FILL` of a module wide.
    let shift = if best.2 % 2 == 1 { 1.0 } else { 0.5 };
    let dx = (u - (best.1 as f32 + shift)).abs();
    let dy = (v - (best.2 as f32 * HEX_ROW + HEX_HEIGHT / 2.0)).abs();
    dx <= 0.5 * HEX_FILL && dx + dy * 1.732_050_8 <= HEX_FILL
}

/// Module flags from a pattern string of `1` (bar) and `0` (space).
pub(crate) fn pattern(bits: &str, out: &mut Vec<bool>) {
    out.extend(bits.bytes().map(|b| b == b'1'));
}
