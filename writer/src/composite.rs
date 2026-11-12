//! GS1 Composite symbols: a CC-A, CC-B or CC-C 2D component stacked on a
//! linear component (EAN-13, UPC-A, EAN-8, UPC-E, `DataBar`, `DataBar`
//! Limited, `DataBar` Expanded, stacked variants, or GS1-128), as in
//! ISO/IEC 24723.
//!
//! The output is a [`SymbolKind::Matrix`] holding the rows of Zint's
//! `--dump` grid at Zint's default heights: each 2D row 2 modules tall
//! (CC-C: 3), separator rows 1, and the linear bars as tall as the linear
//! symbol's default (EAN/UPC and GS1-128 50, `DataBar` 33, Limited 10,
//! Expanded 34, stacked rows 5 and 7).
//!
//! # Text
//!
//! The symbol text is the human-readable text of the linear component only
//! (the GTIN digits, the `DataBar` `01...` text, the element string of
//! `DataBar` Expanded and GS1-128). zxing-cpp has no joined composite
//! text either: its `DataBar` readers drop the linkage flag and return only the
//! linear GTIN (`ODDataBarReader.cpp`, `ODDataBarLimitedReader.cpp`), and its
//! PDF417 decoder recognises the 920 composite marker and ignores it
//! (`PDFDecoder.cpp`). Zint's own convention is `linear|2D` with a pipe; the
//! 2D element string is available in [`Options::composite`].
//!
//! The encodation is a port of Zint 2.16 (`composite.c`, `general_field.c`),
//! bit-exact, including its quirks.

use crate::pdf417::{MICRO_ECC, MICRO_ROWS, micro_columns, tables};
use crate::symbol::Linear;
use crate::{BitMatrix, Encoded, Error, Format, Options, Result, SymbolKind};
use crate::{code128, databar, ean, gf, gs1};

// ---------------------------------------------------------------------------
// Module grid

/// Auto-growing module grid: reads outside it are light, writes extend the row.
#[derive(Default)]
struct Grid(Vec<Vec<bool>>);

impl Grid {
    fn put(&mut self, r: usize, c: usize, v: bool) {
        if self.0.len() <= r {
            self.0.resize(r + 1, Vec::new());
        }
        let row = &mut self.0[r];
        if row.len() <= c {
            row.resize(c + 1, false);
        }
        row[c] = v;
    }

    fn set(&mut self, r: usize, c: usize) {
        self.put(r, c, true);
    }

    fn unset(&mut self, r: usize, c: usize) {
        self.put(r, c, false);
    }

    fn is_set(&self, r: usize, c: usize) -> bool {
        self.0.get(r).and_then(|row| row.get(c)).copied() == Some(true)
    }

    fn put_row(&mut self, r: usize, bits: &[bool]) {
        for (c, &b) in bits.iter().enumerate() {
            self.put(r, c, b);
        }
    }

    /// Alternate dark/light runs of `widths` from `writer` on `row`, starting
    /// dark when `latch`; returns the end column.
    fn expand(
        &mut self,
        row: usize,
        mut writer: usize,
        mut latch: bool,
        widths: &[usize],
    ) -> usize {
        for &w in widths {
            for _ in 0..w {
                self.put(row, writer, latch);
                writer += 1;
            }
            latch = !latch;
        }
        writer
    }
}

fn row_of(g: &Grid, r: usize) -> Vec<bool> {
    g.0.get(r).cloned().unwrap_or_default()
}

// ---------------------------------------------------------------------------
// 2D data encodation (ISO/IEC 24723 section 5)

#[derive(Debug)]
enum Fail {
    TooLong,
    Invalid,
}

type R<T> = std::result::Result<T, Fail>;

fn push(bits: &mut Vec<bool>, value: usize, n: usize) {
    bits.extend((0..n).rev().map(|i| (value >> i) & 1 == 1));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Gm {
    Numeric,
    Alnum,
    Iso,
}

const ALNUM_PUNCS: &[u8] = b"*,-./";
const ISO_PUNCS: &[u8] = b"!\"%&'()*+,-./:;<=>?_ ";

fn gf_type(c: u8) -> Option<Gm> {
    if c == gs1::FNC1 || c.is_ascii_digit() {
        Some(Gm::Numeric)
    } else if c.is_ascii_uppercase() || ALNUM_PUNCS.contains(&c) {
        Some(Gm::Alnum)
    } else if c.is_ascii_lowercase() || ISO_PUNCS.contains(&c) {
        Some(Gm::Iso)
    } else {
        None
    }
}

fn gf_next(g: &[u8], i: usize, num: usize, t: Gm, t2: Option<Gm>) -> bool {
    if i + num > g.len() {
        return false;
    }
    g[i..i + num].iter().all(|&c| {
        let ty = gf_type(c);
        ty == Some(t) || (t2.is_some() && ty == t2)
    })
}

fn gf_next_terminate(g: &[u8], i: usize, max_num: usize, num: usize, t: Gm) -> bool {
    if i + max_num < g.len() {
        return false;
    }
    let rest = &g[i..];
    rest.iter().all(|&c| gf_type(c) == Some(t)) && rest.len() >= num
}

fn gf_next_none(g: &[u8], i: usize, num: usize, t: Gm) -> bool {
    let end = (i + num).min(g.len());
    !g[i..end].iter().any(|&c| gf_type(c) == Some(t)) && (end - i == num || end == g.len())
}

/// Zint's `zint_general_field_encode`; returns the odd last digit, if any.
fn general_field_encode(g: &[u8], mode: &mut Gm, bits: &mut Vec<bool>) -> R<Option<u8>> {
    let mut last_digit = None;
    let mut i = 0;
    while i < g.len() {
        let ty = gf_type(g[i]).ok_or(Fail::Invalid)?;
        let c = g[i];
        match *mode {
            Gm::Numeric => {
                if i + 1 < g.len() {
                    if ty != Gm::Numeric || gf_type(g[i + 1]) != Some(Gm::Numeric) {
                        push(bits, 0, 4);
                        *mode = Gm::Alnum;
                    } else {
                        let d = |x: u8| {
                            if x == gs1::FNC1 {
                                10
                            } else {
                                usize::from(x - b'0')
                            }
                        };
                        push(bits, 11 * d(c) + d(g[i + 1]) + 8, 7);
                        i += 2;
                    }
                } else if ty == Gm::Numeric {
                    last_digit = Some(c);
                    i += 1;
                } else {
                    push(bits, 0, 4);
                    *mode = Gm::Alnum;
                }
            }
            Gm::Alnum => {
                if c == gs1::FNC1 {
                    push(bits, 15, 5);
                    *mode = Gm::Numeric;
                    i += 1;
                } else if ty == Gm::Iso {
                    push(bits, 4, 5);
                    *mode = Gm::Iso;
                } else if gf_next(g, i, 6, Gm::Numeric, None)
                    || gf_next_terminate(g, i, 5, 4, Gm::Numeric)
                {
                    push(bits, 0, 3);
                    *mode = Gm::Numeric;
                } else if c.is_ascii_digit() {
                    push(bits, usize::from(c) - 43, 5);
                    i += 1;
                } else if c.is_ascii_uppercase() {
                    push(bits, usize::from(c) - 33, 6);
                    i += 1;
                } else {
                    let p = ALNUM_PUNCS.iter().position(|&x| x == c).unwrap_or(0);
                    push(bits, p + 58, 6);
                    i += 1;
                }
            }
            Gm::Iso => {
                if c == gs1::FNC1 {
                    push(bits, 15, 5);
                    *mode = Gm::Numeric;
                    i += 1;
                } else {
                    let none10 = gf_next_none(g, i, 10, Gm::Iso);
                    if none10 && gf_next(g, i, 4, Gm::Numeric, None) {
                        push(bits, 0, 3);
                        *mode = Gm::Numeric;
                    } else if none10 && gf_next(g, i, 5, Gm::Alnum, Some(Gm::Numeric)) {
                        push(bits, 4, 5);
                        *mode = Gm::Alnum;
                    } else if c.is_ascii_digit() {
                        push(bits, usize::from(c) - 43, 5);
                        i += 1;
                    } else if c.is_ascii_uppercase() {
                        push(bits, usize::from(c) - 1, 7);
                        i += 1;
                    } else if c.is_ascii_lowercase() {
                        push(bits, usize::from(c) - 7, 7);
                        i += 1;
                    } else {
                        let p = ISO_PUNCS.iter().position(|&x| x == c).unwrap_or(0);
                        push(bits, p + 232, 8);
                        i += 1;
                    }
                }
            }
        }
    }
    Ok(last_digit)
}

/// AI 11/17 date: `yy * 384 + (mm - 1) * 32 + dd`, if valid.
fn exp_date(src: &[u8], pos: usize) -> Option<usize> {
    if pos + 6 > src.len() {
        return None;
    }
    let two = |a: usize| {
        let (x, y) = (src[pos + a], src[pos + a + 1]);
        (x.is_ascii_digit() && y.is_ascii_digit())
            .then(|| usize::from(x - b'0') * 10 + usize::from(y - b'0'))
    };
    let (yy, mm, dd) = (two(0)?, two(2)?, two(4)?);
    ((1..=12).contains(&mm) && dd <= 31).then(|| yy * 384 + (mm - 1) * 32 + dd)
}

fn cc_a_target(bp: usize, width: usize) -> usize {
    const LENS: [&[usize]; 3] = [
        &[59, 78, 88, 108, 118, 138, 167],
        &[78, 98, 118, 138, 167],
        &[78, 108, 138, 167, 197],
    ];
    LENS[width - 2]
        .iter()
        .copied()
        .find(|&l| bp <= l)
        .unwrap_or(0)
}

fn cc_b_target(bp: usize, width: usize) -> usize {
    const LENS: [&[usize]; 3] = [
        &[56, 104, 160, 208, 256, 296, 336],
        &[32, 72, 112, 152, 208, 304, 416, 536, 648, 768],
        &[56, 96, 152, 208, 264, 352, 496, 672, 840, 1016, 1184],
    ];
    LENS[width - 2]
        .iter()
        .copied()
        .find(|&l| bp <= l)
        .unwrap_or(0)
}

/// CC-C size: updates the width and error correction level; 0 if too long.
fn cc_c_target(bp: usize, width: &mut usize, linear_width: usize, ecc: &mut usize) -> usize {
    let bytes = bp.div_ceil(8);
    let used = (bytes / 6) * 5 + bytes % 6;
    let level = match used {
        0..=40 => 2,
        41..=160 => 3,
        161..=320 | 834..=865 => 4,
        321..=833 => 5,
        _ => return 0,
    };
    *ecc = level;
    let ecc_cw = 1 << (level + 1);
    let used = used + ecc_cw + 3;
    *width = if linear_width == 68 {
        1
    } else {
        ((linear_width - 52) / 17).clamp(1, 30)
    };
    let mut rows = used.div_ceil(*width);
    while rows > 30 && *width < 30 {
        *width += 1;
        rows = used.div_ceil(*width);
    }
    if rows > 30 {
        return 0;
    }
    let rows = rows.max(3);
    let target = *width * rows - ecc_cw - 3;
    8 * (6 * (target / 5) + target % 5)
}

fn target_size(
    cc_mode: u8,
    bp: usize,
    width: &mut usize,
    ecc: &mut usize,
    linear_width: usize,
) -> usize {
    match cc_mode {
        1 => cc_a_target(bp, *width),
        2 => cc_b_target(bp, *width),
        _ => cc_c_target(bp, width, linear_width, ecc),
    }
}

/// Zint's `cc_binary_string`: the padded bit string of the 2D component.
// Literal port of Zint's `cc_binary_string`; splitting it would obscure the correspondence.
#[allow(clippy::too_many_lines)]
fn binary_string(
    src: &[u8],
    cc_mode: u8,
    width: &mut usize,
    ecc: &mut usize,
    linear_width: usize,
) -> R<Vec<bool>> {
    let at = |i: usize| src.get(i).copied().unwrap_or(0);
    let length = src.len();
    let mut bits: Vec<bool> = Vec::new();
    let (mut read_posn, mut ai_crop) = (0, 0);
    let mut ai_crop_posn = None;
    let (mut fnc1_latch, mut alpha_pad) = (false, false);
    let mut mode = Gm::Numeric;
    *ecc = 0;

    let mut method = 1;
    if length > 1 && at(0) == b'1' && matches!(at(1), b'0' | b'1' | b'7') {
        if at(1) == b'0' || exp_date(src, 2).is_some() {
            method = 2;
        }
    } else if length > 1 && at(0) == b'9' && at(1) == b'0' {
        method = 3;
    }

    if method == 1 {
        bits.push(false);
    } else if method == 2 {
        push(&mut bits, 2, 2);
        if at(1) == b'0' {
            push(&mut bits, 3, 2);
            read_posn = 2;
        } else {
            push(&mut bits, exp_date(src, 2).unwrap_or(0), 16);
            bits.push(at(1) != b'1');
            read_posn = 8;
            if read_posn + 1 < length && at(read_posn) == b'1' && at(read_posn + 1) == b'0' {
                read_posn += 2;
            } else if at(read_posn) != 0 {
                fnc1_latch = true;
            } else {
                push(&mut bits, 15, 9);
            }
        }
    } else {
        // AI 90 at the start.
        let mut ninety = Vec::new();
        if length > 2 {
            let mut i = 0;
            loop {
                ninety.push(src[i + 2]);
                i += 1;
                if !(i + 2 < length && src[i + 2] != gs1::FNC1) {
                    break;
                }
            }
        }
        let ninety_len = ninety.len();
        let (mut alpha, mut numeric, mut alphanum) = (0_i32, 0_i32, 0_i32);
        for &c in &ninety {
            if c.is_ascii_uppercase() {
                alpha += 1;
            } else if c.is_ascii_digit() {
                numeric += 1;
            } else {
                alphanum += 1;
            }
        }
        let mut alpha_posn = None;
        if ninety_len > 0 && ninety[0] != b'0' {
            for (i, &c) in ninety.iter().enumerate().take(4) {
                if c.is_ascii_uppercase() {
                    alpha_posn = Some(i);
                    break;
                }
                if !c.is_ascii_digit() {
                    break;
                }
            }
        }
        if let Some(ap) = alpha_posn {
            push(&mut bits, 3, 2);
            numeric -= i32::try_from(ap).unwrap_or(0);
            alpha -= 1;
            let ai90_mode;
            if alphanum == 0 && alpha > numeric {
                push(&mut bits, 3, 2);
                ai90_mode = 2;
            } else if alphanum == 0 && alpha == 0 {
                push(&mut bits, 2, 2);
                ai90_mode = 3;
            } else {
                bits.push(false);
                ai90_mode = 1;
                mode = Gm::Alnum;
            }
            let _ = ai90_mode;
            let next_ai = 2 + ninety_len;
            if next_ai < length && at(next_ai) == gs1::FNC1 {
                if next_ai + 2 < length && at(next_ai + 1) == b'2' && at(next_ai + 2) == b'1' {
                    ai_crop = 1;
                } else if next_ai + 4 < length && &src[next_ai + 1..next_ai + 5] == b"8004" {
                    ai_crop = 3;
                }
            }
            match ai_crop {
                0 => bits.push(false),
                1 => {
                    push(&mut bits, 2, 2);
                    ai_crop_posn = Some(next_ai + 1);
                }
                _ => {
                    push(&mut bits, 3, 2);
                    ai_crop_posn = Some(next_ai + 1);
                }
            }
            let numeric_value = ninety[..ap]
                .iter()
                .fold(0_usize, |a, &c| a * 10 + usize::from(c - b'0'));
            let table3 = if numeric_value < 31 {
                b"BDHIJKLNPQRSTVWZ".iter().position(|&x| x == ninety[ap])
            } else {
                None
            };
            if let Some(t) = table3 {
                push(&mut bits, numeric_value, 5);
                push(&mut bits, t, 4);
            } else {
                push(&mut bits, 31, 5);
                push(&mut bits, numeric_value, 10);
                push(&mut bits, usize::from(ninety[ap]) - 65, 5);
            }
            read_posn = ap + 3;
            if ai90_mode == 2 {
                loop {
                    let c = at(read_posn);
                    if c.is_ascii_uppercase() {
                        push(&mut bits, usize::from(c) - 65, 5);
                    } else if c.is_ascii_digit() {
                        push(&mut bits, usize::from(c) + 4, 6);
                    } else if c == gs1::FNC1 {
                        push(&mut bits, 31, 5);
                    }
                    read_posn += 1;
                    let prev = at(read_posn - 1);
                    if prev == gs1::FNC1 || prev == 0 {
                        break;
                    }
                }
                alpha_pad = true;
            }
        } else {
            bits.push(false);
            read_posn = 0;
        }
    }

    let mut general: Vec<u8> = Vec::new();
    if fnc1_latch {
        general.push(gs1::FNC1);
    }
    let mut i = read_posn;
    while i < length {
        if Some(i) == ai_crop_posn {
            i += ai_crop;
        } else {
            general.push(src[i]);
        }
        i += 1;
    }

    let mut last_digit = None;
    if !general.is_empty() {
        alpha_pad = false;
        last_digit = general_field_encode(&general, &mut mode, &mut bits)?;
    }

    let mut target = target_size(cc_mode, bits.len(), width, ecc, linear_width);
    if target == 0 {
        return Err(Fail::TooLong);
    }
    if let Some(d) = last_digit {
        let d = usize::from(d - b'0');
        let remainder = target - bits.len();
        if (4..=6).contains(&remainder) {
            push(&mut bits, d + 1, 4);
            push(&mut bits, 0, remainder - 4);
        } else {
            push(&mut bits, 11 * d + 18, 7);
        }
    }
    target = target_size(cc_mode, bits.len(), width, ecc, linear_width);
    if target == 0 {
        return Err(Fail::TooLong);
    }
    if bits.len() < target {
        if alpha_pad {
            push(&mut bits, 31, 5);
        }
        if mode == Gm::Numeric {
            push(&mut bits, 0, 4);
        }
        while bits.len() < target {
            push(&mut bits, 4, 5);
        }
    }
    bits.truncate(target);
    Ok(bits)
}

// ---------------------------------------------------------------------------
// 2D symbol (PDF417 family) rows

/// Base-928 codewords of the bit string, 69 bits (7 words) at a time.
fn encode928(bits: &[bool]) -> Vec<u16> {
    let mut out = Vec::new();
    for chunk in bits.chunks(69) {
        let count = chunk.len() / 10 + 1;
        let mut v = chunk.iter().fold(0_u128, |a, &b| (a << 1) | u128::from(b));
        let mut words = vec![0_u16; count];
        for w in words.iter_mut().rev() {
            *w = u16::try_from(v % 928).unwrap_or(0);
            v /= 928;
        }
        out.extend(words);
    }
    out
}

fn push_bits(row: &mut Vec<bool>, value: u32, n: usize) {
    row.extend((0..n).rev().map(|i| (value >> i) & 1 == 1));
}

/// One CC-A or CC-B row: left RAP (not for CC-A of width 3), codewords with
/// the centre RAP in the middle, right RAP and the stop bar.
fn pdf_row(
    width: usize,
    cluster: usize,
    left: Option<usize>,
    centre: usize,
    right: usize,
    cws: &[u16],
) -> Vec<bool> {
    let cw = |k: usize| tables::CODES[cluster][usize::from(cws[k])];
    let mut row = Vec::with_capacity(120);
    if let Some(l) = left {
        push_bits(&mut row, u32::from(tables::SIDE[l - 1]), 10);
    }
    push_bits(&mut row, cw(0), 17);
    if width >= 2 {
        if width == 3 {
            push_bits(&mut row, u32::from(tables::CENTRE[centre - 1]), 10);
        }
        push_bits(&mut row, cw(1), 17);
        if width >= 3 {
            if width == 4 {
                push_bits(&mut row, u32::from(tables::CENTRE[centre - 1]), 10);
            }
            push_bits(&mut row, cw(2), 17);
            if width == 4 {
                push_bits(&mut row, cw(3), 17);
            }
        }
    }
    push_bits(&mut row, u32::from(tables::SIDE[right - 1]), 10);
    row.push(true);
    row
}

fn rap_next(r: usize) -> usize {
    if r == 52 { 1 } else { r + 1 }
}

#[allow(clippy::too_many_arguments)] // the three RAP start values and the cluster of a table row
fn pdf_rows(
    width: usize,
    rows: usize,
    cws: &[u16],
    left_for_width3: bool,
    start: (usize, usize, usize),
    start_cluster: usize,
) -> Vec<Vec<bool>> {
    let (mut l, mut c, mut r) = start;
    let mut cluster = start_cluster;
    let mut out = Vec::with_capacity(rows);
    for i in 0..rows {
        let left = (width != 3 || left_for_width3).then_some(l);
        out.push(pdf_row(
            width,
            cluster,
            left,
            c,
            r,
            &cws[i * width..(i + 1) * width],
        ));
        l = rap_next(l);
        c = rap_next(c);
        r = rap_next(r);
        cluster = (cluster + 1) % 3;
    }
    out
}

fn cc_a(bits: &[bool], width: usize) -> Vec<Vec<bool>> {
    const ROWS: [usize; 17] = [5, 6, 7, 8, 9, 10, 12, 4, 5, 6, 7, 8, 3, 4, 5, 6, 7];
    const K: [usize; 17] = [4, 4, 5, 5, 6, 6, 7, 4, 5, 6, 7, 7, 4, 5, 6, 7, 8];
    const LEFT: [usize; 17] = [
        39, 1, 32, 8, 14, 43, 20, 11, 1, 5, 15, 21, 40, 43, 46, 34, 29,
    ];
    const CENTRE: [usize; 17] = [0, 0, 0, 0, 0, 0, 0, 43, 33, 37, 47, 1, 20, 23, 26, 14, 9];
    const RIGHT: [usize; 17] = [
        19, 33, 12, 40, 46, 23, 52, 23, 13, 17, 27, 33, 52, 3, 6, 46, 41,
    ];
    const START: [usize; 17] = [6, 0, 3, 3, 3, 0, 3, 3, 0, 3, 6, 6, 0, 0, 0, 0, 3];
    let mut cws = encode928(bits);
    let variant = match (width, cws.len()) {
        (2, 8) => 1,
        (2, 9) => 2,
        (2, 11) => 3,
        (2, 12) => 4,
        (2, 14) => 5,
        (2, 17) => 6,
        (3, 8) => 7,
        (3, 10) => 8,
        (3, 12) => 9,
        (3, 14) => 10,
        (3, 17) => 11,
        (4, 8) => 12,
        (4, 11) => 13,
        (4, 14) => 14,
        (4, 17) => 15,
        (4, 20) => 16,
        _ => 0,
    };
    let check = gf::pdf417_ecc(&cws, K[variant]);
    cws.extend(check);
    pdf_rows(
        width,
        ROWS[variant],
        &cws,
        false,
        (LEFT[variant], CENTRE[variant], RIGHT[variant]),
        START[variant] / 3,
    )
}

/// Codewords of a byte-compacted CC-B/CC-C body, starting after the markers.
fn byte_process(out: &mut Vec<u16>, data: &[u8]) {
    if data.len() == 1 {
        out.push(901);
        out.push(u16::from(data[0]));
        return;
    }
    out.push(if data.len().is_multiple_of(6) {
        924
    } else {
        901
    });
    for chunk in data.chunks(6) {
        if chunk.len() == 6 {
            let mut total = chunk.iter().fold(0_u64, |a, &b| (a << 8) | u64::from(b));
            let mut five = [0_u16; 5];
            for w in five.iter_mut().rev() {
                *w = u16::try_from(total % 900).unwrap_or(0);
                total /= 900;
            }
            out.extend(five);
        } else {
            out.extend(chunk.iter().map(|&b| u16::from(b)));
        }
    }
}

fn bits_to_bytes(bits: &[bool]) -> Vec<u8> {
    bits.chunks(8)
        .map(|c| c.iter().fold(0_u8, |a, &b| (a << 1) | u8::from(b)))
        .collect()
}

fn cc_b(bits: &[bool], width: usize) -> Vec<Vec<bool>> {
    let bytes = bits_to_bytes(bits);
    let mut cws = vec![920_u16];
    byte_process(&mut cws, &bytes);
    let n = cws.len();
    let variant = match width {
        2 => match n {
            ..=8 => 7,
            9..=13 => 8,
            14..=19 => 9,
            20..=24 => 10,
            25..=29 => 11,
            30..=33 => 12,
            _ => 13,
        },
        3 => match n {
            ..=6 => 14,
            7..=10 => 15,
            11..=14 => 16,
            15..=18 => 17,
            19..=24 => 18,
            25..=34 => 19,
            35..=46 => 20,
            47..=58 => 21,
            59..=70 => 22,
            _ => 23,
        },
        _ => match n {
            ..=8 => 24,
            9..=12 => 25,
            13..=18 => 26,
            19..=24 => 27,
            25..=30 => 28,
            31..=39 => 29,
            40..=54 => 30,
            55..=72 => 31,
            73..=90 => 32,
            91..=108 => 33,
            _ => 34,
        },
    } - 1;
    let rows = usize::from(MICRO_ROWS[variant]);
    let k = usize::from(MICRO_ECC[variant]);
    let columns = micro_columns(variant);
    cws.resize(columns * rows - k, 900);
    let check = gf::pdf417_ecc(&cws, k);
    cws.extend(check);
    let rap = |offset: usize| usize::from(tables::RAP_START[variant + offset]);
    pdf_rows(
        width,
        rows,
        &cws,
        true,
        (rap(0), rap(34), rap(68)),
        rap(102) / 3,
    )
}

fn cc_c(bits: &[bool], width: usize, ecc: usize) -> Vec<Vec<bool>> {
    let bytes = bits_to_bytes(bits);
    let mut cws = vec![0_u16, 920];
    byte_process(&mut cws, &bytes);
    cws[0] = u16::try_from(cws.len()).unwrap_or(0);
    let check = gf::pdf417_ecc(&cws, 1 << (ecc + 1));
    cws.extend(check);
    let rows = cws.len() / width;
    let c1 = (rows - 1) / 3;
    let c2 = ecc * 3 + (rows - 1) % 3;
    let c3 = width - 1;
    (0..rows)
        .map(|i| {
            let k = (i / 3) * 30;
            let (left, right, cluster) = match i % 3 {
                0 => (k + c1, k + c3, 0),
                1 => (k + c2, k + c1, 1),
                _ => (k + c3, k + c2, 2),
            };
            let mut row = Vec::with_capacity(17 * (width + 3) + 1);
            push_bits(&mut row, 0x1_FEA8, 17);
            let code = |v: usize| tables::CODES[cluster][v];
            push_bits(&mut row, code(left), 17);
            for j in 0..width {
                push_bits(&mut row, code(usize::from(cws[i * width + j])), 17);
            }
            push_bits(&mut row, code(right), 17);
            push_bits(&mut row, 0x3_FA29, 18);
            row
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Linear components

struct Lin {
    grid: Grid,
    width: usize,
    text: String,
    /// Bar rows and their heights in modules (Zint's defaults); every other
    /// row is a one-module separator.
    bars: Vec<(usize, usize)>,
}

/// Finder separator adjustment for `DataBar` Omnidirectional and stacked.
fn finder_adjust(g: &mut Grid, sep: usize, m: usize, start: usize) {
    let mut latch = true;
    for i in start..start + 13 {
        if g.is_set(m, i) {
            g.unset(sep, i);
            latch = true;
        } else if latch {
            g.set(sep, i);
            latch = false;
        } else {
            g.unset(sep, i);
            latch = true;
        }
    }
}

fn omn_separator(
    g: &mut Grid,
    width: usize,
    sep: usize,
    d: isize,
    finder: usize,
    finder2: usize,
    bottom_value3: bool,
) {
    let m = sep.wrapping_add_signed(d);
    for i in 4..width - 4 {
        if !g.is_set(m, i) {
            g.set(sep, i);
        }
    }
    if bottom_value3 {
        for i in finder..finder + 13 {
            if i == finder + 10 {
                g.set(sep, i);
            } else {
                g.unset(sep, i);
            }
        }
    } else {
        if finder != 0 {
            finder_adjust(g, sep, m, finder);
        }
        if finder2 != 0 {
            finder_adjust(g, sep, m, finder2);
        }
    }
}

#[allow(clippy::too_many_arguments)] // mirrors the separator parameters of ISO/IEC 24724
fn exp_separator(
    g: &mut Grid,
    width: usize,
    cols: usize,
    sep: usize,
    d: isize,
    special: usize,
    left_to_right: bool,
    odd_last: bool,
    v2: Option<&mut bool>,
) {
    let m = sep.wrapping_add_signed(d);
    let mut v2_latch = v2.as_deref().copied().unwrap_or(false);
    let mut space_latch = false;
    for j in 4 + special..width - 4 {
        if g.is_set(m, j) {
            g.unset(sep, j);
        } else {
            g.set(sep, j);
        }
    }
    for j in 0..cols {
        let mut k = 49 * j + 19 + special;
        let range: Vec<usize> = if left_to_right {
            let (s, e) = if v2_latch { (2, 15) } else { (0, 13) };
            (s..e).collect()
        } else {
            if odd_last {
                k -= 17;
            }
            let (s, e) = if v2_latch { (14, 2) } else { (12, 0) };
            (e..=s).rev().collect()
        };
        for i in range {
            if g.is_set(m, i + k) {
                g.unset(sep, i + k);
                space_latch = false;
            } else {
                if space_latch {
                    g.unset(sep, i + k);
                } else {
                    g.set(sep, i + k);
                }
                space_latch = !space_latch;
            }
        }
        v2_latch = !v2_latch;
    }
    if let (Some(v), -1) = (v2, d) {
        *v = v2_latch;
    }
}

fn ean_linear(format: Format, data: &[u8]) -> Result<Lin> {
    let (kind, text) = ean::encode(format, data, &Options::default())?;
    let SymbolKind::Linear(l) = kind else {
        return Err(Error::InvalidData("unexpected EAN symbol".into()));
    };
    let m = l.modules();
    let (marks, width) = match m.len() {
        67 => ((1, 67), 69),
        95 => ((1, 95), 97),
        _ => ((1, 51), 53),
    };
    let mut g = Grid::default();
    for (r, (a, b)) in [(marks.0, marks.1), (0, marks.1 + 1), (marks.0, marks.1)]
        .into_iter()
        .enumerate()
    {
        g.set(r, a);
        g.set(r, b);
    }
    let mut row = vec![false];
    row.extend(m);
    g.put_row(3, &row);
    Ok(Lin {
        bars: vec![(3, 50)],
        grid: g,
        width,
        text,
    })
}

fn omni_linear(data: &[u8], mode: u8) -> Result<Lin> {
    let (modules, rf, text) = databar::omni_linked(data)?;
    let mut g = Grid::default();
    let width = if mode == 0 { 96 } else { 50 };
    match mode {
        0 => {
            g.put_row(1, &modules);
            omn_separator(&mut g, 96, 0, 1, 18, 63, false);
        }
        1 => {
            let mut top = modules[..48].to_vec();
            top.extend([true, false]);
            let mut bottom = vec![true, false];
            bottom.extend(&modules[48..]);
            g.put_row(1, &top);
            g.put_row(3, &bottom);
            let (t, b) = (row_of(&g, 1), row_of(&g, 3));
            for i in 1..46 {
                if t[i] == b[i] {
                    if !t[i] {
                        g.set(2, i);
                    }
                } else if !g.is_set(2, i - 1) {
                    g.set(2, i);
                }
            }
            g.unset(2, 1);
            g.unset(2, 2);
            g.unset(2, 3);
            omn_separator(&mut g, 50, 0, 1, 18, 0, false);
        }
        _ => {
            let mut top = modules[..48].to_vec();
            top.extend([true, false]);
            let mut bottom = vec![true, false];
            bottom.extend(&modules[48..]);
            g.put_row(1, &top);
            g.put_row(5, &bottom);
            for i in (5..46).step_by(2) {
                g.set(3, i);
            }
            omn_separator(&mut g, 50, 2, -1, 18, 0, false);
            omn_separator(&mut g, 50, 4, 1, 19, 0, rf == 3);
            omn_separator(&mut g, 50, 0, 1, 18, 0, false);
        }
    }
    Ok(Lin {
        bars: match mode {
            0 => vec![(1, 33)],
            1 => vec![(1, 5), (3, 7)],
            _ => vec![(1, 33), (5, 33)],
        },
        grid: g,
        width,
        text,
    })
}

fn limited_linear(data: &[u8]) -> Result<Lin> {
    let (widths, text) = databar::limited_linked(data)?;
    let mut row = vec![false];
    row.extend(Linear::new(widths, 1).modules());
    row.extend([false; 5]);
    let width = row.len();
    let mut g = Grid::default();
    g.put_row(1, &row);
    for i in 4..70 {
        if !g.is_set(1, i) {
            g.set(0, i);
        }
    }
    Ok(Lin {
        bars: vec![(1, 10)],
        grid: g,
        width,
        text,
    })
}

fn expanded_data(data: &[u8]) -> Result<(Vec<u8>, String)> {
    let mut d = if data.first().is_some_and(|&c| c == b'(' || c == b'[') {
        gs1::parse(data)?
    } else {
        data.to_vec()
    };
    while d.last() == Some(&gs1::FNC1) {
        d.pop();
    }
    if d.is_empty() {
        return Err(Error::InvalidData("DataBar Expanded needs data".into()));
    }
    let text = d.iter().map(|&c| char::from(c)).collect();
    Ok((d, text))
}

fn expanded_linear(data: &[u8]) -> Result<Lin> {
    let (d, text) = expanded_data(data)?;
    let (flat, _) = databar::expanded_linked(&d, 0)?;
    let mut widths = vec![1];
    widths.extend(&flat);
    widths.extend([1, 1]);
    let mut row = vec![false];
    row.extend(Linear::new(widths, 1).modules());
    let width = row.len();
    let mut g = Grid::default();
    g.put_row(1, &row);
    exp_separator(&mut g, width, 4, 0, 1, 0, true, false, None);
    Ok(Lin {
        bars: vec![(1, 34)],
        grid: g,
        width,
        text,
    })
}

// Literal port of the stacked layout loop in Zint's `dbar_expstk_cc`.
#[allow(clippy::too_many_lines)]
fn expanded_stacked_linear(data: &[u8], columns: u8) -> Result<Lin> {
    let c = usize::from(columns);
    if !(2..=20).contains(&c) || c % 2 != 0 {
        return Err(Error::InvalidOption(
            "DataBar Expanded Stacked columns are even, 2-20".into(),
        ));
    }
    let cols_per_row = (c / 2).max(2);
    let (d, text) = expanded_data(data)?;
    let (flat, codeblocks) = databar::expanded_linked(&d, cols_per_row)?;
    let pattern_width = flat.len() + 4;
    let mut elements = vec![0_usize; pattern_width];
    for (e, &f) in elements[2..].iter_mut().zip(&flat) {
        *e = usize::from(f);
    }
    let symbol_chars = (flat.len() - 5 * codeblocks) / 8;
    let data_chars = symbol_chars - 1;
    let stack_rows = codeblocks.div_ceil(cols_per_row);

    let mut g = Grid::default();
    let mut width = 0;
    let mut rows = 1;
    let mut current_block = 0;
    let mut v2_latch = false;
    for current_row in 1..=stack_rows {
        let mut elements_in_sub = 2;
        let mut sub = vec![0_usize; 21 * cols_per_row + 8];
        let num_columns = if current_row * cols_per_row > codeblocks {
            codeblocks - current_block
        } else {
            cols_per_row
        };
        sub[0] = 1;
        sub[1] = 1;
        let mut special = 0;
        if current_row == stack_rows
            && num_columns != cols_per_row
            && current_row % 2 == 0
            && cols_per_row % 2 == 0
            && num_columns % 2 == 1
        {
            special = 1;
            sub[0] = 2;
        }
        let left_to_right = cols_per_row % 2 == 1 || current_row % 2 == 1 || special == 1;
        let mut reader = 0;
        loop {
            let i = 2 + current_block * 21;
            for j in 0..21 {
                if i + j < pattern_width {
                    if left_to_right {
                        sub[j + reader * 21 + 2] = elements[i + j];
                    } else {
                        sub[(20 - j) + (num_columns - 1 - reader) * 21 + 2] = elements[i + j];
                    }
                }
                elements_in_sub += 1;
            }
            reader += 1;
            current_block += 1;
            if !(reader < cols_per_row && current_block < codeblocks) {
                break;
            }
        }
        sub[elements_in_sub] = 1;
        sub[elements_in_sub + 1] = 1;
        elements_in_sub += 2;
        let latch = !(current_row % 2 == 1 || special == 1);
        let writer = g.expand(rows, 0, latch, &sub[..elements_in_sub]);
        width = width.max(writer);
        if current_row != 1 {
            let odd_last = current_row == stack_rows && data_chars % 2 == 0;
            let mut j = 5;
            while j < 49 * cols_per_row {
                g.set(rows - 2, j);
                j += 2;
            }
            exp_separator(
                &mut g,
                writer,
                reader,
                rows - 1,
                1,
                special,
                left_to_right,
                odd_last,
                Some(&mut v2_latch),
            );
        }
        if current_row != stack_rows {
            exp_separator(
                &mut g,
                writer,
                reader,
                rows + 1,
                -1,
                0,
                left_to_right,
                false,
                Some(&mut v2_latch),
            );
        }
        rows += 4;
    }
    exp_separator(&mut g, width, 4, 0, 1, 0, true, false, None);
    Ok(Lin {
        bars: (1..rows).step_by(4).map(|r| (r, 34)).collect(),
        grid: g,
        width,
        text,
    })
}

fn gs1_128_linear(widths: &[u8], text: String) -> Lin {
    let row = Linear::new(widths.to_vec(), 1).modules();
    let width = row.len();
    let mut g = Grid::default();
    g.put_row(1, &row);
    for i in 0..width {
        if !g.is_set(1, i) {
            g.set(0, i);
        }
    }
    Lin {
        bars: vec![(1, 50)],
        grid: g,
        width,
        text,
    }
}

// ---------------------------------------------------------------------------
// Assembly

/// Encode `data` (the linear component) with the 2D component in
/// `options.composite`; see the module documentation.
// Option validation, 2D/linear dispatch and the merge, kept together as in `zint_composite`.
#[allow(clippy::too_many_lines)]
pub(crate) fn encode(format: Format, data: &[u8], options: &Options) -> Result<Encoded> {
    let component = options.composite.as_deref().unwrap_or("");
    let src = gs1::parse(component.as_bytes())?;
    if src.is_empty() {
        return Err(Error::InvalidData("the 2D component is empty".into()));
    }
    if src.len() > 2990 {
        return Err(Error::DataTooLong);
    }
    let is_128 = format == Format::Code128;
    if !matches!(
        format,
        Format::Ean13
            | Format::Upca
            | Format::Ean8
            | Format::Upce
            | Format::DataBar
            | Format::DataBarLimited
            | Format::DataBarExpanded
            | Format::Code128
    ) {
        return Err(Error::InvalidOption(
            "GS1 Composite needs EAN/UPC, DataBar or GS1-128 as the linear component".into(),
        ));
    }
    if options.add_on.is_some() {
        return Err(Error::InvalidOption(
            "GS1 Composite does not take an add-on".into(),
        ));
    }
    if is_128 && !options.gs1 {
        return Err(Error::InvalidOption(
            "GS1 Composite needs the gs1 option with Code 128".into(),
        ));
    }
    let wanted = match options.composite_type {
        None => 1,
        Some(m @ 1..=3) => m,
        Some(_) => {
            return Err(Error::InvalidOption(
                "composite type is 1 (CC-A), 2 (CC-B) or 3 (CC-C)".into(),
            ));
        }
    };
    if wanted == 3 && !is_128 {
        return Err(Error::InvalidOption(
            "CC-C needs a GS1-128 linear component".into(),
        ));
    }
    let linear_data = if is_128 {
        gs1::parse(data)?
    } else {
        Vec::new()
    };
    let linear_width = if is_128 {
        code128::gs1_composite_widths(&linear_data, 3)?
            .iter()
            .map(|&w| usize::from(w))
            .sum()
    } else {
        0
    };
    let mut width = match format {
        Format::Ean13
        | Format::Upca
        | Format::DataBar
        | Format::DataBarExpanded
        | Format::Code128 => 4,
        Format::Ean8 | Format::DataBarLimited => 3,
        _ => 2,
    };
    if format == Format::DataBar && options.mode.is_some_and(|m| m == 1 || m == 2) {
        width = 2;
    }
    if format == Format::DataBarExpanded && options.columns.is_some() {
        width = 4;
    }

    let mut mode = wanted;
    let mut ecc = 0;
    let mut bits = None;
    let map = |f: Fail| match f {
        Fail::TooLong => Error::DataTooLong,
        Fail::Invalid => Error::InvalidData("invalid character in the 2D component".into()),
    };
    if mode == 1 {
        match binary_string(&src, 1, &mut width, &mut ecc, linear_width) {
            Ok(b) => bits = Some(b),
            Err(Fail::TooLong) => mode = 2,
            Err(f) => return Err(map(f)),
        }
    }
    if mode == 2 {
        match binary_string(&src, 2, &mut width, &mut ecc, linear_width) {
            Ok(b) => bits = Some(b),
            Err(Fail::TooLong) if is_128 => mode = 3,
            Err(f) => return Err(map(f)),
        }
    }
    if mode == 3 {
        bits = Some(binary_string(&src, 3, &mut width, &mut ecc, linear_width).map_err(map)?);
    }
    let bits = bits.unwrap_or_default();
    let rows_2d = match mode {
        1 => cc_a(&bits, width),
        2 => cc_b(&bits, width),
        _ => cc_c(&bits, width, ecc),
    };
    let sym_width = rows_2d.last().map_or(0, Vec::len);

    let lin = match format {
        Format::Ean13 | Format::Upca | Format::Ean8 | Format::Upce => ean_linear(format, data)?,
        Format::DataBar => omni_linear(
            data,
            match options.mode {
                None | Some(0) => 0,
                Some(1) => 1,
                Some(2) => 2,
                Some(_) => {
                    return Err(Error::InvalidOption(
                        "DataBar mode is 1 (stacked) or 2 (stacked omnidirectional)".into(),
                    ));
                }
            },
        )?,
        Format::DataBarLimited => limited_linear(data)?,
        Format::DataBarExpanded => match options.columns {
            None => expanded_linear(data)?,
            Some(c) => expanded_stacked_linear(data, c)?,
        },
        _ => {
            let widths = code128::gs1_composite_widths(&linear_data, mode)?;
            gs1_128_linear(&widths, String::from_utf8_lossy(data).into_owned())
        }
    };

    let (top, bottom) = shifts(format, options, mode, &lin, linear_width, sym_width);
    let mut g = Grid::default();
    for (i, row) in rows_2d.iter().enumerate() {
        let mut shifted = vec![false; top];
        shifted.extend(row);
        g.put_row(i, &shifted);
    }
    let n2 = rows_2d.len();
    let n_lin = lin.grid.0.len();
    for i in 0..n_lin {
        let row = row_of(&lin.grid, i);
        let mut shifted = vec![false; bottom];
        shifted.extend(row.iter().take(lin.width + 1));
        g.put_row(n2 + i, &shifted);
    }
    let (s, l) = (sym_width + top, lin.width + bottom);
    // Zint's quirk: with equal widths the 2D width without its shift counts.
    let final_width = match l.cmp(&s) {
        std::cmp::Ordering::Greater => l,
        std::cmp::Ordering::Less => s,
        std::cmp::Ordering::Equal => sym_width,
    };
    // Row heights as Zint draws them: 2D rows 2 modules (CC-C 3), separators
    // 1, bar rows the linear symbol's default height.
    let cc_height = if mode == 3 { 3 } else { 2 };
    let repeat = |y: usize| {
        if y < n2 {
            cc_height
        } else {
            lin.bars
                .iter()
                .find(|&&(r, _)| r == y - n2)
                .map_or(1, |&(_, h)| h)
        }
    };
    let height = (0..n2 + n_lin).map(repeat).sum();
    let mut matrix = BitMatrix::new(final_width, height);
    let mut top = 0;
    for (y, row) in g.0.iter().enumerate().take(n2 + n_lin) {
        for dy in 0..repeat(y) {
            for (x, &b) in row.iter().enumerate().take(final_width) {
                matrix.set(x, top + dy, b);
            }
        }
        top += repeat(y);
    }
    Ok((SymbolKind::Matrix(matrix), lin.text))
}

/// Horizontal alignment of the 2D (top) and linear (bottom) components.
fn shifts(
    format: Format,
    options: &Options,
    mode: u8,
    lin: &Lin,
    linear_width: usize,
    sym_width: usize,
) -> (usize, usize) {
    match format {
        Format::Ean8 => (0, if mode == 1 { 3 } else { 13 }),
        Format::Ean13 | Format::Upca | Format::Upce => (0, 2),
        Format::DataBar => match options.mode {
            Some(1 | 2) => (1, 0),
            _ => (0, 4),
        },
        Format::DataBarLimited => {
            if mode == 1 {
                (1, 0)
            } else {
                (0, 9)
            }
        }
        Format::DataBarExpanded => {
            let mut k = 1;
            while !lin.grid.is_set(1, k - 1) && lin.grid.is_set(1, k) {
                k += 1;
            }
            (k, 0)
        }
        _ => {
            if mode == 3 {
                return (0, 7);
            }
            // Signed like Zint: fewer than 9 symbol characters give a
            // negative (or zero) position.
            let signed = |v: usize| isize::try_from(v).expect("symbol width fits isize");
            let num_symbols = signed((linear_width - 2) / 11);
            let position = (num_symbols - 9) / 2;
            let mut calc = signed(lin.width) - (position * 11 + 1 + signed(sym_width));
            if position != 0 {
                calc -= 2;
            }
            if calc >= 0 {
                (calc.unsigned_abs(), 0)
            } else {
                (0, calc.unsigned_abs())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Error, Format, Options, encode};

    fn gs1_128(data: &[u8], composite: &str) -> crate::Result<crate::Symbol> {
        let options = Options {
            gs1: true,
            composite: Some(composite.into()),
            ..Options::default()
        };
        encode(Format::Code128, data, &options)
    }

    #[test]
    fn short_gs1_128_linear_part() {
        // Fewer than 9 symbol characters: Zint's alignment position is negative.
        for data in [&b"(10)A"[..], b"10A", b"(10)ABC"] {
            assert!(gs1_128(data, "(21)1").is_ok());
        }
        assert!(matches!(gs1_128(b"", "(21)1"), Err(Error::InvalidData(_))));
    }

    #[test]
    fn date_with_month_zero() {
        let options = Options {
            composite: Some("(17)230001".into()),
            ..Options::default()
        };
        assert!(encode(Format::Ean13, b"501234567890", &options).is_ok());
    }

    #[test]
    fn long_gs1_128_is_too_long() {
        let data = format!("(21){}", "a".repeat(100_000));
        assert!(matches!(
            gs1_128(data.as_bytes(), "(21)1"),
            Err(Error::DataTooLong)
        ));
    }
}
