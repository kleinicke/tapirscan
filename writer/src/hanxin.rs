//! Han Xin Code (ISO/IEC 20830) encoder: versions 1-84, error correction
//! levels 1-4, numeric, text, binary and (with `multibyte` or ECI 29/31/32)
//! the GB 18030 region 1/2, double-byte and four-byte modes, ECI, the four
//! data masks.
//!
//! The structure tables are the standard's constants (annex A and table D.1);
//! the reader carries the same copy. The mode selection and the mask penalty
//! follow Zint's `hanxin.c` (BSD-3-Clause, Copyright (C) 2009-2024 Robin
//! Stuart) so equal inputs give equal symbols.

use crate::bits::Bits;
use crate::gf::Gf;
use crate::symbol::{BitMatrix, SymbolKind};
use crate::{Encoded, Error, Options, Result};

/// Modules per side.
const fn size(version: usize) -> usize {
    2 * version + 21
}

/// Reed-Solomon batches `(blocks, data, check)` of a version and level (0-3).
fn batches(version: usize, level: usize) -> impl Iterator<Item = (usize, usize, usize)> {
    BLOCKS[version - 1][level]
        .as_chunks::<3>()
        .0
        .iter()
        .map(|b| (usize::from(b[0]), usize::from(b[1]), usize::from(b[2])))
}

fn data_codewords(version: usize, level: usize) -> usize {
    batches(version, level).map(|(n, k, _)| n * k).sum()
}

fn total_codewords(version: usize) -> usize {
    batches(version, 0).map(|(n, k, p)| n * (k + p)).sum()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Module {
    Data,
    Info,
    Light,
    Dark,
}

/// Rows of the top-left finder, bit 6 the leftmost module.
const TOP_LEFT: [u8; 7] = [0x7F, 0x40, 0x5F, 0x50, 0x57, 0x57, 0x57];
/// Rows of the top-right and bottom-left finders.
const SIDE: [u8; 7] = [0x7F, 0x01, 0x7D, 0x05, 0x75, 0x75, 0x75];
/// Rows of the bottom-right finder.
const BOTTOM_RIGHT: [u8; 7] = [0x75, 0x75, 0x75, 0x05, 0x7D, 0x01, 0x7F];

/// Function modules of `version`, row-major; everything else is data.
fn layout(version: usize) -> Vec<Module> {
    let s = size(version);
    let mut grid = vec![Module::Data; s * s];
    for (x, y, rows) in [
        (0, 0, TOP_LEFT),
        (0, s - 7, SIDE),
        (s - 7, 0, SIDE),
        (s - 7, s - 7, BOTTOM_RIGHT),
    ] {
        for (dy, row) in rows.iter().enumerate() {
            for dx in 0..7 {
                grid[(y + dy) * s + x + dx] = if row & (0x40 >> dx) == 0 {
                    Module::Light
                } else {
                    Module::Dark
                };
            }
        }
    }
    for i in 0..8 {
        for (r, c) in [
            (7, i),
            (i, 7),
            (7, s - 1 - i),
            (s - 1 - i, 7),
            (i, s - 8),
            (s - 8, i),
            (s - 8, s - 1 - i),
            (s - 1 - i, s - 8),
        ] {
            grid[r * s + c] = Module::Light;
        }
    }
    for i in 0..9 {
        for (r, c) in [
            (8, i),
            (i, 8),
            (8, s - 1 - i),
            (s - 1 - i, 8),
            (i, s - 9),
            (s - 9, i),
            (s - 9, s - 1 - i),
            (s - 1 - i, s - 9),
        ] {
            grid[r * s + c] = Module::Info;
        }
    }
    if version > 3 {
        alignment(&mut grid, version);
    }
    grid
}

/// Alignment and assistant alignment patterns (annex A).
fn alignment(grid: &mut [Module], version: usize) {
    let side = i32::try_from(size(version)).unwrap_or(0);
    let spacing = i32::from(MODULE_K[version - 1]);
    let last = i32::from(MODULE_R[version - 1]);
    let blocks = i32::from(MODULE_M[version - 1]);
    let step = |n: i32| if n < blocks { spacing } else { last - 1 };
    // Function modules already placed keep their value.
    let mut plot = |x: i32, y: i32, dark: bool| {
        if (0..side).contains(&x) && (0..side).contains(&y) {
            let i = usize::try_from(y * side + x).unwrap_or(0);
            if grid[i] == Module::Data {
                grid[i] = if dark { Module::Dark } else { Module::Light };
            }
        }
    };
    let assistant = |plot: &mut dyn FnMut(i32, i32, bool), x: i32, y: i32| {
        for dy in -1..=1 {
            for dx in -1..=1 {
                plot(x + dx, y + dy, dx == 0 && dy == 0);
            }
        }
    };
    let (mut y, mut n) = (0, 0);
    while y < side {
        if n % 2 == 0 {
            if blocks % 2 == 1 {
                assistant(&mut plot, 0, y);
            }
        } else {
            if blocks % 2 == 0 {
                assistant(&mut plot, 0, y);
            }
            assistant(&mut plot, side - 1, y);
        }
        y += step(n);
        n += 1;
    }
    let (mut x, mut n) = (side - 1, 0);
    while x >= 0 {
        if n % 2 == 0 {
            if blocks % 2 == 1 {
                assistant(&mut plot, x, side - 1);
            }
        } else {
            if blocks % 2 == 0 {
                assistant(&mut plot, x, side - 1);
            }
            assistant(&mut plot, x, 0);
        }
        x -= step(n);
        n += 1;
    }
    let (mut y, mut row) = (0, 0);
    let mut first = true;
    while y < side {
        let height = step(row);
        let mut on = first;
        first = !first;
        let (mut x, mut column) = (side - 1, 0);
        while x >= 0 {
            let width = step(column);
            if on && !(y == 0 && x == side - 1) {
                plot(x, y, true);
                plot(x - 1, y + 1, false);
                for i in 1..=width {
                    plot(x - i, y, true);
                    plot(x - i - 1, y + 1, false);
                }
                for i in 1..height {
                    plot(x, y + i, true);
                    plot(x - 1, y + i + 1, false);
                }
            }
            on = !on;
            x -= width;
            column += 1;
        }
        y += height;
        row += 1;
    }
}

/// The 34 function information bits, first bit in bit 33: version, level and
/// mask with four GF(16) check nibbles, then six zero bits.
fn info_bits(version: usize, level: usize, mask: usize) -> u64 {
    let data = (version + 20) << 4 | level << 2 | mask;
    let nibbles = [8, 4, 0].map(|shift| u8::try_from(data >> shift & 15).unwrap_or(0));
    let check = Gf::new(4, 0x13).encode_u8(&nibbles, 4, 1);
    let parity = check.iter().fold(0u64, |acc, &n| acc << 4 | u64::from(n));
    (u64::try_from(data).unwrap_or(0) << 16 | parity) << 6
}

/// Grid indices of the two copies of each function information bit.
fn info_positions(s: usize) -> [[usize; 2]; 34] {
    let mut positions = [[0; 2]; 34];
    for i in 0..9 {
        positions[i] = [8 * s + i, (s - 9) * s + s - 1 - i];
        positions[i + 8] = [(8 - i) * s + 8, (s - 9 + i) * s + s - 9];
        positions[i + 17] = [i * s + s - 9, (s - 1 - i) * s + 8];
        positions[i + 25] = [8 * s + s - 9 + i, (s - 9) * s + 8 - i];
    }
    positions
}

/// Whether data mask `mask` (0 = none) inverts the module at `row`, `column`.
fn masked(mask: usize, row: usize, column: usize) -> bool {
    let (i, j) = (row + 1, column + 1);
    match mask {
        1 => (i + j) % 2 == 0,
        2 => ((i + j) % 3 + j % 3) % 2 == 0,
        // `i % j + j % i` with one division: the smaller one is unchanged.
        3 => {
            let cross = match i.cmp(&j) {
                std::cmp::Ordering::Less => i + j % i,
                std::cmp::Ordering::Greater => i % j + j,
                std::cmp::Ordering::Equal => 0,
            };
            (cross + i % 3 + j % 3) % 2 == 0
        }
        _ => false,
    }
}

/// Text sub-mode 1 value: digits, upper and lower case letters.
fn text1(c: u8) -> Option<u32> {
    match c {
        b'0'..=b'9' => Some(u32::from(c - b'0')),
        b'A'..=b'Z' => Some(u32::from(c - b'A') + 10),
        b'a'..=b'z' => Some(u32::from(c - b'a') + 36),
        _ => None,
    }
}

/// Text sub-mode 2 value: controls up to 27 and punctuation.
fn text2(c: u8) -> Option<u32> {
    match c {
        0..=27 => Some(u32::from(c)),
        b' '..=b'/' => Some(u32::from(c - b' ') + 28),
        b':'..=b'@' => Some(u32::from(c - b':') + 44),
        b'['..=b'`' => Some(u32::from(c - b'[') + 51),
        b'{'..=127 => Some(u32::from(c - b'{') + 57),
        _ => None,
    }
}

/// Input units: bytes, or with `multibyte` GB 18030 characters (Zint's
/// `gb18030_cpy` with full multibyte): a two-byte character is one unit
/// `(b1 << 8) | b2`, a four-byte character two units.
fn gb_units(data: &[u8], multibyte: bool) -> Vec<u16> {
    let pair = |a: u8, b: u8| u16::from(a) << 8 | u16::from(b);
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        let c1 = data[i];
        let rest = &data[i + 1..];
        if multibyte && (0x81..=0xFE).contains(&c1) {
            match *rest {
                [c2, ..] if matches!(c2, 0x40..=0x7E | 0x80..=0xFE) => {
                    out.push(pair(c1, c2));
                    i += 2;
                    continue;
                }
                [c2 @ 0x30..=0x39, c3 @ 0x81..=0xFE, c4 @ 0x30..=0x39, ..] => {
                    out.extend([pair(c1, c2), pair(c3, c4)]);
                    i += 4;
                    continue;
                }
                _ => {}
            }
        }
        out.push(u16::from(c1));
        i += 1;
    }
    out
}

fn is_region1(g: u16) -> bool {
    let [hi, lo] = g.to_be_bytes();
    ((0xB0..=0xD7).contains(&hi) || (0xA1..=0xA3).contains(&hi)) && (0xA1..=0xFE).contains(&lo)
        || (0xA8A1..=0xA8C0).contains(&g)
}

fn is_region2(g: u16) -> bool {
    let [hi, lo] = g.to_be_bytes();
    (0xD8..=0xF7).contains(&hi) && (0xA1..=0xFE).contains(&lo)
}

fn is_double_byte(g: u16) -> bool {
    let [hi, lo] = g.to_be_bytes();
    (0x81..=0xFE).contains(&hi) && matches!(lo, 0x40..=0x7E | 0x80..=0xFE)
}

fn is_four_byte(g: u16, g2: u16) -> bool {
    let ([h1, l1], [h2, l2]) = (g.to_be_bytes(), g2.to_be_bytes());
    [h1, h2].iter().all(|h| (0x81..=0xFE).contains(h))
        && [l1, l2].iter().all(|l| (0x30..=0x39).contains(l))
}

/// The byte of a unit that numeric and text modes see (none for pairs).
fn byte(unit: u16) -> Option<u8> {
    u8::try_from(unit).ok()
}

/// Cheapest mode per unit by dynamic programming over costs in sixths of a
/// bit (Zint's `hx_define_modes`): `n`umeric, `t`ext, `b`inary, region `1`
/// and `2`, `d`ouble-byte and `f`our-byte.
fn define_modes(data: &[u16]) -> Vec<u8> {
    const TYPES: [u8; 7] = *b"ntb12df";
    const HEAD: [u32; 7] = [24, 24, 102, 24, 24, 24, 0];
    const SWITCH: [[u32; 7]; 7] = [
        [0, 84, 162, 84, 84, 84, 60],
        [60, 0, 138, 60, 60, 60, 36],
        [24, 24, 0, 24, 24, 24, 0],
        [96, 96, 174, 0, 72, 96, 72],
        [96, 96, 174, 72, 0, 96, 72],
        [114, 114, 192, 114, 114, 0, 90],
        [24, 24, 102, 24, 24, 24, 0],
    ];
    const END: [u32; 7] = [60, 36, 0, 72, 72, 90, 0];
    let n = data.len();
    let mut modes = vec![[0u8; 7]; n];
    let mut prev = HEAD;
    let (mut numeric_end, mut numeric_cost, mut submode) = (0, 0, 1);
    let mut four_end = 0;
    for i in 0..n {
        let mut cur = [0u32; 7];
        let (t1, t2);
        let mut numeric = i < numeric_end;
        if !numeric {
            let digits = data[i..n.min(i + 3)]
                .iter()
                .take_while(|&&c| byte(c).is_some_and(|c| c.is_ascii_digit()))
                .count();
            numeric_end = if digits == 0 { 0 } else { i + digits };
            numeric_cost = [0, 60, 30, 20][digits];
            numeric = digits > 0;
        }
        if numeric {
            cur[0] = prev[0] + numeric_cost;
            modes[i][0] = b'n';
            (t1, t2) = (true, false);
        } else {
            let c = byte(data[i]);
            (t1, t2) = (c.and_then(text1).is_some(), c.and_then(text2).is_some());
        }
        if t1 || t2 {
            if (submode == 1 && t2) || (submode == 2 && t1) {
                cur[1] = prev[1] + 72;
                submode = if t2 { 2 } else { 1 };
            } else {
                cur[1] = prev[1] + 36;
            }
            modes[i][1] = b't';
        } else {
            submode = 1;
        }
        cur[2] = prev[2] + if data[i] > 0xFF { 96 } else { 48 };
        modes[i][2] = b'b';
        let four = i < four_end || (i + 1 < n && is_four_byte(data[i], data[i + 1]));
        if four {
            if i >= four_end {
                four_end = i + 2;
            }
            cur[6] = prev[6] + 75;
            modes[i][6] = b'f';
        } else {
            four_end = 0;
            if is_double_byte(data[i]) {
                cur[5] = prev[5] + 90;
                modes[i][5] = b'd';
                if is_region1(data[i]) {
                    cur[3] = prev[3] + 72;
                    modes[i][3] = b'1';
                } else if is_region2(data[i]) {
                    cur[4] = prev[4] + 72;
                    modes[i][4] = b'2';
                }
            }
        }
        if i == n - 1 {
            for j in 0..7 {
                if modes[i][j] != 0 {
                    cur[j] += END[j];
                }
            }
        }
        // Start a new segment here to switch modes.
        for j in 0..7 {
            for k in 0..7 {
                if j != k && modes[i][k] != 0 {
                    let cost = cur[k] + SWITCH[k][j];
                    if modes[i][j] == 0 || cost < cur[j] {
                        cur[j] = cost;
                        modes[i][j] = TYPES[k];
                    }
                }
            }
        }
        prev = cur;
    }
    trace(&modes, &prev, TYPES)
}

/// Walk the mode choices back from the cheapest final mode.
fn trace(modes: &[[u8; 7]], last: &[u32; 7], types: [u8; 7]) -> Vec<u8> {
    let mut end = 0;
    for j in 1..7 {
        if last[j] < last[end] {
            end = j;
        }
    }
    let mut result = vec![0; modes.len()];
    for i in (0..modes.len()).rev() {
        result[i] = modes[i][end];
        end = types.iter().position(|&t| t == result[i]).unwrap_or(0);
    }
    result
}

/// The 12-bit value of a region 1 or region 2 character.
fn region_value(g: u16) -> u32 {
    let [hi, lo] = g.to_be_bytes().map(u32::from);
    if (0xA8A1..=0xA8C0).contains(&g) {
        lo - 0xA1 + 0xFCA
    } else if (0xA1..=0xA3).contains(&hi) && lo >= 0xA1 {
        0x5E * (hi - 0xA1) + lo - 0xA1 + 0xEB0
    } else if hi >= 0xD8 {
        0x5E * (hi - 0xD8) + lo - 0xA1
    } else {
        0x5E * (hi - 0xB0) + lo - 0xA1
    }
}

/// The data bit stream: optional ECI, then the segments of equal mode.
fn data_bits(data: &[u16], eci: Option<u32>) -> Result<Bits> {
    let mut bits = Bits::new();
    if let Some(eci) = eci {
        bits.push(8, 4);
        match eci {
            0..=127 => bits.push(eci, 8),
            128..=16383 => {
                bits.push(2, 2);
                bits.push(eci, 14);
            }
            16384..=999_999 => {
                bits.push(6, 3);
                bits.push(eci, 21);
            }
            _ => return Err(Error::InvalidOption("ECI must be 0-999999".into())),
        }
    }
    let modes = define_modes(data);
    let mut at = 0;
    while at < data.len() {
        let mode = modes[at];
        let len = modes[at..].iter().take_while(|&&m| m == mode).count();
        let block = &data[at..at + len];
        let low = |c: &u16| u32::from(c & 0xFF);
        match mode {
            b'n' => {
                bits.push(1, 4);
                for group in block.chunks(3) {
                    let value = group
                        .iter()
                        .fold(0, |v, d| v * 10 + low(d) - u32::from(b'0'));
                    bits.push(value, 10);
                }
                // The terminator carries the digit count of the last group.
                bits.push(
                    1020 + u32::try_from((block.len() - 1) % 3 + 1).unwrap_or(0),
                    10,
                );
            }
            b't' => {
                bits.push(2, 4);
                let mut submode = 1;
                for &c in block {
                    let c = byte(c).unwrap_or(0);
                    let sub = if text1(c).is_some() { 1 } else { 2 };
                    if sub != submode {
                        bits.push(62, 6);
                        submode = sub;
                    }
                    bits.push(text1(c).or(text2(c)).unwrap_or(0), 6);
                }
                bits.push(63, 6);
            }
            b'b' => {
                bits.push(3, 4);
                let count: usize = block.iter().map(|&c| 1 + usize::from(c > 0xFF)).sum();
                bits.push(u32::try_from(count).unwrap_or(0), 13);
                for &c in block {
                    bits.push(u32::from(c), if c > 0xFF { 16 } else { 8 });
                }
            }
            b'1' | b'2' => {
                // Region 1 and 2 switch into each other without an indicator.
                let other = if mode == b'1' { b'2' } else { b'1' };
                if at == 0 || modes[at - 1] != other {
                    bits.push(if mode == b'1' { 4 } else { 5 }, 4);
                }
                for &g in block {
                    bits.push(region_value(g), 12);
                }
                let next = modes.get(at + len);
                bits.push(if next == Some(&other) { 4094 } else { 4095 }, 12);
            }
            b'd' => {
                bits.push(6, 4);
                for &g in block {
                    let [hi, lo] = g.to_be_bytes().map(u32::from);
                    bits.push(
                        0xBE * (hi - 0x81) + lo - if lo <= 0x7E { 0x40 } else { 0x41 },
                        15,
                    );
                }
                bits.push(32767, 15);
            }
            _ => {
                // Four-byte characters: an indicator each, no terminator.
                for quad in block.chunks(2) {
                    let [b1, b2] = quad[0].to_be_bytes().map(u32::from);
                    let [b3, b4] = quad.get(1).unwrap_or(&0).to_be_bytes().map(u32::from);
                    bits.push(7, 4);
                    let value = 0x3138 * (b1 - 0x81)
                        + 0x04EC * (b2 - 0x30)
                        + 0x0A * (b3.wrapping_sub(0x81))
                        + b4.wrapping_sub(0x30);
                    bits.push(value, 21);
                }
            }
        }
        at += len;
    }
    Ok(bits)
}

/// Penalty of a candidate matrix (table 9 as implemented by Zint): finder-like
/// 1:1:1:1:3 patterns with a light margin, and runs of three or more modules.
fn penalty(m: &[bool], s: usize) -> usize {
    let mut line = vec![false; s];
    let mut result = 0;
    for k in 0..s {
        // Column `k`, then row `k`.
        for (i, slot) in line.iter_mut().enumerate() {
            *slot = m[i * s + k];
        }
        result += line_penalty(&line);
        line.copy_from_slice(&m[k * s..(k + 1) * s]);
        result += line_penalty(&line);
    }
    result
}

fn line_penalty(line: &[bool]) -> usize {
    let s = line.len();
    let mut result = 0;
    // `w` holds modules i..i + 7, most significant first.
    let mut w = line
        .iter()
        .take(6)
        .fold(0u8, |a, &b| (a << 1) | u8::from(b));
    let mut i = 0;
    let mut skip = false;
    while i + 7 <= s {
        w = ((w << 1) | u8::from(line[i + 6])) & 0x7f;
        // 1011101 with its 3-wide part on either side: 1010111 or 1110101.
        // After a match the next window is not checked (Zint skips it).
        if skip {
            skip = false;
        } else if w == 0b101_0111 || w == 0b111_0101 {
            let before = (1..=3).all(|d| d > i || !line[i - d]);
            let after = (7..=9).all(|d| i + d >= s || !line[i + d]);
            if before || after {
                result += 50;
            }
            skip = true;
        }
        i += 1;
    }
    // Branch-free: on random modules a branch mispredicts half the time.
    let (mut run, mut state) = (0, false);
    for &dark in line {
        let same = dark == state;
        result += usize::from(!same && run >= 3) * run * 4;
        run = usize::from(same) * run + 1;
        state = dark;
    }
    if run >= 3 {
        result += run * 4;
    }
    result
}

// One linear pass (checks, RS blocks, interleave, placement, mask choice) that
// reads better undivided.
#[allow(clippy::too_many_lines)]
pub(crate) fn encode(data: &[u8], o: &Options) -> Result<Encoded> {
    if data.is_empty() {
        return Err(Error::InvalidData("Han Xin needs at least one byte".into()));
    }
    let explicit = match o.ecc {
        Some(1..=4) | None => o.ecc,
        Some(_) => return Err(Error::InvalidOption("Han Xin level is 1-4".into())),
    };
    if o.version.is_some_and(|v| !(1..=84).contains(&v)) {
        return Err(Error::InvalidOption("Han Xin version is 1-84".into()));
    }
    if o.mask.is_some_and(|m| m > 3) {
        return Err(Error::InvalidOption("Han Xin mask is 0-3".into()));
    }
    let multibyte = o.multibyte || matches!(o.eci, Some(29 | 31 | 32));
    let bits = data_bits(&gb_units(data, multibyte), o.eci)?;
    let codewords = bits.len().div_ceil(8);
    let mut level = usize::from(explicit.unwrap_or(1)) - 1;
    let mut version = (1..=84)
        .find(|&v| data_codewords(v, level) >= codewords)
        .ok_or(Error::DataTooLong)?;
    if let Some(want) = o.version.map(usize::from) {
        if want < version {
            return Err(Error::DataTooLong);
        }
        version = want;
    }
    // Spare capacity raises an unspecified level.
    if explicit.is_none() {
        while level < 3 && codewords <= data_codewords(version, level + 1) {
            level += 1;
        }
    }

    // Data codewords, then Reed-Solomon blocks.
    let mut stream = vec![0u8; data_codewords(version, level)];
    for (i, &bit) in bits.bits.iter().enumerate() {
        if bit {
            stream[i / 8] |= 0x80 >> (i % 8);
        }
    }
    let field = Gf::new(8, 0x163);
    let mut full = Vec::with_capacity(total_codewords(version));
    let mut at = 0;
    for (blocks, k, check) in batches(version, level) {
        for _ in 0..blocks {
            let block = &stream[at..at + k];
            full.extend_from_slice(block);
            full.extend(field.encode_u8(block, check, 1));
            at += k;
        }
    }
    // Interleave in groups of 13 codewords.
    let fence: Vec<u8> = (0..13)
        .flat_map(|start| (start..full.len()).step_by(13).map(|i| full[i]))
        .collect();

    // Place the bits row by row into the data modules.
    let s = size(version);
    let grid = layout(version);
    let mut base = vec![false; s * s];
    let mut next = 0;
    for (i, &module) in grid.iter().enumerate() {
        match module {
            Module::Dark => base[i] = true,
            Module::Data if next < fence.len() * 8 => {
                base[i] = fence[next / 8] & (0x80 >> (next % 8)) != 0;
                next += 1;
            }
            _ => {}
        }
    }
    let positions = info_positions(s);
    let build = |mask: usize| {
        let mut m = base.clone();
        for (row, (cells, modules)) in m.chunks_mut(s).zip(grid.chunks(s)).enumerate() {
            for (column, (cell, &module)) in cells.iter_mut().zip(modules).enumerate() {
                if module == Module::Data && masked(mask, row, column) {
                    *cell = !*cell;
                }
            }
        }
        let info = info_bits(version, level, mask);
        for (bit, pair) in positions.iter().enumerate() {
            for &p in pair {
                m[p] = info >> (33 - bit) & 1 == 1;
            }
        }
        m
    };
    let mask = o.mask.map_or_else(
        || {
            let mut best = (0, usize::MAX);
            for mask in 0..4 {
                let p = penalty(&build(mask), s);
                if p < best.1 {
                    best = (mask, p);
                }
            }
            best.0
        },
        usize::from,
    );
    let modules = build(mask);
    let mut matrix = BitMatrix::new(s, s);
    for (i, &dark) in modules.iter().enumerate() {
        matrix.set(i % s, i / s, dark);
    }
    Ok((
        SymbolKind::Matrix(matrix),
        String::from_utf8_lossy(data).into_owned(),
    ))
}

/// Reed-Solomon blocks per version and level (table D.1).
/// Alignment grid constants per version (annex A).
const BLOCKS: [[[u8; 9]; 4]; 84] = [
    [
        [1, 21, 4, 0, 0, 0, 0, 0, 0],
        [1, 17, 8, 0, 0, 0, 0, 0, 0],
        [1, 13, 12, 0, 0, 0, 0, 0, 0],
        [1, 9, 16, 0, 0, 0, 0, 0, 0],
    ],
    [
        [1, 31, 6, 0, 0, 0, 0, 0, 0],
        [1, 25, 12, 0, 0, 0, 0, 0, 0],
        [1, 19, 18, 0, 0, 0, 0, 0, 0],
        [1, 15, 22, 0, 0, 0, 0, 0, 0],
    ],
    [
        [1, 42, 8, 0, 0, 0, 0, 0, 0],
        [1, 34, 16, 0, 0, 0, 0, 0, 0],
        [1, 26, 24, 0, 0, 0, 0, 0, 0],
        [1, 20, 30, 0, 0, 0, 0, 0, 0],
    ],
    [
        [1, 46, 8, 0, 0, 0, 0, 0, 0],
        [1, 38, 16, 0, 0, 0, 0, 0, 0],
        [1, 30, 24, 0, 0, 0, 0, 0, 0],
        [1, 22, 32, 0, 0, 0, 0, 0, 0],
    ],
    [
        [1, 57, 12, 0, 0, 0, 0, 0, 0],
        [1, 49, 20, 0, 0, 0, 0, 0, 0],
        [1, 37, 32, 0, 0, 0, 0, 0, 0],
        [1, 14, 20, 1, 13, 22, 0, 0, 0],
    ],
    [
        [1, 70, 14, 0, 0, 0, 0, 0, 0],
        [1, 58, 26, 0, 0, 0, 0, 0, 0],
        [1, 24, 20, 1, 22, 18, 0, 0, 0],
        [1, 16, 24, 1, 18, 26, 0, 0, 0],
    ],
    [
        [1, 84, 16, 0, 0, 0, 0, 0, 0],
        [1, 70, 30, 0, 0, 0, 0, 0, 0],
        [1, 26, 22, 1, 28, 24, 0, 0, 0],
        [2, 14, 20, 1, 12, 20, 0, 0, 0],
    ],
    [
        [1, 99, 18, 0, 0, 0, 0, 0, 0],
        [1, 40, 18, 1, 41, 18, 0, 0, 0],
        [1, 31, 26, 1, 32, 28, 0, 0, 0],
        [2, 16, 24, 1, 15, 22, 0, 0, 0],
    ],
    [
        [1, 114, 22, 0, 0, 0, 0, 0, 0],
        [2, 48, 20, 0, 0, 0, 0, 0, 0],
        [2, 24, 20, 1, 26, 22, 0, 0, 0],
        [2, 18, 28, 1, 18, 26, 0, 0, 0],
    ],
    [
        [1, 131, 24, 0, 0, 0, 0, 0, 0],
        [1, 52, 22, 1, 57, 24, 0, 0, 0],
        [2, 27, 24, 1, 29, 24, 0, 0, 0],
        [2, 21, 32, 1, 19, 30, 0, 0, 0],
    ],
    [
        [1, 135, 26, 0, 0, 0, 0, 0, 0],
        [1, 56, 24, 1, 57, 24, 0, 0, 0],
        [2, 28, 24, 1, 31, 26, 0, 0, 0],
        [2, 22, 32, 1, 21, 32, 0, 0, 0],
    ],
    [
        [1, 153, 28, 0, 0, 0, 0, 0, 0],
        [1, 62, 26, 1, 65, 28, 0, 0, 0],
        [2, 32, 28, 1, 33, 28, 0, 0, 0],
        [3, 17, 26, 1, 22, 30, 0, 0, 0],
    ],
    [
        [1, 86, 16, 1, 85, 16, 0, 0, 0],
        [1, 71, 30, 1, 72, 30, 0, 0, 0],
        [2, 37, 32, 1, 35, 30, 0, 0, 0],
        [3, 20, 30, 1, 21, 32, 0, 0, 0],
    ],
    [
        [1, 94, 18, 1, 95, 18, 0, 0, 0],
        [2, 51, 22, 1, 55, 24, 0, 0, 0],
        [3, 30, 26, 1, 31, 26, 0, 0, 0],
        [4, 18, 28, 1, 17, 24, 0, 0, 0],
    ],
    [
        [1, 104, 20, 1, 105, 20, 0, 0, 0],
        [2, 57, 24, 1, 61, 26, 0, 0, 0],
        [3, 33, 28, 1, 36, 30, 0, 0, 0],
        [4, 20, 30, 1, 19, 30, 0, 0, 0],
    ],
    [
        [1, 115, 22, 1, 114, 22, 0, 0, 0],
        [2, 65, 28, 1, 61, 26, 0, 0, 0],
        [3, 38, 32, 1, 33, 30, 0, 0, 0],
        [5, 19, 28, 1, 14, 24, 0, 0, 0],
    ],
    [
        [1, 126, 24, 1, 125, 24, 0, 0, 0],
        [2, 70, 30, 1, 69, 30, 0, 0, 0],
        [4, 33, 28, 1, 29, 26, 0, 0, 0],
        [5, 20, 30, 1, 19, 30, 0, 0, 0],
    ],
    [
        [1, 136, 26, 1, 137, 26, 0, 0, 0],
        [3, 56, 24, 1, 59, 26, 0, 0, 0],
        [5, 35, 30, 0, 0, 0, 0, 0, 0],
        [6, 18, 28, 1, 21, 28, 0, 0, 0],
    ],
    [
        [1, 148, 28, 1, 149, 28, 0, 0, 0],
        [3, 61, 26, 1, 64, 28, 0, 0, 0],
        [7, 24, 20, 1, 23, 22, 0, 0, 0],
        [6, 20, 30, 1, 21, 32, 0, 0, 0],
    ],
    [
        [3, 107, 20, 0, 0, 0, 0, 0, 0],
        [3, 65, 28, 1, 72, 30, 0, 0, 0],
        [7, 26, 22, 1, 23, 22, 0, 0, 0],
        [7, 19, 28, 1, 20, 32, 0, 0, 0],
    ],
    [
        [3, 115, 22, 0, 0, 0, 0, 0, 0],
        [4, 56, 24, 1, 63, 28, 0, 0, 0],
        [7, 28, 24, 1, 25, 22, 0, 0, 0],
        [8, 18, 28, 1, 21, 22, 0, 0, 0],
    ],
    [
        [2, 116, 22, 1, 122, 24, 0, 0, 0],
        [4, 56, 24, 1, 72, 30, 0, 0, 0],
        [7, 28, 24, 1, 32, 26, 0, 0, 0],
        [8, 18, 28, 1, 24, 30, 0, 0, 0],
    ],
    [
        [3, 127, 24, 0, 0, 0, 0, 0, 0],
        [5, 51, 22, 1, 62, 26, 0, 0, 0],
        [7, 30, 26, 1, 35, 26, 0, 0, 0],
        [8, 20, 30, 1, 21, 32, 0, 0, 0],
    ],
    [
        [2, 135, 26, 1, 137, 26, 0, 0, 0],
        [5, 56, 24, 1, 59, 26, 0, 0, 0],
        [7, 33, 28, 1, 30, 28, 0, 0, 0],
        [11, 16, 24, 1, 19, 26, 0, 0, 0],
    ],
    [
        [3, 105, 20, 1, 121, 22, 0, 0, 0],
        [5, 61, 26, 1, 57, 26, 0, 0, 0],
        [9, 28, 24, 1, 28, 22, 0, 0, 0],
        [10, 19, 28, 1, 18, 30, 0, 0, 0],
    ],
    [
        [2, 157, 30, 1, 150, 28, 0, 0, 0],
        [5, 65, 28, 1, 61, 26, 0, 0, 0],
        [8, 33, 28, 1, 34, 30, 0, 0, 0],
        [10, 19, 28, 2, 15, 26, 0, 0, 0],
    ],
    [
        [3, 126, 24, 1, 115, 22, 0, 0, 0],
        [7, 51, 22, 1, 54, 22, 0, 0, 0],
        [8, 35, 30, 1, 37, 30, 0, 0, 0],
        [15, 15, 22, 1, 10, 22, 0, 0, 0],
    ],
    [
        [4, 105, 20, 1, 103, 20, 0, 0, 0],
        [7, 56, 24, 1, 45, 18, 0, 0, 0],
        [10, 31, 26, 1, 27, 26, 0, 0, 0],
        [10, 17, 26, 3, 20, 28, 1, 21, 28],
    ],
    [
        [3, 139, 26, 1, 137, 28, 0, 0, 0],
        [6, 66, 28, 1, 66, 30, 0, 0, 0],
        [9, 36, 30, 1, 34, 32, 0, 0, 0],
        [13, 19, 28, 1, 17, 32, 0, 0, 0],
    ],
    [
        [6, 84, 16, 1, 82, 16, 0, 0, 0],
        [6, 70, 30, 1, 68, 30, 0, 0, 0],
        [7, 35, 30, 3, 33, 28, 1, 32, 28],
        [13, 20, 30, 1, 20, 28, 0, 0, 0],
    ],
    [
        [5, 105, 20, 1, 94, 18, 0, 0, 0],
        [6, 74, 32, 1, 71, 30, 0, 0, 0],
        [11, 33, 28, 1, 34, 32, 0, 0, 0],
        [13, 19, 28, 3, 16, 26, 0, 0, 0],
    ],
    [
        [4, 127, 24, 1, 126, 24, 0, 0, 0],
        [7, 66, 28, 1, 66, 30, 0, 0, 0],
        [12, 30, 24, 1, 24, 28, 1, 24, 30],
        [15, 19, 28, 1, 17, 32, 0, 0, 0],
    ],
    [
        [7, 84, 16, 1, 78, 16, 0, 0, 0],
        [7, 70, 30, 1, 66, 28, 0, 0, 0],
        [12, 33, 28, 1, 32, 30, 0, 0, 0],
        [14, 21, 32, 1, 24, 28, 0, 0, 0],
    ],
    [
        [5, 117, 22, 1, 117, 24, 0, 0, 0],
        [8, 66, 28, 1, 58, 26, 0, 0, 0],
        [11, 38, 32, 1, 34, 32, 0, 0, 0],
        [15, 20, 30, 2, 17, 26, 0, 0, 0],
    ],
    [
        [4, 148, 28, 1, 146, 28, 0, 0, 0],
        [8, 68, 30, 1, 70, 24, 0, 0, 0],
        [10, 36, 32, 3, 38, 28, 0, 0, 0],
        [16, 19, 28, 3, 16, 26, 0, 0, 0],
    ],
    [
        [4, 126, 24, 2, 135, 26, 0, 0, 0],
        [8, 70, 28, 2, 43, 26, 0, 0, 0],
        [13, 32, 28, 2, 41, 30, 0, 0, 0],
        [17, 19, 28, 3, 15, 26, 0, 0, 0],
    ],
    [
        [5, 136, 26, 1, 132, 24, 0, 0, 0],
        [5, 67, 30, 4, 68, 28, 1, 69, 28],
        [14, 35, 30, 1, 32, 24, 0, 0, 0],
        [18, 18, 26, 3, 16, 28, 1, 14, 28],
    ],
    [
        [3, 142, 26, 3, 141, 28, 0, 0, 0],
        [8, 70, 30, 1, 73, 32, 1, 74, 32],
        [12, 34, 30, 3, 34, 26, 1, 35, 28],
        [18, 21, 32, 1, 27, 30, 0, 0, 0],
    ],
    [
        [5, 116, 22, 2, 103, 20, 1, 102, 20],
        [9, 74, 32, 1, 74, 30, 0, 0, 0],
        [14, 34, 28, 2, 32, 32, 1, 32, 30],
        [19, 21, 32, 1, 25, 26, 0, 0, 0],
    ],
    [
        [7, 116, 22, 1, 117, 22, 0, 0, 0],
        [11, 65, 28, 1, 58, 24, 0, 0, 0],
        [15, 38, 32, 1, 27, 28, 0, 0, 0],
        [20, 20, 30, 1, 20, 32, 1, 21, 32],
    ],
    [
        [6, 136, 26, 1, 130, 24, 0, 0, 0],
        [11, 66, 28, 1, 62, 30, 0, 0, 0],
        [14, 34, 28, 3, 34, 32, 1, 30, 30],
        [18, 20, 30, 3, 20, 28, 2, 15, 26],
    ],
    [
        [5, 105, 20, 2, 115, 22, 2, 116, 22],
        [10, 75, 32, 1, 73, 32, 0, 0, 0],
        [16, 38, 32, 1, 27, 28, 0, 0, 0],
        [22, 19, 28, 2, 16, 30, 1, 19, 30],
    ],
    [
        [6, 147, 28, 1, 146, 28, 0, 0, 0],
        [11, 66, 28, 2, 65, 30, 0, 0, 0],
        [18, 33, 28, 2, 33, 30, 0, 0, 0],
        [22, 21, 32, 1, 28, 30, 0, 0, 0],
    ],
    [
        [6, 116, 22, 3, 125, 24, 0, 0, 0],
        [11, 75, 32, 1, 68, 30, 0, 0, 0],
        [13, 35, 28, 6, 34, 32, 1, 30, 30],
        [23, 21, 32, 1, 26, 30, 0, 0, 0],
    ],
    [
        [7, 105, 20, 4, 95, 18, 0, 0, 0],
        [12, 67, 28, 1, 63, 30, 1, 62, 32],
        [21, 31, 26, 2, 33, 32, 0, 0, 0],
        [23, 21, 32, 2, 24, 30, 0, 0, 0],
    ],
    [
        [10, 116, 22, 0, 0, 0, 0, 0, 0],
        [12, 74, 32, 1, 78, 30, 0, 0, 0],
        [18, 37, 32, 1, 39, 30, 1, 41, 28],
        [25, 21, 32, 1, 27, 28, 0, 0, 0],
    ],
    [
        [5, 126, 24, 4, 115, 22, 1, 114, 22],
        [12, 67, 28, 2, 66, 32, 1, 68, 30],
        [21, 35, 30, 1, 39, 30, 0, 0, 0],
        [26, 21, 32, 1, 28, 28, 0, 0, 0],
    ],
    [
        [9, 126, 24, 1, 117, 22, 0, 0, 0],
        [13, 75, 32, 1, 68, 30, 0, 0, 0],
        [20, 35, 30, 3, 35, 28, 0, 0, 0],
        [27, 21, 32, 1, 28, 30, 0, 0, 0],
    ],
    [
        [9, 126, 24, 1, 137, 26, 0, 0, 0],
        [13, 71, 30, 2, 68, 32, 0, 0, 0],
        [20, 37, 32, 1, 39, 28, 1, 38, 28],
        [24, 20, 32, 5, 25, 28, 0, 0, 0],
    ],
    [
        [8, 147, 28, 1, 141, 28, 0, 0, 0],
        [10, 73, 32, 4, 74, 30, 1, 73, 30],
        [16, 36, 32, 6, 39, 30, 1, 37, 30],
        [27, 21, 32, 3, 20, 26, 0, 0, 0],
    ],
    [
        [9, 137, 26, 1, 135, 26, 0, 0, 0],
        [12, 70, 30, 4, 75, 32, 0, 0, 0],
        [24, 35, 30, 1, 40, 28, 0, 0, 0],
        [23, 20, 32, 8, 24, 30, 0, 0, 0],
    ],
    [
        [14, 95, 18, 1, 86, 18, 0, 0, 0],
        [13, 73, 32, 3, 77, 30, 0, 0, 0],
        [24, 35, 30, 2, 35, 28, 0, 0, 0],
        [26, 21, 32, 5, 21, 30, 1, 23, 30],
    ],
    [
        [9, 147, 28, 1, 142, 28, 0, 0, 0],
        [10, 73, 30, 6, 70, 32, 1, 71, 32],
        [25, 35, 30, 2, 34, 26, 0, 0, 0],
        [29, 21, 32, 4, 22, 30, 0, 0, 0],
    ],
    [
        [11, 126, 24, 1, 131, 24, 0, 0, 0],
        [16, 74, 32, 1, 79, 30, 0, 0, 0],
        [25, 38, 32, 1, 25, 30, 0, 0, 0],
        [33, 21, 32, 1, 28, 28, 0, 0, 0],
    ],
    [
        [14, 105, 20, 1, 99, 18, 0, 0, 0],
        [19, 65, 28, 1, 72, 28, 0, 0, 0],
        [24, 37, 32, 2, 40, 30, 1, 41, 30],
        [31, 21, 32, 4, 24, 32, 0, 0, 0],
    ],
    [
        [10, 147, 28, 1, 151, 28, 0, 0, 0],
        [15, 71, 30, 3, 71, 32, 1, 73, 32],
        [24, 37, 32, 3, 38, 30, 1, 39, 30],
        [36, 19, 30, 3, 29, 26, 0, 0, 0],
    ],
    [
        [15, 105, 20, 1, 99, 18, 0, 0, 0],
        [19, 70, 30, 1, 64, 28, 0, 0, 0],
        [27, 38, 32, 2, 25, 26, 0, 0, 0],
        [38, 20, 30, 2, 18, 28, 0, 0, 0],
    ],
    [
        [14, 105, 20, 1, 113, 22, 1, 114, 22],
        [17, 67, 30, 3, 92, 32, 0, 0, 0],
        [30, 35, 30, 1, 41, 30, 0, 0, 0],
        [36, 21, 32, 1, 26, 30, 1, 27, 30],
    ],
    [
        [11, 146, 28, 1, 146, 26, 0, 0, 0],
        [20, 70, 30, 1, 60, 26, 0, 0, 0],
        [29, 38, 32, 1, 24, 32, 0, 0, 0],
        [40, 20, 30, 2, 17, 26, 0, 0, 0],
    ],
    [
        [3, 137, 26, 1, 136, 26, 10, 126, 24],
        [22, 65, 28, 1, 75, 30, 0, 0, 0],
        [30, 37, 32, 1, 51, 30, 0, 0, 0],
        [42, 20, 30, 1, 21, 30, 0, 0, 0],
    ],
    [
        [12, 126, 24, 2, 118, 22, 1, 116, 22],
        [19, 74, 32, 1, 74, 30, 1, 72, 28],
        [30, 38, 32, 2, 29, 30, 0, 0, 0],
        [39, 20, 32, 2, 37, 26, 1, 38, 26],
    ],
    [
        [12, 126, 24, 3, 136, 26, 0, 0, 0],
        [21, 70, 30, 2, 65, 28, 0, 0, 0],
        [34, 35, 30, 1, 44, 32, 0, 0, 0],
        [42, 20, 30, 2, 19, 28, 2, 18, 28],
    ],
    [
        [12, 126, 24, 3, 117, 22, 1, 116, 22],
        [25, 61, 26, 2, 62, 28, 0, 0, 0],
        [34, 35, 30, 1, 40, 32, 1, 41, 32],
        [45, 20, 30, 1, 20, 32, 1, 21, 32],
    ],
    [
        [15, 105, 20, 2, 115, 22, 2, 116, 22],
        [25, 65, 28, 1, 72, 28, 0, 0, 0],
        [18, 35, 30, 17, 37, 32, 1, 50, 32],
        [42, 20, 30, 6, 19, 28, 1, 15, 28],
    ],
    [
        [19, 105, 20, 1, 101, 20, 0, 0, 0],
        [33, 51, 22, 1, 65, 22, 0, 0, 0],
        [40, 33, 28, 1, 28, 28, 0, 0, 0],
        [49, 20, 30, 1, 18, 28, 0, 0, 0],
    ],
    [
        [18, 105, 20, 2, 117, 22, 0, 0, 0],
        [26, 65, 28, 1, 80, 30, 0, 0, 0],
        [35, 35, 30, 3, 35, 28, 1, 36, 28],
        [52, 18, 28, 2, 38, 30, 0, 0, 0],
    ],
    [
        [26, 84, 16, 0, 0, 0, 0, 0, 0],
        [26, 70, 30, 0, 0, 0, 0, 0, 0],
        [45, 31, 26, 1, 9, 26, 0, 0, 0],
        [52, 20, 30, 0, 0, 0, 0, 0, 0],
    ],
    [
        [16, 126, 24, 1, 114, 22, 1, 115, 22],
        [23, 70, 30, 3, 65, 28, 1, 66, 28],
        [40, 35, 30, 1, 43, 30, 0, 0, 0],
        [46, 20, 30, 7, 19, 28, 1, 16, 28],
    ],
    [
        [19, 116, 22, 1, 105, 22, 0, 0, 0],
        [20, 70, 30, 7, 66, 28, 1, 63, 28],
        [40, 35, 30, 1, 42, 32, 1, 43, 32],
        [54, 20, 30, 1, 19, 30, 0, 0, 0],
    ],
    [
        [17, 126, 24, 2, 115, 22, 0, 0, 0],
        [24, 70, 30, 4, 74, 32, 0, 0, 0],
        [48, 31, 26, 2, 18, 26, 0, 0, 0],
        [54, 19, 28, 6, 15, 26, 1, 14, 26],
    ],
    [
        [29, 84, 16, 0, 0, 0, 0, 0, 0],
        [29, 70, 30, 0, 0, 0, 0, 0, 0],
        [6, 34, 30, 3, 36, 30, 38, 33, 28],
        [58, 20, 30, 0, 0, 0, 0, 0, 0],
    ],
    [
        [16, 147, 28, 1, 149, 28, 0, 0, 0],
        [31, 66, 28, 1, 37, 26, 0, 0, 0],
        [48, 33, 28, 1, 23, 26, 0, 0, 0],
        [53, 20, 30, 6, 19, 28, 1, 17, 28],
    ],
    [
        [20, 115, 22, 2, 134, 24, 0, 0, 0],
        [29, 66, 28, 2, 56, 26, 2, 57, 26],
        [45, 36, 30, 2, 15, 28, 0, 0, 0],
        [59, 20, 30, 2, 21, 32, 0, 0, 0],
    ],
    [
        [17, 147, 28, 1, 134, 26, 0, 0, 0],
        [26, 70, 30, 5, 75, 32, 0, 0, 0],
        [47, 35, 30, 1, 48, 32, 0, 0, 0],
        [64, 18, 28, 2, 33, 30, 1, 35, 30],
    ],
    [
        [22, 115, 22, 1, 133, 24, 0, 0, 0],
        [33, 65, 28, 1, 74, 28, 0, 0, 0],
        [43, 36, 30, 5, 27, 28, 1, 30, 28],
        [57, 20, 30, 5, 21, 32, 1, 24, 32],
    ],
    [
        [18, 136, 26, 2, 142, 26, 0, 0, 0],
        [33, 66, 28, 2, 49, 26, 0, 0, 0],
        [48, 35, 30, 2, 38, 28, 0, 0, 0],
        [64, 20, 30, 1, 20, 32, 0, 0, 0],
    ],
    [
        [19, 126, 24, 2, 135, 26, 1, 136, 26],
        [32, 66, 28, 2, 55, 26, 2, 56, 26],
        [49, 36, 30, 2, 18, 32, 0, 0, 0],
        [65, 18, 28, 5, 27, 30, 1, 29, 30],
    ],
    [
        [20, 137, 26, 1, 130, 26, 0, 0, 0],
        [30, 75, 32, 2, 71, 32, 0, 0, 0],
        [46, 35, 30, 6, 39, 32, 0, 0, 0],
        [3, 12, 30, 70, 19, 28, 0, 0, 0],
    ],
    [
        [20, 147, 28, 0, 0, 0, 0, 0, 0],
        [35, 70, 30, 0, 0, 0, 0, 0, 0],
        [49, 35, 30, 5, 35, 28, 0, 0, 0],
        [70, 20, 30, 0, 0, 0, 0, 0, 0],
    ],
    [
        [21, 136, 26, 1, 155, 28, 0, 0, 0],
        [34, 70, 30, 1, 64, 28, 1, 65, 28],
        [54, 35, 30, 1, 45, 30, 0, 0, 0],
        [68, 20, 30, 3, 18, 28, 1, 19, 28],
    ],
    [
        [19, 126, 24, 5, 115, 22, 1, 114, 22],
        [33, 70, 30, 3, 65, 28, 1, 64, 28],
        [52, 35, 30, 3, 41, 32, 1, 40, 32],
        [67, 20, 30, 5, 21, 32, 1, 24, 32],
    ],
    [
        [2, 150, 28, 21, 136, 26, 0, 0, 0],
        [32, 70, 30, 6, 65, 28, 0, 0, 0],
        [52, 38, 32, 2, 27, 32, 0, 0, 0],
        [73, 20, 30, 2, 22, 32, 0, 0, 0],
    ],
    [
        [21, 126, 24, 4, 136, 26, 0, 0, 0],
        [30, 74, 32, 6, 73, 30, 0, 0, 0],
        [54, 35, 30, 4, 40, 32, 0, 0, 0],
        [75, 20, 30, 1, 20, 28, 0, 0, 0],
    ],
    [
        [30, 105, 20, 1, 114, 22, 0, 0, 0],
        [3, 45, 22, 55, 47, 20, 0, 0, 0],
        [2, 26, 26, 62, 33, 28, 0, 0, 0],
        [79, 18, 28, 4, 33, 30, 0, 0, 0],
    ],
];

const MODULE_K: [u8; 84] = [
    0, 0, 0, 14, 16, 16, 17, 18, 19, 20, 14, 15, 16, 16, 17, 17, 18, 19, 20, 20, 21, 16, 17, 17,
    18, 18, 19, 19, 20, 20, 21, 17, 17, 18, 18, 19, 19, 19, 20, 20, 17, 17, 18, 18, 18, 19, 19, 19,
    17, 17, 18, 18, 18, 18, 19, 19, 19, 17, 17, 18, 18, 18, 18, 19, 19, 17, 17, 17, 18, 18, 18, 18,
    19, 19, 17, 17, 17, 18, 18, 18, 18, 18, 17, 17,
];

const MODULE_R: [u8; 84] = [
    0, 0, 0, 15, 15, 17, 18, 19, 20, 21, 15, 15, 15, 17, 17, 19, 19, 19, 19, 21, 21, 17, 16, 18,
    17, 19, 18, 20, 19, 21, 20, 17, 19, 17, 19, 17, 19, 21, 19, 21, 18, 20, 17, 19, 21, 18, 20, 22,
    17, 19, 15, 17, 19, 21, 17, 19, 21, 18, 20, 15, 17, 19, 21, 16, 18, 17, 19, 21, 15, 17, 19, 21,
    15, 17, 18, 20, 22, 15, 17, 19, 21, 23, 17, 19,
];

const MODULE_M: [u8; 84] = [
    0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 4,
    4, 4, 4, 4, 4, 4, 4, 4, 5, 5, 5, 5, 5, 5, 5, 5, 6, 6, 6, 6, 6, 6, 6, 6, 6, 7, 7, 7, 7, 7, 7, 7,
    7, 8, 8, 8, 8, 8, 8, 8, 8, 8, 9, 9, 9, 9, 9, 9, 9, 9, 10, 10,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_consistent() {
        for v in 1..=84 {
            let total = total_codewords(v);
            for level in 0..4 {
                let sum: usize = batches(v, level).map(|(n, k, p)| n * (k + p)).sum();
                assert_eq!(sum, total, "version {v} level {level}");
                assert!(data_codewords(v, level) < total);
            }
            // Every codeword bit has a data module; at most a few remain over.
            let data = layout(v).iter().filter(|&&m| m == Module::Data).count();
            assert!(data >= total * 8 && data < total * 8 + 8, "version {v}");
        }
        assert_eq!(size(84), 189);
        assert_eq!(data_codewords(1, 0), 21);
    }

    #[test]
    fn function_information() {
        // Version 1 level 1: 21 in the top byte, then level, mask and check.
        let bits = info_bits(1, 0, 0);
        assert_eq!(bits >> 26, 0x15);
        assert_eq!(bits & 0x3F, 0);
        assert_ne!(info_bits(1, 0, 1), bits);
    }

    #[test]
    fn mode_selection() {
        assert_eq!(define_modes(&gb_units(b"1234567890", false)), b"nnnnnnnnnn");
        assert_eq!(define_modes(&gb_units(b"Hello", false)), b"ttttt");
        assert_eq!(define_modes(&gb_units(b"\x80\xff\x80\xff", false)), b"bbbb");
    }

    #[test]
    fn numeric_terminator() {
        // Mode indicator, groups "123" and "4", then the 1020 + 1 terminator.
        let bits = data_bits(&gb_units(b"1234", false), None).unwrap();
        assert_eq!(bits.len(), 4 + 10 + 10 + 10);
    }
}
