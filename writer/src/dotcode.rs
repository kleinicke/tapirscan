//! `DotCode` (AIM ISS `DotCode` Rev. 4.0 draft 0.15) encoder: all code sets and
//! shift/latch rules of Annex F, macros, ECI, GS1, structured append, reader
//! initialisation, automatic and fixed widths, and the eight mask/corner
//! variants with the Annex A scoring.
//!
//! A port of Zint's `backend/dotcode.c` (BSD-3-Clause, Copyright (C) 2017-2025
//! Robin Stuart), which the symbols are checked against module by module.
//! The dot patterns and Reed-Solomon generator coefficients are the
//! standard's constants as published there.

// Grids are at most 200 x 200 and codeword values fit a byte, so the integer
// casts below (mirroring Zint's `int` arithmetic) never truncate or wrap.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use crate::{BitMatrix, Encoded, Error, Options, Result, SymbolKind, gs1};

const GF: usize = 113;
const SCORE_UNLIT_EDGE: i32 = -99999;

/// Symbol character dot patterns (Annex C).
#[rustfmt::skip]
const DOT_PATTERNS: [u16; 113] = [
    0x155, 0x0ab, 0x0ad, 0x0b5, 0x0d5, 0x156, 0x15a, 0x16a, 0x1aa, 0x0ae,
    0x0b6, 0x0ba, 0x0d6, 0x0da, 0x0ea, 0x12b, 0x12d, 0x135, 0x14b, 0x14d,
    0x153, 0x159, 0x165, 0x169, 0x195, 0x1a5, 0x1a9, 0x057, 0x05b, 0x05d,
    0x06b, 0x06d, 0x075, 0x097, 0x09b, 0x09d, 0x0a7, 0x0b3, 0x0b9, 0x0cb,
    0x0cd, 0x0d3, 0x0d9, 0x0e5, 0x0e9, 0x12e, 0x136, 0x13a, 0x14e, 0x15c,
    0x166, 0x16c, 0x172, 0x174, 0x196, 0x19a, 0x1a6, 0x1ac, 0x1b2, 0x1b4,
    0x1ca, 0x1d2, 0x1d4, 0x05e, 0x06e, 0x076, 0x07a, 0x09e, 0x0bc, 0x0ce,
    0x0dc, 0x0e6, 0x0ec, 0x0f2, 0x0f4, 0x117, 0x11b, 0x11d, 0x127, 0x133,
    0x139, 0x147, 0x163, 0x171, 0x18b, 0x18d, 0x193, 0x199, 0x1a3, 0x1b1,
    0x1c5, 0x1c9, 0x1d1, 0x02f, 0x037, 0x03b, 0x03d, 0x04f, 0x067, 0x073,
    0x079, 0x08f, 0x0c7, 0x0e3, 0x0f1, 0x11e, 0x13c, 0x178, 0x18e, 0x19c,
    0x1b8, 0x1c6, 0x1cc,
];

/// Generator polynomial coefficients for degrees 3 to 39, concatenated.
#[rustfmt::skip]
const COEFS: [u8; 814] = [
    1, 74, 12, 62, 1, 106, 7, 107, 63, 1, 89, 13, 101, 52, 59, 1,
    38, 107, 3, 99, 6, 42, 1, 111, 56, 17, 92, 1, 28, 15, 1, 104,
    70, 77, 86, 35, 21, 45, 8, 1, 83, 33, 76, 51, 37, 77, 56, 80,
    58, 1, 20, 2, 31, 9, 101, 6, 64, 55, 103, 75, 1, 57, 64, 105,
    26, 95, 14, 60, 50, 104, 44, 63, 1, 55, 63, 90, 42, 43, 50, 32,
    43, 4, 62, 88, 100, 1, 49, 72, 51, 67, 17, 18, 71, 77, 85, 38,
    55, 24, 78, 1, 31, 94, 111, 53, 54, 51, 86, 42, 55, 90, 49, 51,
    98, 65, 1, 90, 2, 7, 48, 17, 73, 44, 31, 47, 58, 48, 4, 56,
    84, 106, 1, 41, 112, 22, 44, 38, 31, 83, 22, 110, 15, 31, 25, 86,
    52, 58, 4, 1, 7, 74, 56, 87, 11, 95, 46, 25, 40, 4, 86, 101,
    27, 66, 98, 66, 90, 1, 18, 38, 79, 25, 64, 103, 74, 79, 89, 105,
    17, 30, 8, 24, 33, 14, 25, 86, 1, 51, 67, 90, 33, 98, 68, 83,
    35, 97, 104, 92, 26, 94, 62, 34, 86, 35, 7, 13, 1, 37, 31, 56,
    16, 88, 52, 35, 3, 59, 102, 105, 94, 69, 102, 70, 62, 74, 82, 28,
    44, 1, 108, 59, 110, 37, 94, 85, 111, 2, 46, 110, 2, 91, 76, 29,
    80, 60, 69, 25, 87, 111, 73, 1, 95, 11, 21, 76, 65, 106, 23, 28,
    20, 77, 41, 65, 23, 58, 42, 37, 80, 32, 101, 110, 99, 68, 1, 56,
    35, 44, 48, 39, 57, 70, 35, 58, 88, 89, 48, 87, 65, 40, 94, 106,
    76, 96, 13, 103, 49, 60, 1, 52, 37, 17, 98, 73, 14, 68, 94, 31,
    82, 76, 31, 8, 56, 6, 47, 69, 104, 18, 81, 51, 89, 90, 99, 1,
    40, 91, 25, 7, 27, 42, 13, 69, 33, 49, 109, 23, 88, 73, 12, 88,
    70, 67, 13, 91, 96, 42, 39, 36, 55, 1, 4, 7, 26, 11, 1, 87,
    83, 53, 35, 104, 40, 54, 51, 69, 96, 108, 66, 33, 87, 75, 97, 89,
    109, 101, 2, 54, 1, 9, 27, 61, 28, 56, 92, 66, 16, 74, 53, 108,
    28, 95, 98, 102, 23, 41, 24, 26, 58, 20, 9, 102, 81, 55, 64, 44,
    1, 24, 49, 14, 39, 24, 28, 90, 102, 88, 33, 112, 66, 63, 54, 103,
    84, 47, 74, 47, 109, 99, 83, 11, 29, 27, 98, 100, 95, 1, 69, 112,
    72, 104, 84, 91, 107, 84, 45, 38, 15, 21, 95, 64, 47, 86, 98, 42,
    100, 77, 32, 18, 17, 72, 89, 70, 103, 75, 94, 1, 91, 48, 50, 106,
    112, 18, 75, 65, 85, 11, 60, 12, 105, 7, 99, 103, 69, 51, 7, 17,
    31, 44, 74, 107, 91, 107, 61, 81, 49, 34, 1, 44, 65, 54, 16, 102,
    65, 20, 43, 81, 84, 108, 17, 106, 44, 109, 83, 87, 85, 96, 27, 23,
    56, 40, 19, 34, 11, 4, 39, 84, 104, 97, 1, 16, 76, 42, 86, 106,
    34, 8, 48, 7, 76, 16, 44, 82, 14, 7, 82, 23, 22, 89, 51, 58,
    90, 54, 29, 67, 76, 35, 40, 9, 12, 10, 109, 1, 45, 88, 99, 61,
    1, 57, 90, 54, 43, 53, 73, 56, 2, 19, 74, 59, 28, 11, 49, 33,
    68, 77, 65, 13, 4, 98, 92, 38, 39, 47, 19, 60, 110, 1, 19, 48,
    71, 86, 110, 31, 77, 87, 108, 65, 51, 79, 15, 80, 32, 56, 76, 74,
    102, 2, 1, 4, 97, 18, 5, 107, 30, 19, 68, 50, 40, 18, 19, 78,
    1, 54, 35, 56, 85, 69, 39, 32, 70, 102, 3, 66, 56, 68, 40, 7,
    46, 2, 22, 93, 69, 71, 39, 11, 23, 70, 56, 46, 52, 55, 57, 95,
    62, 84, 65, 18, 1, 46, 55, 2, 89, 67, 52, 59, 40, 107, 91, 42,
    93, 72, 61, 26, 103, 86, 6, 30, 3, 84, 36, 38, 48, 112, 61, 50,
    23, 91, 69, 91, 93, 40, 71, 63, 82, 1, 22, 81, 38, 41, 78, 26,
    54, 93, 51, 9, 5, 102, 100, 28, 31, 44, 100, 89, 112, 74, 12, 54,
    78, 40, 90, 85, 55, 66, 104, 32, 17, 56, 68, 15, 54, 39, 66, 1,
    63, 79, 82, 17, 64, 60, 103, 47, 22, 66, 35, 81, 101, 60, 49, 72,
    96, 8, 32, 33, 108, 94, 32, 74, 35, 46, 37, 61, 98, 2, 86, 75,
    104, 91, 104, 106, 83, 107, 1, 73, 31, 81, 46, 8, 22, 25, 60, 40,
    60, 17, 92, 7, 53, 84, 110, 25, 64, 112, 14, 99, 44, 68, 55, 97,
    57, 45, 92, 30, 78, 106, 31, 63, 1, 110, 16, 13, 33, 53,
];

/// Offsets of each degree's coefficients in `COEFS`.
#[rustfmt::skip]
const CINDS: [usize; 37] = [
    0, 4, 9, 15, 22, 30, 39, 49, 60, 72, 85, 99,
    114, 130, 147, 165, 184, 204, 225, 247, 270, 294, 319, 345,
    372, 400, 429, 459, 490, 522, 555, 589, 624, 660, 697, 735,
    774,
];

/// Is `(x, y)` inside the grid and a set dot?
fn dot(grid: &[u8], height: usize, width: usize, x: isize, y: isize) -> bool {
    match (usize::try_from(x), usize::try_from(y)) {
        (Ok(x), Ok(y)) if x < width && y < height => grid[y * width + x] == b'1',
        _ => false,
    }
}

fn col_clear(grid: &[u8], height: usize, width: usize, x: usize) -> bool {
    (x & 1..height)
        .step_by(2)
        .all(|y| !dot(grid, height, width, x as isize, y as isize))
}

fn row_clear(grid: &[u8], height: usize, width: usize, y: usize) -> bool {
    (y & 1..width)
        .step_by(2)
        .all(|x| !dot(grid, height, width, x as isize, y as isize))
}

/// Penalty for runs of empty interior rows or columns: the sum of `len ^ run`.
fn gap_penalty(count: usize, len: usize, clear: impl Fn(usize) -> bool) -> i32 {
    let len = len as i32;
    let mut penalty = 0i32;
    let mut local = 0i32;
    for i in 1..count.saturating_sub(1) {
        if clear(i) {
            local = if local == 0 {
                len
            } else {
                local.wrapping_mul(len)
            };
        } else if local != 0 {
            penalty = penalty.wrapping_add(local);
            local = 0;
        }
    }
    penalty.wrapping_add(local)
}

/// Extent score of one edge: `(count + last - first) * factor`, or `None`
/// when the edge has no dot.
fn edge_score(
    positions: impl Iterator<Item = usize>,
    is_set: impl Fn(usize) -> bool,
    factor: i32,
) -> Option<i32> {
    let mut sum = 0i32;
    let mut first = None;
    let mut last = 0usize;
    for p in positions {
        if is_set(p) {
            first.get_or_insert(p);
            last = p;
            sum += 1;
        }
    }
    let first = first?;
    Some((sum + (last - first) as i32) * factor)
}

/// Annex A `ScoreArray()`: larger is better.
fn score(grid: &[u8], height: usize, width: usize) -> i32 {
    let at = |x: isize, y: isize| dot(grid, height, width, x, y);
    let penalty = gap_penalty(height, width, |y| row_clear(grid, height, width, y)).wrapping_add(
        gap_penalty(width, height, |x| col_clear(grid, height, width, x)),
    );
    let h = height as i32;
    let w = width as i32;
    let edges = [
        edge_score((0..width).step_by(2), |x| at(x as isize, 0), h),
        edge_score(
            (width & 1..width).step_by(2),
            |x| at(x as isize, height as isize - 1),
            h,
        ),
        edge_score((0..height).step_by(2), |y| at(0, y as isize), w),
        edge_score(
            (height & 1..height).step_by(2),
            |y| at(width as isize - 1, y as isize),
            w,
        ),
    ];
    let mut worst = i32::MAX;
    for e in edges {
        match e {
            Some(v) => worst = worst.min(v),
            None => return SCORE_UNLIT_EDGE,
        }
    }
    // Unprinted crosses plus isolated dots.
    let mut sum = 0i32;
    for y in 0..height as isize {
        let mut x = y & 1;
        while x < width as isize {
            if !at(x - 1, y - 1)
                && !at(x + 1, y - 1)
                && !at(x - 1, y + 1)
                && !at(x + 1, y + 1)
                && (!at(x, y) || (!at(x - 2, y) && !at(x, y - 2) && !at(x + 2, y) && !at(x, y + 2)))
            {
                sum += 1;
            }
            x += 2;
        }
    }
    worst - sum * sum - penalty
}

/// Append `nc` Reed-Solomon check words over GF(113) to the `nd` data words
/// at the start of `wd` (length `nd + nc`), interleaving blocks as needed.
fn rs_encode(nd: usize, nc: usize, wd: &mut [u8]) {
    let nw = nd + nc;
    let step = nw.div_ceil(GF - 1);
    for start in 0..step {
        let block_data = (nd - start).div_ceil(step);
        let block_words = (nw - start).div_ceil(step);
        let block_checks = block_words - block_data;
        let c = &COEFS[CINDS[block_checks - 3]..];
        let base = start + block_data * step;
        let mut e = vec![0usize; block_checks];
        for i in 0..block_data {
            let k = (usize::from(wd[start + i * step]) + e[0]) % GF;
            for j in 0..block_checks - 1 {
                e[j] = (GF - (usize::from(c[j + 1]) * k) % GF + e[j + 1]) % GF;
            }
            e[block_checks - 1] = (GF - (usize::from(c[block_checks]) * k) % GF) % GF;
        }
        for (i, &v) in e.iter().enumerate() {
            wd[base + i * step] = if v == 0 { 0 } else { (GF - v) as u8 };
        }
    }
}

/// The source with the Annex F look-ahead predicates.
struct Source<'a> {
    s: &'a [u8],
    gs1: bool,
    /// Where the implied trailer of a format macro starts, else the length.
    end: usize,
}

impl Source<'_> {
    fn at(&self, i: usize) -> u8 {
        self.s.get(i).copied().unwrap_or(0)
    }

    fn two_digits(&self, i: usize) -> bool {
        i + 1 < self.s.len() && self.s[i].is_ascii_digit() && self.s[i + 1].is_ascii_digit()
    }

    fn count_digits(&self, i: usize, max: usize) -> usize {
        let end = (i + max).min(self.s.len());
        (i..end).take_while(|&k| self.s[k].is_ascii_digit()).count()
    }

    fn datum_a(&self, i: usize) -> bool {
        i < self.s.len() && self.s[i] <= 95
    }

    /// 1 if directly encodable in set B, 2 for CR LF, else 0.
    fn datum_b(&self, i: usize) -> usize {
        if i < self.s.len() {
            let c = self.s[i];
            if (32..=127).contains(&c) || matches!(c, 9 | 28..=30) {
                return 1;
            }
            if i + 1 < self.s.len() && c == 13 && self.s[i + 1] == 10 {
                return 2;
            }
        }
        0
    }

    /// `17xxxxxx10` ahead (Annex F.II.B).
    fn seventeen_ten(&self, i: usize) -> bool {
        i + 9 < self.s.len()
            && self.s[i] == b'1'
            && self.s[i + 1] == b'7'
            && self.s[i + 8] == b'1'
            && self.s[i + 9] == b'0'
            && self.count_digits(i + 2, 6) >= 6
    }

    fn ahead_c(&self, i: usize) -> usize {
        let mut count = 0;
        let mut k = i;
        while k < self.s.len() && self.two_digits(k) {
            count += 1;
            k += 2;
        }
        count
    }

    fn try_c(&self, i: usize) -> usize {
        if i < self.s.len() && self.s[i].is_ascii_digit() {
            let n = self.ahead_c(i);
            if n > self.ahead_c(i + 1) {
                return n;
            }
        }
        0
    }

    fn ahead_a(&self, i: usize) -> usize {
        let mut count = 0;
        let mut k = i;
        while k < self.s.len() && self.datum_a(k) && self.try_c(k) < 2 {
            count += 1;
            k += 1;
        }
        count
    }

    /// Characters reachable in set B and the codewords they need.
    fn ahead_b(&self, i: usize) -> (usize, usize) {
        let mut count = 0;
        let mut k = i;
        while k < self.s.len() {
            let incr = self.datum_b(k);
            if incr == 0 || self.try_c(k) >= 2 {
                break;
            }
            count += 1;
            k += incr;
        }
        (k - i, count)
    }

    /// `count` codewords of a shift to set B from `i`, cut short before the
    /// implied trailer of a macro: the reader appends that itself. Zint shifts
    /// into it, and its symbol then reads with the trailer twice.
    fn shiftable(&self, mut i: usize, count: usize) -> usize {
        (0..count)
            .take_while(|_| {
                let inside = i < self.end;
                i += self.datum_b(i).max(1);
                inside
            })
            .count()
    }

    fn binary(&self, i: usize) -> bool {
        i < self.s.len() && self.s[i] >= 128
    }
}

/// Radix-259 binary buffer of mode X, flushed as base-103 groups.
#[derive(Default)]
struct BinBuf {
    value: u64,
    size: usize,
}

impl BinBuf {
    fn append(&mut self, cw: &mut Vec<u8>, val: u32) {
        self.value = self.value * 259 + u64::from(val);
        self.size += 1;
        if self.size == 5 {
            self.empty(cw);
        }
    }

    fn empty(&mut self, cw: &mut Vec<u8>) {
        if self.size > 0 {
            let mut digits = [0u8; 6];
            for d in digits.iter_mut().take(self.size + 1) {
                *d = (self.value % 103) as u8;
                self.value /= 103;
            }
            for i in 0..=self.size {
                cw.push(digits[self.size - i]);
            }
        }
        self.value = 0;
        self.size = 0;
    }
}

/// Codeword for a character in set B (`c` is 32-127, HT, FS, GS or RS).
fn set_b_word(c: u8) -> u8 {
    match c {
        9 => 97,
        28 => 98,
        29 => 99,
        30 => 100,
        _ => c - 32,
    }
}

/// Codeword for a character of the upper half in a shift (`c` is 128-255).
fn upper_shift(cw: &mut Vec<u8>, c: u8, shift_a: u8, shift_b: u8) {
    if c - 128 < 32 {
        cw.push(shift_a);
        cw.push(c - 128 + 64);
    } else {
        cw.push(shift_b);
        cw.push(c - 128 - 32);
    }
}

/// Result of the Annex F data encodation.
struct Message {
    codewords: Vec<u8>,
    /// Codewords of the structured append trailer (not yet in `codewords`).
    structapp: Vec<u8>,
    /// Ended in binary mode: the first pad terminates it.
    binary_finish: bool,
}

#[allow(clippy::too_many_lines)] // one state machine, kept in the order of Annex F like Zint
fn encode_message(
    data: &[u8],
    gs1: bool,
    eci: u32,
    reader_init: bool,
    structapp: Option<(u8, u8)>,
) -> Message {
    let mut src = Source {
        s: data,
        gs1,
        end: data.len(),
    };
    let length = data.len();
    let mut cw: Vec<u8> = Vec::with_capacity(length * 2 + 16);
    let mut mode = b'C';
    let mut inside_macro = 0u8;
    let mut bin = BinBuf::default();
    let mut position = 0usize;
    let last_eot = data[length - 1] == 4;
    let last_rseot = last_eot && length > 1 && data[length - 2] == 30;

    if reader_init {
        cw.push(109); // FNC3
    } else if !gs1 && eci == 0 && length > 2 && src.two_digits(0) {
        cw.push(107); // FNC1
    } else if matches!(data[0], 9 | 28..=30) {
        // A special character first would read as a macro.
        cw.push(101);
        cw.push(data[0] + 64);
        mode = b'A';
        position += 1;
    } else if length > 5
        && data[0] == b'['
        && data[1] == b')'
        && data[2] == b'>'
        && data[3] == 30
        && last_eot
    {
        let format_050612 = (data[4] == b'0' && (data[5] == b'5' || data[5] == b'6'))
            || (data[4] == b'1' && data[5] == b'2');
        if length > 6 && format_050612 && data[6] == 29 && last_rseot {
            inside_macro = match data[5] {
                b'5' => 97,
                b'6' => 98,
                _ => 99,
            };
        } else if !format_050612 && src.two_digits(4) {
            inside_macro = 100;
        }
        if inside_macro != 0 {
            cw.push(106); // Latch B
            mode = b'B';
            cw.push(inside_macro);
            if inside_macro == 100 {
                cw.push(data[4] - b'0' + 16);
                cw.push(data[5] - b'0' + 16);
                position += 6;
            } else {
                position += 7;
            }
        }
    }

    if inside_macro != 0 {
        src.end -= if inside_macro == 100 { 1 } else { 2 };
    }

    if eci > 0 {
        cw.push(108); // FNC2
        if eci <= 39 {
            cw.push(eci as u8);
        } else {
            let a = (eci - 40) / 12769;
            let b = ((eci - 40) - 12769 * a) / 113;
            let c = (eci - 40) - 12769 * a - 113 * b;
            cw.push((a + 40) as u8);
            cw.push(b as u8);
            cw.push(c as u8);
        }
    }

    while position < length {
        // Steps A and B: the macro trailer is implied.
        if position + 2 == length && inside_macro != 0 && inside_macro != 100 {
            position += 2;
            continue;
        }
        if position + 1 == length && inside_macro == 100 {
            position += 1;
            continue;
        }
        match mode {
            b'C' => step_c(&src, &mut cw, &mut mode, &mut position),
            b'B' => step_b(&src, &mut cw, &mut mode, &mut position),
            b'A' => step_a(&src, &mut cw, &mut mode, &mut position),
            _ => step_x(&src, &mut cw, &mut mode, &mut position, &mut bin),
        }
    }

    if mode == b'X' {
        bin.empty(&mut cw);
    }
    let mut trailer = Vec::new();
    if let Some((index, count)) = structapp {
        match mode {
            b'C' => trailer.push(101),
            b'X' => trailer.push(109),
            _ => {}
        }
        for v in [index, count] {
            trailer.push(if v < 10 { 16 + v } else { 33 + v - 10 });
        }
        trailer.push(108);
    }
    Message {
        codewords: cw,
        structapp: trailer,
        binary_finish: mode == b'X',
    }
}

/// Emit `count` shift-B characters starting at `position`.
fn shift_b_chars(src: &Source, cw: &mut Vec<u8>, position: &mut usize, count: usize) {
    for _ in 0..count {
        let c = src.at(*position);
        if c >= 32 || matches!(c, 9 | 28..=30) {
            cw.push(set_b_word(c));
        } else if c == 13 {
            cw.push(96);
            *position += 1;
        }
        *position += 1;
    }
}

/// Emit `n` digit pairs.
fn digit_pairs(src: &Source, cw: &mut Vec<u8>, position: &mut usize, n: usize) {
    for _ in 0..n {
        cw.push((src.at(*position) - b'0') * 10 + src.at(*position + 1) - b'0');
        *position += 2;
    }
}

fn step_c(src: &Source, cw: &mut Vec<u8>, mode: &mut u8, position: &mut usize) {
    let p = *position;
    // C2
    if src.seventeen_ten(p) {
        cw.push(100);
        *position += 2;
        digit_pairs(src, cw, position, 3);
        *position += 2;
        return;
    }
    if src.two_digits(p) || (src.gs1 && src.at(p) == 0x1d) {
        if src.at(p) == 0x1d {
            cw.push(107);
            *position += 1;
        } else {
            digit_pairs(src, cw, position, 1);
        }
        return;
    }
    // C3
    if src.binary(p) {
        if p + 1 < src.s.len() && src.s[p + 1].is_ascii_digit() {
            upper_shift(cw, src.s[p], 110, 111);
            *position += 1;
        } else {
            cw.push(112); // Bin Latch
            *mode = b'X';
        }
        return;
    }
    // C4
    let m = src.ahead_a(p);
    let (n, nx) = src.ahead_b(p);
    if m > n {
        cw.push(101);
        *mode = b'A';
    } else if (1..=4).contains(&nx) {
        let nx = src.shiftable(p, nx);
        cw.push(101 + nx as u8);
        shift_b_chars(src, cw, position, nx);
    } else {
        cw.push(106);
        *mode = b'B';
    }
}

fn step_b(src: &Source, cw: &mut Vec<u8>, mode: &mut u8, position: &mut usize) {
    let p = *position;
    // D1
    let n = src.try_c(p);
    if n >= 2 {
        if n <= 4 {
            cw.push(103 + (n - 2) as u8);
            digit_pairs(src, cw, position, n);
        } else {
            cw.push(106);
            *mode = b'C';
        }
        return;
    }
    // D2
    if src.gs1 && src.at(p) == 0x1d {
        cw.push(107);
        *position += 1;
        return;
    }
    if src.datum_b(p) > 0 {
        let c = src.s[p];
        if (32..=127).contains(&c) {
            cw.push(c - 32);
            *position += 1;
            return;
        }
        if c == 13 {
            cw.push(96);
            *position += 2;
            return;
        }
        if p != 0 {
            // HT, FS, GS and RS in the first position would read as a macro.
            cw.push(set_b_word(c));
            *position += 1;
            return;
        }
    }
    // D3
    if src.binary(p) {
        if src.datum_b(p + 1) > 0 {
            upper_shift(cw, src.s[p], 110, 111);
            *position += 1;
        } else {
            cw.push(112);
            *mode = b'X';
        }
        return;
    }
    // D4
    if src.ahead_a(p) == 1 {
        cw.push(101);
        let c = src.s[p];
        cw.push(if c < 32 { c + 64 } else { c - 32 });
        *position += 1;
    } else {
        cw.push(102);
        *mode = b'A';
    }
}

fn step_a(src: &Source, cw: &mut Vec<u8>, mode: &mut u8, position: &mut usize) {
    let p = *position;
    // E1
    let n = src.try_c(p);
    if n >= 2 {
        if n <= 4 {
            cw.push(103 + (n - 2) as u8);
            digit_pairs(src, cw, position, n);
        } else {
            cw.push(106);
            *mode = b'C';
        }
        return;
    }
    // E2
    if src.gs1 && src.at(p) == 0x1d {
        cw.push(107);
        *position += 1;
        return;
    }
    if src.datum_a(p) {
        let c = src.s[p];
        cw.push(if c < 32 { c + 64 } else { c - 32 });
        *position += 1;
        return;
    }
    // E3
    if src.binary(p) {
        if src.datum_a(p + 1) {
            upper_shift(cw, src.s[p], 110, 111);
            *position += 1;
        } else {
            cw.push(112);
            *mode = b'X';
        }
        return;
    }
    // E4
    let (_, nx) = src.ahead_b(p);
    if (1..=6).contains(&nx) {
        let nx = src.shiftable(p, nx);
        cw.push(95 + nx as u8);
        shift_b_chars(src, cw, position, nx);
    } else {
        cw.push(102);
        *mode = b'B';
    }
}

fn step_x(src: &Source, cw: &mut Vec<u8>, mode: &mut u8, position: &mut usize, bin: &mut BinBuf) {
    let p = *position;
    // F1
    let n = src.try_c(p);
    if n >= 2 {
        bin.empty(cw);
        if n <= 7 {
            cw.push(101 + n as u8);
            digit_pairs(src, cw, position, n);
        } else {
            cw.push(111);
            *mode = b'C';
        }
        return;
    }
    // F2
    if (0..4).any(|k| src.binary(p + k)) {
        bin.append(cw, u32::from(src.s[p]));
        *position += 1;
        return;
    }
    // F3
    bin.empty(cw);
    if src.ahead_a(p) > src.ahead_b(p).0 {
        cw.push(109);
        *mode = b'A';
    } else {
        cw.push(110);
        *mode = b'B';
    }
}

/// Is `(column, row)` one of the six reserved corner dots?
fn is_corner(column: usize, row: usize, width: usize, height: usize) -> bool {
    if column == 0 && row == 0 {
        return true;
    }
    let top_right = if height & 1 == 1 {
        (column + 2 == width && row == 0) || (column + 1 == width && row == 1)
    } else {
        column + 1 == width && row == 0
    };
    let bottom_left = if height & 1 == 1 {
        column == 0 && row + 1 == height
    } else {
        (column == 0 && row + 2 == height) || (column == 1 && row + 1 == height)
    };
    let bottom_right =
        (column + 2 == width && row + 1 == height) || (column + 1 == width && row + 2 == height);
    top_right || bottom_left || bottom_right
}

/// Lay the dot stream out on the grid: horizontally folded for odd heights,
/// vertically otherwise, with the last six bits in the corners.
fn fold(stream: &[bool], width: usize, height: usize) -> Vec<u8> {
    let bit = |i: usize| {
        if stream.get(i).copied().unwrap_or(false) {
            b'1'
        } else {
            b'0'
        }
    };
    let mut grid = vec![b' '; width * height];
    let mut pos = 0;
    if height & 1 == 1 {
        for row in 0..height {
            for column in 0..width {
                if (column + row) & 1 == 0 && !is_corner(column, row, width, height) {
                    grid[(height - row - 1) * width + column] = bit(pos);
                    pos += 1;
                }
            }
        }
        for idx in [
            width - 2,
            height * width - 2,
            width * 2 - 1,
            (height - 1) * width - 1,
            0,
            (height - 1) * width,
        ] {
            grid[idx] = bit(pos);
            pos += 1;
        }
    } else {
        for column in 0..width {
            for row in 0..height {
                if (column + row) & 1 == 0 && !is_corner(column, row, width, height) {
                    grid[row * width + column] = bit(pos);
                    pos += 1;
                }
            }
        }
        for idx in [
            (height - 1) * width - 1,
            (height - 2) * width,
            height * width - 2,
            (height - 1) * width + 1,
            width - 1,
            0,
        ] {
            grid[idx] = bit(pos);
            pos += 1;
        }
    }
    grid
}

/// Light all six corner dots.
fn force_corners(grid: &mut [u8], width: usize, height: usize) {
    let idx: [usize; 6] = if width & 1 == 1 {
        [
            0,
            width - 1,
            (height - 2) * width,
            (height - 1) * width - 1,
            (height - 1) * width + 1,
            height * width - 2,
        ]
    } else {
        [
            0,
            width - 2,
            2 * width - 1,
            (height - 1) * width - 1,
            (height - 1) * width,
            height * width - 2,
        ]
    };
    for i in idx {
        grid[i] = b'1';
    }
}

/// Mask the codewords (mask 0-3) and prepend the mask word and the check words.
fn apply_mask(mask: usize, data: &[u8], ecc_length: usize) -> Vec<u8> {
    let step = [0usize, 3, 7, 17][mask];
    let mut out = vec![0u8; data.len() + 1 + ecc_length];
    out[0] = mask as u8;
    let mut weight = 0usize;
    for (j, &c) in data.iter().enumerate() {
        out[j + 1] = ((weight + usize::from(c)) % GF) as u8;
        weight += step;
    }
    rs_encode(data.len() + 1, ecc_length, &mut out);
    out
}

/// Dot stream: the mask word as two dots, then 9 dots per codeword, padded
/// with lit dots up to `n_dots`.
fn dot_stream(masked: &[u8], n_dots: usize) -> Vec<bool> {
    let mut bits = Vec::with_capacity(n_dots.max(masked.len() * 9 + 2));
    bits.push(masked[0] & 2 != 0);
    bits.push(masked[0] & 1 != 0);
    for &w in &masked[1..] {
        let p = DOT_PATTERNS[usize::from(w)];
        bits.extend((0..9).rev().map(|b| (p >> b) & 1 == 1));
    }
    while bits.len() < n_dots {
        bits.push(true);
    }
    bits
}

/// Width and height (in dots) of the smallest symbol with the preferred
/// 3:2 shape, or for a fixed width the rows needed.
fn size(min_area: usize, fixed_width: Option<usize>) -> (usize, usize) {
    if let Some(width) = fixed_width {
        let mut height = min_area.div_ceil(width).max(5);
        if (width + height) & 1 == 0 {
            height += 1;
        }
        return (width, height);
    }
    let area = min_area as f64;
    let h = (area * 0.666).sqrt() as f32;
    let w = (area * 1.5).sqrt() as f32;
    let mut height = h as usize;
    let mut width = w as usize;
    if (width + height) & 1 == 1 {
        if width * height < min_area {
            width += 1;
            height += 1;
        }
    } else if h * (width as f32) < w * (height as f32) {
        width += 1;
        if width * height < min_area {
            width -= 1;
            height += 1;
            if width * height < min_area {
                width += 2;
            }
        }
    } else {
        height += 1;
        if width * height < min_area {
            width += 1;
            height -= 1;
            if width * height < min_area {
                height += 2;
            }
        }
    }
    (width, height)
}

/// Validated options.
struct Params {
    eci: u32,
    fixed_width: Option<usize>,
    user_mask: Option<usize>,
    structapp: Option<(u8, u8)>,
}

fn params(o: &Options) -> Result<Params> {
    let eci = o.eci.unwrap_or(0);
    if eci > 811_799 || matches!(eci, 1 | 2 | 14 | 19) {
        return Err(Error::InvalidOption(
            "DotCode ECI is 0-811799 except 1, 2, 14 and 19".into(),
        ));
    }
    let fixed_width = match o.columns {
        None => None,
        Some(v @ 5..=200) => Some(usize::from(v)),
        Some(_) => return Err(Error::InvalidOption("DotCode columns are 5-200".into())),
    };
    let user_mask = match o.mask {
        None => None,
        Some(m @ 0..=7) => Some(usize::from(m)),
        Some(_) => return Err(Error::InvalidOption("DotCode mask is 0-7".into())),
    };
    let structapp = match o.structured_append {
        None => None,
        Some(crate::StructuredAppend { index, count, .. }) => {
            if !(2..=35).contains(&count) || index < 1 || index > count {
                return Err(Error::InvalidOption(
                    "DotCode structured append is index 1-35 of 2-35".into(),
                ));
            }
            Some((index, count))
        }
    };
    Ok(Params {
        eci,
        fixed_width,
        user_mask,
        structapp,
    })
}

pub(crate) fn encode(data: &[u8], o: &Options) -> Result<Encoded> {
    if data.is_empty() {
        return Err(Error::InvalidData("DotCode needs at least one byte".into()));
    }
    let Params {
        eci,
        fixed_width,
        user_mask,
        structapp,
    } = params(o)?;
    let payload = gs1::payload(data, o.gs1)?;
    let msg = encode_message(&payload, o.gs1, eci, o.reader_init, structapp);
    let mut codewords = msg.codewords;
    let mut data_length = codewords.len() + msg.structapp.len();
    let min_dots = 9 * (data_length + 3 + data_length / 2) + 2;
    let (width, height) = size(min_dots * 2, fixed_width);
    if height > 200 || width > 200 {
        return Err(Error::DataTooLong);
    }
    let n_dots = height * width / 2;

    // Padding with codeword 106 (or 109 first after binary mode), then the
    // structured append trailer.
    let mut padding_dots = n_dots.saturating_sub(min_dots);
    let mut trailer = msg.structapp;
    if padding_dots >= 9 {
        let mut first = true;
        while padding_dots >= 9 {
            if padding_dots < 18 && data_length & 1 == 0 {
                padding_dots -= 9;
            } else if padding_dots >= 18 {
                padding_dots -= if data_length & 1 == 0 { 9 } else { 18 };
            } else {
                break;
            }
            codewords.push(if first && msg.binary_finish { 109 } else { 106 });
            data_length += 1;
            first = false;
        }
        if trailer.first() == Some(&109) {
            trailer[0] = 106; // the binary latch is no longer valid
        }
    }
    codewords.extend_from_slice(&trailer);
    debug_assert_eq!(codewords.len(), data_length);
    let ecc_length = 3 + data_length / 2;

    let layout = |mask: usize, forced: bool| {
        let masked = apply_mask(mask, &codewords, ecc_length);
        let mut grid = fold(&dot_stream(&masked, n_dots), width, height);
        if forced {
            force_corners(&mut grid, width, height);
        }
        grid
    };
    let best_mask = if let Some(m) = user_mask {
        m
    } else {
        let mut high = score(&layout(0, false), height, width);
        let mut best = 0;
        for i in 1..4 {
            let s = score(&layout(i, false), height, width);
            if s >= high {
                high = s;
                best = i;
            }
        }
        if high <= (height * width / 2) as i32 {
            for i in 0..4 {
                let s = score(&layout(i, true), height, width);
                if s >= high {
                    high = s;
                    best = i + 4;
                }
            }
        }
        best
    };
    let grid = layout(best_mask % 4, best_mask >= 4);

    let mut matrix = BitMatrix::new(width, height);
    for (i, &c) in grid.iter().enumerate() {
        if c == b'1' {
            matrix.set(i % width, i / width, true);
        }
    }
    Ok((
        SymbolKind::Dots(matrix),
        String::from_utf8_lossy(data).into_owned(),
    ))
}
