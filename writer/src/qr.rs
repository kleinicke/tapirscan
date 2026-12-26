//! QR Code (ISO/IEC 18004), Micro QR and rMQR (ISO/IEC 23941) encoder.
//!
//! Options (see [`crate::Options`]): `ecc` 0-3 = L/M/Q/H (default M), `version`
//! 1-40, `mask` 0-7, `eci`, `gs1` (FNC1 in first position) and
//! `structured_append` (its `id` is the parity byte, 0-255).
//! Segmentation is optimal over numeric, alphanumeric, byte and (with
//! `multibyte` or ECI 20) Kanji modes. Micro QR and rMQR live in `qr_micro.rs`.

use crate::bits::Bits;
use crate::gf::Gf;
use crate::qr_tables::{BLOCKS, ECC as ECC_PER_BLOCK};
use crate::symbol::{BitMatrix, QrInfo, SymbolKind};
use crate::{Encoded, Error, Format, Options, Result, gs1};

#[path = "qr_micro.rs"]
mod micro;

const ALNUM: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";

pub(crate) fn encode(format: Format, data: &[u8], options: &Options) -> Result<Encoded> {
    if data.is_empty() {
        return Err(Error::InvalidData("empty payload".into()));
    }
    let matrix = match format {
        Format::QrCode => qr(data, options, false)?,
        Format::MicroQrCode => micro::micro(data, options)?,
        _ => micro::rmqr(data, options)?,
    };
    Ok((
        SymbolKind::Matrix(matrix),
        String::from_utf8_lossy(data).into_owned(),
    ))
}

fn to_u32(x: usize) -> u32 {
    u32::try_from(x).unwrap_or(u32::MAX)
}

// ---------------------------------------------------------------- segments

/// A run of input units encoded in one mode (0 numeric, 1 alphanumeric, 2
/// byte, 3 Kanji).
pub(crate) struct Seg {
    mode: usize,
    start: usize,
    end: usize,
}

/// Number of alphanumeric characters byte `c` takes; with GS1 data a literal
/// `%` is doubled and the FNC1 separator (0x1D) is a single `%`.
fn alnum_units(c: u8, gs1: bool) -> Option<usize> {
    if gs1 {
        match c {
            b'%' => return Some(2),
            gs1::FNC1 => return Some(1),
            _ => {}
        }
    }
    ALNUM.contains(&c).then_some(1)
}

/// Input units: bytes, or with `kanji` a Shift JIS pair that Kanji mode can
/// carry as one unit `(lead << 8) | trail` (as Zint's full multibyte mode).
pub(crate) fn sjis_units(data: &[u8], kanji: bool) -> Vec<u16> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        let c1 = data[i];
        if let (true, Some(&c2)) = (kanji, data.get(i + 1))
            && matches!(c1, 0x81..=0x9F | 0xE0..=0xEB)
            && (0x40..=0xFC).contains(&c2)
            && c2 != 0x7F
            && (c1 != 0xEB || c2 <= 0xBF)
        {
            out.push(u16::from(c1) << 8 | u16::from(c2));
            i += 2;
        } else {
            out.push(u16::from(c1));
            i += 1;
        }
    }
    out
}

/// The 13-bit Kanji mode value of a Shift JIS pair.
fn kanji_value(sjis: u16) -> u32 {
    let v = u32::from(sjis) - if sjis >= 0xE040 { 0xC140 } else { 0x8140 };
    (v >> 8) * 0xC0 + (v & 0xFF)
}

/// Segments and total bit length of an encoding, when one exists.
type Plan = Option<(Vec<Seg>, usize)>;

/// Header sizes and indicators of the segment modes of one symbol size.
pub(crate) struct Modes {
    /// Bits of the mode indicator.
    pub(crate) indicator_bits: usize,
    /// Mode indicator values for numeric, alphanumeric, byte, Kanji.
    pub(crate) indicator: [u32; 4],
    /// Character-count bits per mode; `None` when the mode does not exist.
    pub(crate) count_bits: [Option<usize>; 4],
}

impl Modes {
    /// Optimal segmentation of `data` and its size in bits (headers included),
    /// or `None` when a character has no mode or a count overflows its field.
    pub(crate) fn plan(&self, data: &[u16], gs1: bool) -> Plan {
        const INF: usize = usize::MAX / 4;
        let n = data.len();
        let header = self
            .count_bits
            .map(|c| c.map(|c| (self.indicator_bits + c) * 6));
        // Costs in sixths of a bit of the best encoding of data[..i] ending in each mode.
        let mut cost = vec![[INF; 4]; n + 1];
        let mut from = vec![[0usize; 4]; n + 1];
        for (i, &unit) in data.iter().enumerate() {
            let width = match u8::try_from(unit) {
                Ok(c) => [
                    c.is_ascii_digit().then_some(20),
                    alnum_units(c, gs1).map(|u| 33 * u),
                    Some(48),
                    None,
                ],
                Err(_) => [None, None, Some(96), Some(78)],
            };
            for m in 0..4 {
                let (Some(h), Some(w)) = (header[m], width[m]) else {
                    continue;
                };
                if i == 0 {
                    cost[1][m] = h + w;
                    from[1][m] = m;
                    continue;
                }
                let (mut best, mut prev) = (INF, m);
                if cost[i][m] < INF {
                    best = cost[i][m] + w;
                }
                for p in (0..4).filter(|&p| p != m && cost[i][p] < INF) {
                    let v = cost[i][p].div_ceil(6) * 6 + h + w;
                    if v < best {
                        (best, prev) = (v, p);
                    }
                }
                cost[i + 1][m] = best;
                from[i + 1][m] = prev;
            }
        }
        let mut m = (0..4)
            .min_by_key(|&m| cost[n][m])
            .filter(|&m| cost[n][m] < INF)?;
        let (mut segs, mut end) = (Vec::new(), n);
        for i in (1..=n).rev() {
            let prev = from[i][m];
            if prev != m || i == 1 {
                segs.push(Seg {
                    mode: m,
                    start: i - 1,
                    end,
                });
                end = i - 1;
                m = prev;
            }
        }
        segs.reverse();
        let mut bits = 0;
        for s in &segs {
            let units = Self::units(data, s, gs1);
            let cc = self.count_bits[s.mode]?;
            if units >> cc != 0 {
                return None;
            }
            bits += self.indicator_bits + cc;
            bits += match s.mode {
                0 => 10 * (units / 3) + [0, 4, 7][units % 3],
                1 => 11 * (units / 2) + 6 * (units % 2),
                2 => 8 * units,
                _ => 13 * units,
            };
        }
        Some((segs, bits))
    }

    /// Character count of a segment: alphanumeric characters, bytes, Kanji.
    fn units(data: &[u16], s: &Seg, gs1: bool) -> usize {
        let units = &data[s.start..s.end];
        match s.mode {
            1 => units
                .iter()
                .map(|&c| u8::try_from(c).map_or(1, |c| alnum_units(c, gs1).unwrap_or(1)))
                .sum(),
            2 => units.iter().map(|&c| 1 + usize::from(c > 0xFF)).sum(),
            _ => units.len(),
        }
    }

    pub(crate) fn write(&self, bits: &mut Bits, data: &[u16], segs: &[Seg], gs1: bool) {
        for s in segs {
            let units = &data[s.start..s.end];
            // Numeric and alphanumeric segments hold single bytes only.
            let bytes: Vec<u8> = units.iter().map(|&c| c.to_le_bytes()[0]).collect();
            bits.push(self.indicator[s.mode], self.indicator_bits);
            let count = Self::units(data, s, gs1);
            bits.push(to_u32(count), self.count_bits[s.mode].unwrap_or(0));
            match s.mode {
                0 => {
                    for chunk in bytes.chunks(3) {
                        let v = chunk
                            .iter()
                            .fold(0u32, |v, &d| v * 10 + u32::from(d - b'0'));
                        bits.push(v, [0, 4, 7, 10][chunk.len()]);
                    }
                }
                1 => {
                    let mut chars = Vec::with_capacity(count);
                    for &c in &bytes {
                        let index = |c: u8| {
                            u32::try_from(ALNUM.iter().position(|&a| a == c).unwrap_or(0))
                                .unwrap_or(0)
                        };
                        match c {
                            b'%' if gs1 => chars.extend([index(b'%'); 2]),
                            gs1::FNC1 if gs1 => chars.push(index(b'%')),
                            _ => chars.push(index(c)),
                        }
                    }
                    for pair in chars.chunks(2) {
                        match *pair {
                            [a, b] => bits.push(a * 45 + b, 11),
                            [a] => bits.push(a, 6),
                            _ => {}
                        }
                    }
                }
                2 => {
                    for &c in units {
                        bits.push(u32::from(c), if c > 0xFF { 16 } else { 8 });
                    }
                }
                _ => {
                    for &c in units {
                        bits.push(kanji_value(c), 13);
                    }
                }
            }
        }
    }
}

/// ECI header: mode indicator (`indicator_bits` wide, value 7) and designator.
pub(crate) fn push_eci(bits: &mut Bits, indicator_bits: usize, eci: u32) -> Result<()> {
    bits.push(7, indicator_bits);
    match eci {
        0..=127 => bits.push(eci, 8),
        128..=16_383 => bits.push(0x8000 | eci, 16),
        16_384..=999_999 => bits.push(0x00C0_0000 | eci, 24),
        _ => return Err(Error::InvalidOption("ECI must be below 1000000".into())),
    }
    Ok(())
}

/// Terminator, padding to a byte boundary and the 0xEC/0x11 pad codewords up
/// to `capacity` bits (a multiple of 8, or 4 more for M1 and M3). Returns
/// `ceil(capacity / 8)` bytes.
pub(crate) fn finish(mut bits: Bits, capacity: usize, terminator: usize) -> Vec<u8> {
    bits.push(0, terminator.min(capacity - bits.len()));
    while !bits.len().is_multiple_of(8) && bits.len() < capacity {
        bits.push(0, 1);
    }
    let mut pad = 0xEC;
    while bits.len() + 8 <= capacity {
        bits.push(pad, 8);
        pad ^= 0xEC ^ 0x11;
    }
    while bits.len() < capacity {
        bits.push(0, 1);
    }
    bits.words(8)
        .into_iter()
        .map(|w| u8::try_from(w).unwrap_or(0))
        .collect()
}

/// Split `data` codewords into `blocks`, append Reed-Solomon codewords and
/// interleave; `total` is the number of codewords of the symbol.
pub(crate) fn interleave(data: &[u8], total: usize, blocks: usize) -> Vec<u8> {
    let ecc_len = (total - data.len()) / blocks;
    let gf = Gf::new(8, 0x11d);
    let short = data.len() / blocks;
    let first_long = blocks - data.len() % blocks;
    let mut at = 0;
    let mut parts = Vec::with_capacity(blocks);
    for i in 0..blocks {
        let len = short + usize::from(i >= first_long);
        let block = &data[at..at + len];
        at += len;
        parts.push((block, gf.encode_u8(block, ecc_len, 0)));
    }
    let mut out = Vec::with_capacity(total);
    for col in 0..=short {
        out.extend(parts.iter().filter_map(|(d, _)| d.get(col)));
    }
    for col in 0..ecc_len {
        out.extend(parts.iter().map(|(_, e)| e[col]));
    }
    out
}

/// Remainder of `value` (`data_bits` wide) times x^`check` modulo `poly`,
/// appended to the value: a BCH codeword.
pub(crate) fn bch(value: u32, data_bits: u32, poly: u32, check: u32) -> u32 {
    let mut rem = value << check;
    for i in (0..data_bits).rev() {
        if (rem >> (i + check)) & 1 == 1 {
            rem ^= poly << i;
        }
    }
    (value << check) | rem
}

// -------------------------------------------------------------------- grid

/// Module grid with the set of function modules (not touched by masking and
/// data placement).
#[derive(Clone)]
pub(crate) struct Grid {
    pub(crate) w: usize,
    pub(crate) h: usize,
    pub(crate) m: Vec<bool>,
    pub(crate) f: Vec<bool>,
}

impl Grid {
    pub(crate) fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            m: vec![false; w * h],
            f: vec![false; w * h],
        }
    }

    pub(crate) fn set(&mut self, x: usize, y: usize, dark: bool) {
        self.m[y * self.w + x] = dark;
        self.f[y * self.w + x] = true;
    }

    pub(crate) fn dark(&self, x: usize, y: usize) -> bool {
        self.m[y * self.w + x]
    }

    /// Put `bits` on the free modules in the two-column zigzag that starts at
    /// column `start` going up and skips column 6 when `skip6` is set.
    pub(crate) fn place(&mut self, bits: &[bool], start: usize, skip6: bool) {
        let mut bits = bits.iter().copied();
        let mut right = start;
        let mut up = true;
        while right >= 1 {
            if skip6 && right == 6 {
                right = 5;
            }
            for k in 0..self.h {
                let y = if up { self.h - 1 - k } else { k };
                for x in [right, right - 1] {
                    let i = y * self.w + x;
                    if !self.f[i] {
                        self.m[i] = bits.next().unwrap_or(false);
                    }
                }
            }
            up = !up;
            right = right.saturating_sub(2);
        }
    }

    /// Invert every non-function module where `pattern(x, y)` holds.
    pub(crate) fn mask(&mut self, pattern: impl Fn(usize, usize) -> bool) {
        for y in 0..self.h {
            for x in 0..self.w {
                if !self.f[y * self.w + x] && pattern(x, y) {
                    self.m[y * self.w + x] ^= true;
                }
            }
        }
    }

    pub(crate) fn into_matrix(self) -> BitMatrix {
        BitMatrix {
            width: self.w,
            height: self.h,
            modules: self.m,
        }
    }
}

/// Codewords as a bit sequence, most significant bit first.
pub(crate) fn codeword_bits(bytes: &[u8]) -> Vec<bool> {
    bytes
        .iter()
        .flat_map(|&b| (0..8).rev().map(move |i| (b >> i) & 1 == 1))
        .collect()
}

// ---------------------------------------------------------------------- QR

fn qr_pattern(mask: u8, x: usize, y: usize) -> bool {
    match mask {
        0 => (x + y).is_multiple_of(2),
        1 => y.is_multiple_of(2),
        2 => x.is_multiple_of(3),
        3 => (x + y).is_multiple_of(3),
        4 => (x / 3 + y / 2).is_multiple_of(2),
        5 => x * y % 2 + x * y % 3 == 0,
        6 => (x * y % 2 + x * y % 3).is_multiple_of(2),
        _ => ((x + y) % 2 + x * y % 3).is_multiple_of(2),
    }
}

/// Alignment pattern centre coordinates of `version`.
fn alignment_positions(version: usize) -> Vec<usize> {
    if version == 1 {
        return Vec::new();
    }
    let n = version / 7 + 2;
    let step = if version == 32 {
        26
    } else {
        (version * 4 + n * 2 + 1) / (n * 2 - 2) * 2
    };
    let mut p = vec![6];
    p.extend((0..n - 1).rev().map(|i| version * 4 + 10 - i * step));
    p
}

/// Data codewords of `version` at level `ecc` (0-3).
fn data_codewords(version: usize, ecc: usize) -> usize {
    let mut raw = (16 * version + 128) * version + 64;
    if version >= 2 {
        let a = version / 7 + 2;
        raw -= (25 * a - 10) * a - 55;
        if version >= 7 {
            raw -= 36;
        }
    }
    raw / 8 - ECC_PER_BLOCK[ecc][version] * BLOCKS[ecc][version]
}

fn qr_modes(version: usize) -> Modes {
    let g = usize::from(version > 9) + usize::from(version > 26);
    Modes {
        indicator_bits: 4,
        indicator: [1, 2, 4, 8],
        count_bits: [
            Some([10, 12, 14][g]),
            Some([9, 11, 13][g]),
            Some([8, 16, 16][g]),
            Some([8, 10, 12][g]),
        ],
    }
}

/// UPNQR: QR in byte mode only (the caller fixes version 15, level M, ECI 4).
pub(crate) fn upnqr(data: &[u8], o: &Options) -> Result<BitMatrix> {
    qr(data, o, true)
}

fn qr(data: &[u8], o: &Options, byte_only: bool) -> Result<BitMatrix> {
    // A logo needs the most error correction, unless the caller chose a level.
    let ecc = usize::from(o.ecc.unwrap_or(if o.logo { 3 } else { 1 }));
    if ecc > 3 {
        return Err(Error::InvalidOption(
            "QR `ecc` must be L, M, Q or H (0-3)".into(),
        ));
    }
    if o.mask.is_some_and(|m| m > 7) {
        return Err(Error::InvalidOption("QR mask must be 0-7".into()));
    }
    let versions = match o.version {
        None => 1..=40,
        Some(v @ 1..=40) => usize::from(v)..=usize::from(v),
        Some(_) => return Err(Error::InvalidOption("QR version must be 1-40".into())),
    };
    let payload = sjis_units(
        &gs1::payload(data, o.gs1)?,
        o.multibyte || o.eci == Some(20),
    );
    let mut prefix = Bits::new();
    if let Some(crate::StructuredAppend { index, count, id }) = o.structured_append {
        if !(2..=16).contains(&count) || index == 0 || index > count {
            return Err(Error::InvalidOption(
                "QR structured append is index 1-16 of 2-16".into(),
            ));
        }
        let Ok(parity) = u8::try_from(id) else {
            return Err(Error::InvalidOption(
                "QR structured append parity (id) is 0-255".into(),
            ));
        };
        prefix.push(3, 4);
        prefix.push(u32::from(index - 1), 4);
        prefix.push(u32::from(count - 1), 4);
        prefix.push(u32::from(parity), 8);
    }
    if o.gs1 {
        prefix.push(5, 4);
    }
    if let Some(eci) = o.eci {
        push_eci(&mut prefix, 4, eci)?;
    }
    let mut plans: [Option<Plan>; 3] = [None, None, None];
    for version in versions {
        let g = usize::from(version > 9) + usize::from(version > 26);
        let mut modes = qr_modes(version);
        if byte_only {
            for mode in [0, 1, 3] {
                modes.count_bits[mode] = None;
            }
        }
        let plan = plans[g].get_or_insert_with(|| modes.plan(&payload, o.gs1));
        let Some((segs, bits)) = plan else { continue };
        let capacity = data_codewords(version, ecc) * 8;
        if prefix.len() + *bits > capacity {
            continue;
        }
        let mut stream = prefix.clone();
        modes.write(&mut stream, &payload, segs, o.gs1);
        let codewords = finish(stream, capacity, 4);
        let blocks = BLOCKS[ecc][version];
        let total = capacity / 8 + ECC_PER_BLOCK[ecc][version] * blocks;
        let all = interleave(&codewords, total, blocks);
        return Ok(qr_matrix(version, ecc, &all, o.mask));
    }
    Err(Error::DataTooLong)
}

fn qr_format_bits(ecc: usize, mask: u8) -> u32 {
    let level = [1, 0, 3, 2][ecc];
    bch(level << 3 | u32::from(mask), 5, 0x537, 10) ^ 0x5412
}

fn draw_format(g: &mut Grid, ecc: usize, mask: u8) {
    let n = g.w;
    let bits = qr_format_bits(ecc, mask);
    let bit = |i: usize| (bits >> i) & 1 == 1;
    for i in 0..6 {
        g.set(8, i, bit(i));
    }
    g.set(8, 7, bit(6));
    g.set(8, 8, bit(7));
    g.set(7, 8, bit(8));
    for i in 9..15 {
        g.set(14 - i, 8, bit(i));
    }
    for i in 0..8 {
        g.set(n - 1 - i, 8, bit(i));
    }
    for i in 8..15 {
        g.set(8, n - 15 + i, bit(i));
    }
    g.set(8, n - 8, true);
}

/// The grid with every function pattern drawn (format information for mask 0)
/// and no codewords.
fn base_grid(version: usize, ecc: usize) -> Grid {
    let n = 17 + 4 * version;
    let mut g = Grid::new(n, n);
    for i in 0..n {
        g.set(6, i, i % 2 == 0);
        g.set(i, 6, i % 2 == 0);
    }
    for (cx, cy) in [(3, 3), (n - 4, 3), (3, n - 4)] {
        for dy in 0..9 {
            for dx in 0..9 {
                let (Some(x), Some(y)) = ((cx + dx).checked_sub(4), (cy + dy).checked_sub(4))
                else {
                    continue;
                };
                if x < n && y < n {
                    let dist = dx.abs_diff(4).max(dy.abs_diff(4));
                    g.set(x, y, dist != 2 && dist != 4);
                }
            }
        }
    }
    for (cx, cy) in alignment_centres(version) {
        for y in cy - 2..=cy + 2 {
            for x in cx - 2..=cx + 2 {
                g.set(x, y, x.abs_diff(cx).max(y.abs_diff(cy)) != 1);
            }
        }
    }
    draw_format(&mut g, ecc, 0);
    if version >= 7 {
        let info = bch(to_u32(version), 6, 0x1F25, 12);
        for i in 0..18 {
            let dark = (info >> i) & 1 == 1;
            let (a, b) = (n - 11 + i % 3, i / 3);
            g.set(a, b, dark);
            g.set(b, a, dark);
        }
    }
    g
}

/// Centres (column, row) of the alignment patterns of `version`: the grid of
/// positions without the three that would overlap a finder pattern.
fn alignment_centres(version: usize) -> Vec<(usize, usize)> {
    let pos = alignment_positions(version);
    let mut out = Vec::new();
    for (i, &cx) in pos.iter().enumerate() {
        for (j, &cy) in pos.iter().enumerate() {
            if (i == 0 && (j == 0 || j + 1 == pos.len())) || (j == 0 && i + 1 == pos.len()) {
                continue;
            }
            out.push((cx, cy));
        }
    }
    out
}

fn qr_matrix(version: usize, ecc: usize, codewords: &[u8], mask: Option<u8>) -> BitMatrix {
    let n = 17 + 4 * version;
    let mut g = base_grid(version, ecc);
    g.place(&codeword_bits(codewords), n - 1, true);
    let candidates = mask.map_or(0..8, |m| m..m + 1);
    let single = candidates.len() == 1;
    let mut best: Option<(usize, Grid)> = None;
    for k in candidates {
        let mut t = g.clone();
        t.mask(|x, y| qr_pattern(k, x, y));
        draw_format(&mut t, ecc, k);
        let score = if single { 0 } else { penalty(&t.m, n) };
        if best.as_ref().is_none_or(|(s, _)| score < *s) {
            best = Some((score, t));
        }
    }
    best.map_or_else(|| g.into_matrix(), |(_, t)| t.into_matrix())
}

/// Version, error-correction level and function-module map of a finished QR
/// Code matrix; `None` if `m` is not one (wrong size or unreadable format
/// information).
pub(crate) fn info(m: &BitMatrix) -> Option<QrInfo> {
    let n = m.width;
    if m.height != n || n < 21 || !(n - 17).is_multiple_of(4) || n > 177 {
        return None;
    }
    let version = (n - 17) / 4;
    // The first copy of the format information, as `draw_format` writes it.
    let at = |i: usize| match i {
        0..=5 => m.get(8, i),
        6 => m.get(8, 7),
        7 => m.get(8, 8),
        8 => m.get(7, 8),
        _ => m.get(14 - i, 8),
    };
    let read = (0..15).fold(0u32, |v, i| v | u32::from(at(i)) << i);
    let ecc = (0..4usize).find(|&e| (0..8).any(|k| qr_format_bits(e, k) == read))?;
    Some(geometry(version, ecc))
}

/// The [`QrInfo`] of `version` (1-40) at level `ecc` (0-3), without a matrix.
pub(crate) fn geometry(version: usize, ecc: usize) -> QrInfo {
    let g = base_grid(version, ecc);
    QrInfo {
        version: u8::try_from(version).expect("QR version is 1-40"),
        ecc: u8::try_from(ecc).expect("QR level is 0-3"),
        function: BitMatrix {
            width: g.w,
            height: g.w,
            modules: g.f,
        },
        alignment: alignment_centres(version),
    }
}

/// Which codeword each module carries and which Reed-Solomon block that
/// codeword belongs to.
pub(crate) struct Placement {
    /// Per module (row-major): the interleaved codeword index, `None` for
    /// function modules and the remainder bits.
    pub(crate) codeword: Vec<Option<usize>>,
    /// Per interleaved codeword: its block.
    pub(crate) block: Vec<usize>,
    /// Blocks of the symbol.
    pub(crate) blocks: usize,
    /// Error-correction codewords per block.
    pub(crate) ec_per_block: usize,
}

/// Codeword placement of `version` at level `ecc` (0-3), following
/// `Grid::place` and `interleave`.
pub(crate) fn placement(version: usize, ecc: usize) -> Placement {
    let g = base_grid(version, ecc);
    let n = g.w;
    let blocks = BLOCKS[ecc][version];
    let ec_per_block = ECC_PER_BLOCK[ecc][version];
    let data = data_codewords(version, ecc);
    let total = data + ec_per_block * blocks;
    let mut codeword = vec![None; n * n];
    let mut k = 0usize;
    let (mut right, mut up) = (n - 1, true);
    while right >= 1 {
        if right == 6 {
            right = 5;
        }
        for row in 0..n {
            let y = if up { n - 1 - row } else { row };
            for x in [right, right - 1] {
                if !g.f[y * n + x] {
                    if k / 8 < total {
                        codeword[y * n + x] = Some(k / 8);
                    }
                    k += 1;
                }
            }
        }
        up = !up;
        right = right.saturating_sub(2);
    }
    // Interleaving order: data columns across the blocks, then the check
    // columns.
    let short = data / blocks;
    let first_long = blocks - data % blocks;
    let mut block = Vec::with_capacity(total);
    for col in 0..=short {
        block.extend((0..blocks).filter(|&b| col < short + usize::from(b >= first_long)));
    }
    for _ in 0..ec_per_block {
        block.extend(0..blocks);
    }
    Placement {
        codeword,
        block,
        blocks,
        ec_per_block,
    }
}

/// Number of codewords (data and check) of `version` at level `ecc`.
pub(crate) fn codeword_count(version: usize, ecc: usize) -> usize {
    data_codewords(version, ecc) + ECC_PER_BLOCK[ecc][version] * BLOCKS[ecc][version]
}

/// Penalty score of the standard (rules N1 to N4).
fn penalty(m: &[bool], n: usize) -> usize {
    let at = |x: usize, y: usize, transposed: bool| {
        if transposed {
            m[x * n + y]
        } else {
            m[y * n + x]
        }
    };
    let mut score = 0;
    for transposed in [false, true] {
        for y in 0..n {
            // N1: runs of five or more.
            let mut run = 1;
            for x in 1..n {
                if at(x, y, transposed) == at(x - 1, y, transposed) {
                    run += 1;
                    if run == 5 {
                        score += 3;
                    } else if run > 5 {
                        score += 1;
                    }
                } else {
                    run = 1;
                }
            }
            // N3: 1:1:3:1:1 finder-like pattern with four light modules on one side;
            // the quiet zone counts as light.
            let line: Vec<bool> = (0..n + 8)
                .map(|x| x >= 4 && x < n + 4 && at(x - 4, y, transposed))
                .collect();
            for w in line.windows(11) {
                let v = w.iter().fold(0u32, |v, &d| v << 1 | u32::from(d));
                if v == 0b101_1101_0000 || v == 0b000_0101_1101 {
                    score += 40;
                }
            }
        }
    }
    // N2: 2x2 blocks of one color.
    for y in 0..n - 1 {
        for x in 0..n - 1 {
            let c = m[y * n + x];
            if c == m[y * n + x + 1] && c == m[(y + 1) * n + x] && c == m[(y + 1) * n + x + 1] {
                score += 3;
            }
        }
    }
    // N4: deviation of the dark proportion from 50 %, in steps of 5 %.
    let dark = m.iter().filter(|&&d| d).count();
    let total = n * n;
    let k = (dark * 100 / total).abs_diff(50) / 5;
    score + k * 10
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_example_01234567() {
        // ISO/IEC 18004 annex I: version 1-M, "01234567".
        let modes = qr_modes(1);
        let (segs, bits) = modes.plan(&sjis_units(b"01234567", false), false).unwrap();
        assert_eq!(bits, 4 + 10 + 27);
        let mut stream = Bits::new();
        modes.write(&mut stream, &sjis_units(b"01234567", false), &segs, false);
        let data = finish(stream, 128, 4);
        assert_eq!(
            data,
            [
                0x10, 0x20, 0x0C, 0x56, 0x61, 0x80, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11,
                0xEC, 0x11
            ]
        );
        let all = interleave(&data, 26, 1);
        assert_eq!(
            all[16..],
            [0xA5, 0x24, 0xD4, 0xC1, 0xED, 0x36, 0xC7, 0x87, 0x2C, 0x55]
        );
    }

    #[test]
    fn format_information() {
        assert_eq!(qr_format_bits(1, 0), 0b101_0100_0001_0010);
        assert_eq!(qr_format_bits(0, 0), 0b111_0111_1100_0100);
        assert_eq!(bch(7, 6, 0x1F25, 12), 0x07C94);
    }

    #[test]
    fn capacities() {
        assert_eq!(data_codewords(1, 1), 16);
        assert_eq!(data_codewords(1, 0), 19);
        assert_eq!(data_codewords(40, 0), 2956);
        assert_eq!(data_codewords(40, 3), 1276);
        assert_eq!(data_codewords(7, 2), 88);
    }

    #[test]
    fn segmentation_switches_modes() {
        let modes = qr_modes(1);
        let (segs, _) = modes
            .plan(&sjis_units(b"abc0123456789012345ABC", false), false)
            .unwrap();
        assert_eq!(segs.iter().map(|s| s.mode).collect::<Vec<_>>(), [2, 0, 1]);
    }

    #[test]
    fn info_reads_back_version_and_level() {
        for (version, ecc) in [(1u8, 0u8), (5, 1), (7, 2), (40, 3)] {
            let o = Options {
                ecc: Some(ecc),
                version: Some(version),
                ..Options::default()
            };
            let m = qr(b"info", &o, false).unwrap();
            let info = info(&m).unwrap();
            assert_eq!((info.version, info.ecc), (version, ecc));
            assert_eq!(info.function.width, m.width);
            // The finder, the timing pattern and the dark module are function modules.
            assert!(info.function.get(0, 0) && info.function.get(6, 6));
            assert!(info.function.get(8, m.width - 8));
        }
        assert!(info(&BitMatrix::new(20, 20)).is_none());
        assert!(info(&BitMatrix::new(21, 21)).is_none());
    }

    #[test]
    fn placement_covers_every_codeword_module() {
        for version in [1usize, 2, 7, 14, 40] {
            for ecc in 0..4 {
                let p = placement(version, ecc);
                let total = codeword_count(version, ecc);
                assert_eq!(p.block.len(), total);
                let mut per_codeword = vec![0usize; total];
                for c in p.codeword.iter().flatten() {
                    per_codeword[*c] += 1;
                }
                assert!(per_codeword.iter().all(|&n| n == 8), "v{version} ecc{ecc}");
                let free = base_grid(version, ecc).f.iter().filter(|&&f| !f).count();
                assert!((total * 8..total * 8 + 8).contains(&free));
                let per_block = (0..p.blocks)
                    .map(|b| p.block.iter().filter(|&&x| x == b).count())
                    .collect::<Vec<_>>();
                assert_eq!(per_block.iter().sum::<usize>(), total);
                assert!(per_block.iter().all(|&n| n >= p.ec_per_block));
            }
        }
    }

    #[test]
    fn smallest_version_is_chosen() {
        let m = qr(b"HELLO WORLD", &Options::default(), false).unwrap();
        assert_eq!(m.width, 21);
        let m = qr(
            b"HELLO WORLD",
            &Options {
                version: Some(5),
                ..Options::default()
            },
            false,
        )
        .unwrap();
        assert_eq!(m.width, 37);
        assert_eq!(
            qr(
                &[b'a'; 3000],
                &Options {
                    ecc: Some(0),
                    ..Options::default()
                },
                false,
            )
            .err(),
            Some(Error::DataTooLong)
        );
    }
}
