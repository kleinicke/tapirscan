//! Human-readable interpretation (the printed line) and extended guard bars.
//!
//! The retail layout follows the GS1 General Specifications (EAN/UPC symbol
//! dimensions): guard bars, and the first and last symbol characters of UPC-A,
//! reach 5X below the other bars; the digits start 1X below the bars and are
//! 8X high; the outer digits of UPC-A and UPC-E are at most 4X wide; add-on
//! digits stand above shortened add-on bars. Other symbols get one centred
//! line below. The linear part of an EAN/UPC composite gets the retail layout
//! too.

// Module coordinates of symbols and glyphs stay far below 2^24, and rounded
// margins are clamped.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use crate::render::{RenderOptions, grid};
use crate::symbol::{BitMatrix, QuietZone, Symbol, SymbolKind};
use crate::{Format, Options, Variant, font, gs1};

/// How far guard bars reach below the other bars, in modules.
const GUARD_EXTENSION: usize = 5;
/// Light rows between bars and text.
const GAP: f32 = 1.0;
/// Size of the outer digits of UPC-A and UPC-E: 4 modules wide.
const SMALL: f32 = 0.8;
/// Height of the digits of a retail symbol in modules (GS1: about 8.3X).
const DIGIT_HEIGHT: f32 = 8.0;
/// Light rows between the bearer box of an ITF-14 and its text: the
/// specification asks for 1.02 mm, which is 2.1X at the nominal 0.495 mm.
const BEARER_GAP: f32 = 2.1;

/// Light modules between a retail symbol and its add-on (7 to 12). UPC-A
/// takes the widest so that its check digit keeps 5X from the guard bars.
pub(crate) fn add_on_gap(format: Format) -> usize {
    if format == Format::Upca { 12 } else { 9 }
}
/// Font pixel sizes in modules a centred line may use, largest first.
const SIZES: [f32; 3] = [1.0, 0.75, 0.5];

/// The line printed for a symbol holding `text`, before anything only the
/// encoder knows (add-on digits, GS1 element strings). Matrix codes have none.
pub(crate) fn printed(format: Format, text: &str) -> String {
    use Format as F;
    if matches!(
        format,
        F::QrCode
            | F::MicroQrCode
            | F::RmQrCode
            | F::DataMatrix
            | F::Pdf417
            | F::MicroPdf417
            | F::Aztec
            | F::MaxiCode
            | F::HanXin
            | F::DotCode
    ) {
        return String::new();
    }
    let text = clean(text);
    // An EAN/UPC composite is a matrix symbol with a retail linear part.
    let groups = retail(format).map(|r| r.groups);
    match (format, groups) {
        (_, Some(groups)) => split(&text, groups),
        (F::Code32, _) => format!("A{text}"),
        (F::Pzn, _) => format!("PZN - {text}"),
        (F::DataBar | F::DataBarLimited, _) => match text.strip_prefix("01") {
            Some(gtin) => format!("(01){gtin}"),
            None => text,
        },
        _ => text,
    }
}

/// Add what the payload says and the symbol's text does not: the add-on
/// digits of retail codes and the brackets around GS1 application identifiers.
pub(crate) fn complete(symbol: &mut Symbol, data: &[u8], options: &Options) {
    if symbol.printed.is_empty() {
        return;
    }
    let element_strings = symbol.format == Format::DataBarExpanded
        || (options.gs1 && symbol.format == Format::Code128);
    if element_strings && let Some(line) = gs1::printed(data) {
        symbol.printed = line;
    }
    if let Some(add_on) = &options.add_on {
        symbol.printed.push(' ');
        symbol.printed.push_str(add_on);
    }
}

/// Conventions of the application variants.
pub(crate) fn variant(symbol: &mut Symbol) {
    if symbol.printed.is_empty() {
        return;
    }
    match symbol.variant {
        // The HIBC line stands between asterisks.
        Some(Variant::Hibc) => symbol.printed = format!("*{}*", symbol.printed),
        // Indicator, GS1 prefix, company and item, check digit.
        Some(Variant::Itf14) => symbol.printed = split(&symbol.printed, &[1, 2, 5, 5, 1]),
        // Service indicator, serial number in threes, country.
        Some(Variant::UpuS10) => symbol.printed = split(&symbol.printed, &[2, 3, 3, 3, 2]),
        _ => {}
    }
}

/// `text` cut into groups of the given lengths, separated by spaces. Text of
/// another length stays as it is.
fn split(text: &str, groups: &[usize]) -> String {
    if !text.is_ascii() || text.len() != groups.iter().sum::<usize>() {
        return text.to_owned();
    }
    let mut rest = text;
    let parts: Vec<_> = groups
        .iter()
        .map(|&n| {
            let (head, tail) = rest.split_at(n);
            rest = tail;
            head
        })
        .collect();
    parts.join(" ")
}

/// Control characters have no glyph; print a space.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Where the guard bars and digits of a retail symbol are, in modules.
struct Retail {
    /// Width without an add-on.
    width: usize,
    /// Columns of the bars that reach down.
    guards: &'static [(usize, usize)],
    /// Lengths of the printed digit groups.
    groups: &'static [usize],
    /// Per group: the first module of its characters, `None` outside.
    inside: &'static [Option<usize>],
}

fn retail(format: Format) -> Option<Retail> {
    Some(match format {
        Format::Ean13 => Retail {
            width: 95,
            guards: &[(0, 3), (45, 50), (92, 95)],
            groups: &[1, 6, 6],
            inside: &[None, Some(3), Some(50)],
        },
        Format::Upca => Retail {
            width: 95,
            guards: &[(0, 10), (45, 50), (85, 95)],
            groups: &[1, 5, 5, 1],
            inside: &[None, Some(10), Some(50), None],
        },
        Format::Ean8 => Retail {
            width: 67,
            guards: &[(0, 3), (31, 36), (64, 67)],
            groups: &[4, 4],
            inside: &[Some(3), Some(36)],
        },
        Format::Upce => Retail {
            width: 51,
            guards: &[(0, 3), (45, 51)],
            groups: &[1, 6, 1],
            inside: &[None, Some(3), None],
        },
        _ => return None,
    })
}

/// One piece of text: font pixels `px` modules wide and `py` high with the
/// top-left corner at (`x`, `y`) modules from the symbol's.
#[derive(Clone, Debug)]
pub(crate) struct Run {
    pub x: f32,
    pub y: f32,
    pub px: f32,
    pub py: f32,
    pub bits: BitMatrix,
}

impl Run {
    fn new(text: &str, x: f32, y: f32, px: f32) -> Option<Self> {
        font::line(text).map(|bits| Self {
            x,
            y,
            px,
            py: px,
            bits,
        })
    }

    /// A digit of a retail symbol: `px` wide, stretched to `DIGIT_HEIGHT`
    /// (scaled with `px`).
    fn digit(text: &str, x: f32, y: f32, px: f32) -> Option<Self> {
        let mut run = Self::new(text, x, y, px)?;
        run.py = px * DIGIT_HEIGHT / font::ASCENT as f32;
        Some(run)
    }

    fn right(&self) -> f32 {
        self.x + self.bits.width as f32 * self.px
    }

    fn bottom(&self) -> f32 {
        self.y + self.bits.height as f32 * self.py
    }

    #[inline]
    pub fn dark(&self, u: f32, v: f32) -> bool {
        let (x, y) = ((u - self.x) / self.px, (v - self.y) / self.py);
        x >= 0.0
            && y >= 0.0
            && (x as usize) < self.bits.width
            && (y as usize) < self.bits.height
            && self.bits.get(x as usize, y as usize)
    }
}

/// Everything that is inked, in modules from the top-left corner of the
/// symbol.
pub(crate) struct Art {
    /// Bars or modules; taller than `size` when guard bars reach down. `None`
    /// for `MaxiCode` and `DotCode`.
    pub bars: Option<BitMatrix>,
    /// The printed text.
    pub text: Vec<Run>,
    /// The line it spells; empty without text.
    #[cfg_attr(not(feature = "augment"), allow(dead_code))] // scene ground truth
    pub line: String,
    /// The symbol itself: all bars at their nominal height, no text.
    pub size: (f32, f32),
    /// From the symbol to the edges of the drawing: the quiet zone, widened
    /// where text or longer bars need the room.
    pub margin: QuietZone,
    /// First row at which every bar has started: add-on bars start lower to
    /// leave room for their digits.
    #[cfg_attr(not(feature = "augment"), allow(dead_code))] // scene probes
    pub full_from: f32,
    /// A linear symbol of fractional bar height: the index of its last bar
    /// row and that row's height in modules (the rows before it are one
    /// module high, the rows after it, the guard bars' extension, too).
    pub stretch: Option<(usize, f32)>,
}

impl Art {
    /// Where row `r` of `bars` starts, in modules from the top of the bars.
    pub fn row_edge(&self, r: usize) -> f32 {
        match self.stretch {
            Some((last, height)) if r > last => r as f32 + height - 1.0,
            _ => r as f32,
        }
    }

    /// The row of `bars` that covers `v` modules from the top of the bars.
    pub fn row_at(&self, v: f32) -> Option<usize> {
        if v < 0.0 {
            return None;
        }
        Some(match self.stretch {
            Some((last, height)) if v >= last as f32 => {
                let below = v - last as f32 - height;
                if below < 0.0 {
                    last
                } else {
                    last + 1 + below as usize
                }
            }
            _ => v as usize,
        })
    }
}

pub(crate) fn art(symbol: &Symbol, options: &RenderOptions) -> Art {
    let mut bars = grid(symbol, options.bar_height);
    let base_rows = bars.as_ref().map_or(0, |m| m.height);
    // Linear bars are as high as asked, though drawn from whole rows.
    let bar_height = match (&symbol.kind, options.bar_height) {
        (SymbolKind::Linear(_), Some(h)) => Some(h),
        _ => None,
    };
    let size = bars
        .as_ref()
        .map_or((symbol.width(), symbol.height()), |m| {
            (m.width as f32, bar_height.unwrap_or(m.height as f32))
        });
    let stretch = bar_height.and_then(|h| {
        let last = h - (base_rows - 1) as f32;
        ((last - 1.0).abs() > 1e-6).then_some((base_rows - 1, last))
    });
    let quiet = options.quiet_zone.unwrap_or(symbol.quiet_zone);
    // Only an EAN/UPC composite is a matrix symbol with a retail layout.
    let layout = match symbol.kind {
        SymbolKind::Linear(_) | SymbolKind::Matrix(_) => retail(symbol.format),
        _ => None,
    };
    let mut text = Vec::new();
    let mut full_from = 0.0;
    let mut line = String::new();
    if options.human_readable {
        line.clone_from(&symbol.printed);
        if options.asterisks
            && matches!(symbol.format, Format::Code39 | Format::Code39Extended)
            && symbol.variant != Some(Variant::Hibc)
            && !line.is_empty()
        {
            line = format!("*{line}*");
        }
    }
    let mut placed = false;
    if let (Some(r), Some(m)) = (&layout, &mut bars) {
        let height = m.height;
        // The linear bars start at the first dark module of the last row.
        let x0 = (0..m.width).find(|&x| m.get(x, height - 1)).unwrap_or(0);
        let down = if options.guard_bars.unwrap_or(true) {
            GUARD_EXTENSION
        } else {
            0
        };
        // Composites are wider than their linear part, but have no add-on.
        let add_on = (matches!(symbol.kind, SymbolKind::Linear(_)) && m.width > r.width)
            .then_some(r.width + add_on_gap(symbol.format));
        let groups: Vec<_> = line.split_whitespace().collect();
        placed = groups.len() == r.groups.len() + usize::from(add_on.is_some())
            && groups
                .iter()
                .zip(r.groups)
                .all(|(g, &n)| g.chars().count() == n);
        // Add-on digits stand at the top, their bars start 1X below them.
        let mut top = 0;
        if placed && add_on.is_some() {
            top = (DIGIT_HEIGHT as usize + 1).min(height / 2);
            full_from = top as f32;
        }
        if down > 0 || top > 0 {
            *m = reshape(m, down, r.guards, x0, add_on.map(|a| (a, top)));
        }
        if placed {
            let y = size.1 + GAP;
            digits(r, &groups, (x0 as f32, y), symbol.format, &mut text);
            if let (Some(start), Some(&add_digits)) = (add_on, groups.get(r.groups.len())) {
                // Each digit over its character: 4 modules of start guard,
                // then 7 modules and a 2-module separator per digit.
                let y = top as f32 - GAP - DIGIT_HEIGHT;
                for (i, c) in add_digits.chars().enumerate() {
                    let x = (start + 5 + 9 * i) as f32;
                    text.extend(Run::digit(c.encode_utf8(&mut [0; 4]), x, y, 1.0));
                }
            }
        }
    }
    if !placed {
        let below = size.1 + bars.as_ref().map_or(0, |m| m.height - base_rows) as f32;
        let around = f32::from(quiet.left) + f32::from(quiet.right);
        let gap = if symbol.variant == Some(Variant::Itf14) {
            BEARER_GAP
        } else {
            GAP
        };
        text.extend(centred(&line, size.0, around, below + gap));
    }
    let down = bars.as_ref().map_or(0, |m| m.height - base_rows);
    let margin = margin(quiet, size, down, &text);
    Art {
        bars,
        text,
        line,
        size,
        margin,
        full_from,
        stretch,
    }
}

/// The bar grid with the guard columns (`guards`, in modules from the first
/// bar at column `x0`) reaching `down` rows further and the add-on starting at
/// row `top` and ending with the guards.
fn reshape(
    m: &BitMatrix,
    down: usize,
    guards: &[(usize, usize)],
    x0: usize,
    add_on: Option<(usize, usize)>,
) -> BitMatrix {
    let mut out = BitMatrix::new(m.width, m.height + down);
    let last = m.height - 1;
    for x in 0..m.width {
        let guard = guards.iter().any(|&(a, b)| (x0 + a..x0 + b).contains(&x));
        let extended = guard || add_on.is_some_and(|(start, _)| x >= start);
        let to = if extended { out.height } else { m.height };
        for y in 0..to {
            // Extra rows repeat the last one.
            if m.get(x, y.min(last)) {
                out.set(x, y, true);
            }
        }
        if let Some((start, top)) = add_on
            && x >= start
        {
            for y in 0..top {
                out.set(x, y, false);
            }
        }
    }
    out
}

/// The digits below a retail symbol of `format` whose first bar is at
/// `origin.0` modules, their tops at row `origin.1`.
fn digits(r: &Retail, groups: &[&str], origin: (f32, f32), format: Format, out: &mut Vec<Run>) {
    let (x0, y) = origin;
    for (i, (&group, &inside)) in groups.iter().zip(r.inside).enumerate() {
        if let Some(start) = inside {
            for (k, c) in group.chars().enumerate() {
                // 5 font pixels in the middle of a 7-module character.
                let x = x0 + (start + 7 * k + 1) as f32;
                out.extend(Run::digit(c.encode_utf8(&mut [0; 4]), x, y, 1.0));
            }
            continue;
        }
        let width = font::WIDTH as f32;
        let (x, px) = match (i, r.groups.len()) {
            // The 13th digit of EAN-13 is as large as the others.
            (0, 3) if r.width == 95 => (-5.0 - width, 1.0),
            (0, _) => (-5.0 - width * SMALL, SMALL),
            // UPC check digits: 5X right of UPC-A, 3X right of UPC-E.
            _ => {
                let gap = if format == Format::Upca { 5.0 } else { 3.0 };
                (r.width as f32 + gap, SMALL)
            }
        };
        // Bottoms line up with the other digits.
        out.extend(Run::digit(group, x0 + x, y + DIGIT_HEIGHT * (1.0 - px), px));
    }
}

/// One line centred under a symbol `width` modules wide, in the largest font
/// that fits the symbol, else the symbol and its quiet zone (`around`), else
/// the smallest.
fn centred(line: &str, width: f32, around: f32, y: f32) -> Option<Run> {
    let mut run = Run::new(line.trim(), 0.0, y, 1.0)?;
    let length = run.bits.width as f32;
    run.px = [width, width + around - 2.0]
        .iter()
        .find_map(|&room| SIZES.into_iter().find(|px| length * px <= room))
        .unwrap_or(SIZES[SIZES.len() - 1]);
    run.x = ((width - length * run.px) / 2.0).floor();
    Some(run)
}

/// The margins around a symbol of `size` whose bars reach `down` rows below.
fn margin(quiet: QuietZone, size: (f32, f32), down: usize, text: &[Run]) -> QuietZone {
    let whole = |v: f32| (v - 1e-3).ceil().clamp(0.0, f32::from(u16::MAX)) as u16;
    let mut out = quiet;
    out.bottom = whole(down as f32 + f32::from(quiet.bottom));
    for run in text {
        out.left = out.left.max(whole(-run.x));
        out.right = out.right.max(whole(run.right() - size.0));
        out.top = out.top.max(whole(-run.y));
        if run.bottom() > size.1 {
            // At least one light row under the text.
            let below = run.bottom() - size.1 + f32::from(quiet.bottom.max(1));
            out.bottom = out.bottom.max(whole(below));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Format, encode, render, svg};

    fn symbol(format: Format, data: &str, options: &Options) -> Symbol {
        encode(format, data.as_bytes(), options).expect("encode")
    }

    fn plain(format: Format, data: &str) -> Symbol {
        symbol(format, data, &Options::default())
    }

    fn drawn(human_readable: bool, guard_bars: Option<bool>) -> RenderOptions {
        RenderOptions {
            human_readable,
            guard_bars,
            ..RenderOptions::default()
        }
    }

    #[test]
    fn printed_lines_follow_the_format() {
        for (format, data, line) in [
            (Format::Ean13, "400638133393", "4 006381 333931"),
            (Format::Upca, "03600029145", "0 36000 29145 2"),
            (Format::Ean8, "9638507", "9638 5074"),
            (Format::Upce, "0123456", "0 123456 5"),
            (Format::Code39, "AB-1", "AB-1"),
            (Format::QrCode, "x", ""),
        ] {
            assert_eq!(plain(format, data).printed, line, "{format}");
        }
        let o = Options {
            add_on: Some("12".into()),
            ..Options::default()
        };
        assert_eq!(
            symbol(Format::Ean13, "400638133393", &o).printed,
            "4 006381 333931 12"
        );
        let o = Options {
            gs1: true,
            ..Options::default()
        };
        let gs1 = symbol(Format::Code128, "(01)09501101530003(10)AB12", &o);
        assert_eq!(gs1.printed, "(01)09501101530003(10)AB12");
        let o = Options {
            variant: Some(Variant::Itf14),
            ..Options::default()
        };
        let itf = symbol(Format::Itf, "1234567890123", &o);
        assert_eq!(itf.printed, "1 23 45678 90123 1");
        assert_eq!(itf.text, "12345678901231");
    }

    #[test]
    fn asterisks_are_printed_on_request() {
        let s = plain(Format::Code39, "AB");
        let mut o = drawn(true, None);
        assert_eq!(art(&s, &o).line, "AB");
        o.asterisks = true;
        assert_eq!(art(&s, &o).line, "*AB*");
    }

    #[test]
    fn guard_bars_reach_five_modules_down() {
        let s = plain(Format::Ean13, "400638133393");
        let a = art(&s, &drawn(false, Some(true)));
        let bars = a.bars.expect("bars");
        let nominal = a.size.1 as usize;
        assert_eq!(bars.height, nominal + 5);
        // The start guard reaches down, the first digit's bars do not.
        assert!(bars.get(0, nominal + 4) && bars.get(2, nominal + 4));
        assert!((3..45).all(|x| !bars.get(x, nominal)));
        assert!(a.text.is_empty());
        assert_eq!(a.margin.bottom, 5);
    }

    #[test]
    fn upca_end_characters_reach_down() {
        let s = plain(Format::Upca, "03600029145");
        let a = art(&s, &drawn(true, None));
        let bars = a.bars.expect("bars");
        let nominal = a.size.1 as usize;
        for x in (0..10).chain(85..95) {
            assert_eq!(bars.get(x, nominal + 4), bars.get(x, 0), "column {x}");
        }
        assert!((10..45).all(|x| !bars.get(x, nominal)));
    }

    #[test]
    fn add_on_bars_start_below_their_digits() {
        let o = Options {
            add_on: Some("12345".into()),
            ..Options::default()
        };
        let s = symbol(Format::Ean13, "400638133393", &o);
        let a = art(&s, &drawn(true, None));
        let bars = a.bars.expect("bars");
        assert!(a.full_from > 0.0);
        let add_on = 95 + add_on_gap(Format::Ean13);
        assert!((add_on..bars.width).all(|x| !bars.get(x, 0)));
        // Add-on bars end with the guard bars.
        assert!(bars.get(add_on, bars.height - 1));
        let above = a.text.iter().filter(|r| r.bottom() <= a.full_from).count();
        assert_eq!(above, 5);
    }

    #[test]
    fn upca_check_digit_keeps_five_modules_from_the_add_on_too() {
        let o = Options {
            add_on: Some("12".into()),
            ..Options::default()
        };
        let a = art(&symbol(Format::Upca, "03600029145", &o), &drawn(true, None));
        // Last digit: the single character after the digit groups.
        let check = a.text.iter().find(|r| r.x > 95.0 && r.bottom() > a.size.1);
        let check = check.expect("check digit");
        assert!((check.x - 100.0).abs() < 1e-3, "{}", check.x);
        let bars = a.bars.expect("bars");
        // 12 light modules before the add-on guard.
        assert!((95..107).all(|x| !bars.get(x, bars.height - 1)));
        assert!(bars.get(107, bars.height - 1));
    }

    #[test]
    fn digits_are_eight_modules_high() {
        let a = art(&plain(Format::Ean13, "400638133393"), &drawn(true, None));
        for r in &a.text {
            assert!((r.bits.height as f32 * r.py - 8.0 * r.px).abs() < 1e-3);
        }
    }

    #[test]
    fn itf14_text_keeps_a_wide_gap_to_the_bearer_box() {
        let o = Options {
            variant: Some(Variant::Itf14),
            ..Options::default()
        };
        let s = symbol(Format::Itf, "1234567890123", &o);
        let a = art(&s, &drawn(true, None));
        let bars = a.bars.as_ref().expect("bars");
        assert!((a.text[0].y - (bars.height as f32 + BEARER_GAP)).abs() < 1e-3);
    }

    #[test]
    fn composites_get_the_retail_layout() {
        let o = Options {
            composite: Some("(21)1".into()),
            ..Options::default()
        };
        let s = symbol(Format::Ean13, "400638133393", &o);
        assert_eq!(s.printed, "4 006381 333931");
        let a = art(&s, &drawn(true, None));
        let bars = a.bars.as_ref().expect("bars");
        assert_eq!(bars.height, s.height() as usize + 5);
        // The linear part starts at column 3 of the 2D part's grid: its guard
        // reaches 5 rows down, the first digit's bars do not.
        let last = bars.height - 1;
        assert!(bars.get(3, last) && !bars.get(7, last));
        assert!(a.text.len() >= 13);
        let first = a.text.iter().map(|r| r.x).fold(f32::MAX, f32::min);
        assert!((first - (3.0 - 5.0 - 5.0)).abs() < 1e-3, "{first}");
    }

    #[test]
    fn text_stays_inside_the_margins() {
        for (format, data) in [
            (Format::Ean13, "400638133393"),
            (Format::Upca, "03600029145"),
            (Format::Code128, "a long line of text, longer than usual"),
            (Format::Pharmacode, "1234"),
            (Format::Postnet, "55555"),
        ] {
            let s = plain(format, data);
            let a = art(&s, &drawn(true, None));
            assert!(!a.text.is_empty(), "{format}");
            for r in &a.text {
                assert!(r.x >= -f32::from(a.margin.left), "{format}");
                assert!(r.right() <= a.size.0 + f32::from(a.margin.right));
                assert!(r.bottom() <= a.size.1 + f32::from(a.margin.bottom));
            }
        }
    }

    #[test]
    fn nothing_changes_for_matrix_codes_and_guards_are_the_default() {
        let ean = plain(Format::Ean13, "400638133393");
        let gray = |s: &Symbol, o: &RenderOptions| render::gray(s, o).expect("renders");
        assert_eq!(
            gray(&ean, &RenderOptions::default()),
            gray(&ean, &drawn(false, Some(true)))
        );
        assert!(
            gray(&ean, &RenderOptions::default()).height
                > gray(&ean, &drawn(false, Some(false))).height
        );
        let qr = plain(Format::QrCode, "x");
        assert_eq!(
            gray(&qr, &RenderOptions::default()),
            gray(&qr, &drawn(true, Some(true)))
        );
    }

    #[test]
    fn png_and_svg_have_the_same_size() {
        let s = plain(Format::Ean13, "400638133393");
        let o = drawn(true, None);
        let image = render::gray(&s, &o).expect("renders");
        let svg = svg::to_svg(&s, &o).expect("renders");
        assert!(svg.contains(&format!("width=\"{}\"", image.width)), "{svg}");
        assert!(
            svg.contains(&format!("height=\"{}\"", image.height)),
            "{svg}"
        );
        assert!(
            svg.len()
                > svg::to_svg(&s, &RenderOptions::default())
                    .expect("renders")
                    .len()
        );
    }
}
