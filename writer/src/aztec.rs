//! Aztec Code (ISO/IEC 24778): compact and full-range symbols with the shortest
//! high-level encoding, and the Aztec Rune.
//!
//! The high-level encoder searches all latch/shift/binary-shift sequences with
//! a dominance-pruned state list (the approach of `ZXing`'s `HighLevelEncoder`).
//! Layout: bit stuffing, Reed–Solomon over GF(2^6/8/10/12), the mode message
//! (GF(16)), the bullseye and, for full symbols, the reference grid.

use crate::bits::Bits;
use crate::gf::Gf;
use crate::symbol::{BitMatrix, SymbolKind};
use crate::{Encoded, Error, Options, Result, gs1};

// Character modes, in the order of the latch and shift tables below.
const UPPER: usize = 0;
const LOWER: usize = 1;
const DIGIT: usize = 2;
const MIXED: usize = 3;
const PUNCT: usize = 4;

const PUNCT_CHARS: &[u8] = b"!\"#$%&'()*+,-./:;<=>?[]{}";

/// Code of `ch` in `mode`, 0 when the mode cannot encode it.
fn char_value(mode: usize, ch: u8) -> u32 {
    let ch32 = u32::from(ch);
    match (mode, ch) {
        (UPPER | LOWER | MIXED | DIGIT, b' ') | (PUNCT, b'\r') => 1,
        (UPPER, b'A'..=b'Z') => ch32 - u32::from(b'A') + 2,
        (LOWER, b'a'..=b'z') => ch32 - u32::from(b'a') + 2,
        (DIGIT, b'0'..=b'9') => ch32 - u32::from(b'0') + 2,
        (DIGIT, b',') => 12,
        (DIGIT, b'.') => 13,
        (MIXED, 1..=13) => ch32 + 1,
        (MIXED, 27..=31) => ch32 - 12,
        (MIXED, b'@') => 20,
        (MIXED, b'\\') => 21,
        (MIXED, b'^') => 22,
        (MIXED, b'_') => 23,
        (MIXED, b'`') => 24,
        (MIXED, b'|') => 25,
        (MIXED, b'~') => 26,
        (MIXED, 127) => 27,
        (PUNCT, _) => PUNCT_CHARS
            .iter()
            .position(|&c| c == ch)
            .map_or(0, |p| u32::try_from(p).map_or(0, |p| p + 6)),
        _ => 0,
    }
}

/// Latch sequence from one mode to another: `(bits << 16) | value`.
const LATCH: [[u32; 5]; 5] = [
    // from UPPER: to UPPER, LOWER, DIGIT, MIXED, PUNCT
    [
        0,
        (5 << 16) + 28,
        (5 << 16) + 30,
        (5 << 16) + 29,
        (10 << 16) + (29 << 5) + 30,
    ],
    // from LOWER
    [
        (9 << 16) + (30 << 4) + 14,
        0,
        (5 << 16) + 30,
        (5 << 16) + 29,
        (10 << 16) + (29 << 5) + 30,
    ],
    // from DIGIT
    [
        (4 << 16) + 14,
        (9 << 16) + (14 << 5) + 28,
        0,
        (9 << 16) + (14 << 5) + 29,
        (14 << 16) + (14 << 10) + (29 << 5) + 30,
    ],
    // from MIXED
    [
        (5 << 16) + 29,
        (5 << 16) + 28,
        (10 << 16) + (29 << 5) + 30,
        0,
        (5 << 16) + 30,
    ],
    // from PUNCT
    [
        (5 << 16) + 31,
        (10 << 16) + (31 << 5) + 28,
        (10 << 16) + (31 << 5) + 30,
        (10 << 16) + (31 << 5) + 29,
        0,
    ],
];

/// Single-character shift code from `from` into `to`, if one exists.
fn shift_code(from: usize, to: usize) -> Option<u32> {
    match (from, to) {
        (PUNCT, _) => None,
        (_, PUNCT) => Some(0),
        (LOWER, UPPER) => Some(28),
        (DIGIT, UPPER) => Some(15),
        _ => None,
    }
}

/// A token in the arena: a fixed-width code or a run of binary-shift bytes.
#[derive(Clone, Copy)]
struct Token {
    prev: u32,
    /// Value, or start index of the binary run.
    a: u32,
    /// Bit count, or byte count of the binary run.
    b: u32,
    binary: bool,
}

const NONE: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct State {
    mode: usize,
    token: u32,
    binary: usize,
    bits: usize,
}

struct HighLevel<'a> {
    text: &'a [u8],
    gs1: bool,
    arena: Vec<Token>,
}

impl HighLevel<'_> {
    fn push(&mut self, prev: u32, a: u32, b: u32) -> u32 {
        self.arena.push(Token {
            prev,
            a,
            b,
            binary: false,
        });
        u32::try_from(self.arena.len() - 1).unwrap_or(NONE)
    }

    fn end_binary(&mut self, s: State, index: usize) -> State {
        if s.binary == 0 {
            return s;
        }
        self.arena.push(Token {
            prev: s.token,
            a: u32::try_from(index - s.binary).unwrap_or(0),
            b: u32::try_from(s.binary).unwrap_or(0),
            binary: true,
        });
        State {
            token: u32::try_from(self.arena.len() - 1).unwrap_or(NONE),
            binary: 0,
            ..s
        }
    }

    fn latch_and_append(&mut self, s: State, mode: usize, value: u32) -> State {
        let (mut bits, mut token) = (s.bits, s.token);
        if mode != s.mode {
            let l = LATCH[s.mode][mode];
            token = self.push(token, l & 0xffff, l >> 16);
            bits += (l >> 16) as usize;
        }
        let n = if mode == DIGIT { 4 } else { 5 };
        token = self.push(token, value, n);
        State {
            mode,
            token,
            binary: 0,
            bits: bits + n as usize,
        }
    }

    fn shift_and_append(&mut self, s: State, mode: usize, value: u32) -> State {
        let n = if s.mode == DIGIT { 4 } else { 5 };
        let mut token = self.push(s.token, shift_code(s.mode, mode).unwrap_or(0), n);
        token = self.push(token, value, 5);
        State {
            token,
            binary: 0,
            bits: s.bits + n as usize + 5,
            ..s
        }
    }

    fn add_binary(&mut self, s: State, index: usize) -> State {
        let (mut token, mut mode, mut bits) = (s.token, s.mode, s.bits);
        if mode == PUNCT || mode == DIGIT {
            let l = LATCH[mode][UPPER];
            token = self.push(token, l & 0xffff, l >> 16);
            bits += (l >> 16) as usize;
            mode = UPPER;
        }
        let delta = match s.binary {
            0 | 31 => 18,
            62 => 9,
            _ => 8,
        };
        let r = State {
            mode,
            token,
            binary: s.binary + 1,
            bits: bits + delta,
        };
        if r.binary == 2047 + 31 {
            self.end_binary(r, index + 1)
        } else {
            r
        }
    }

    fn update_char(&mut self, s: State, index: usize, out: &mut Vec<State>) {
        let ch = self.text[index];
        if self.gs1 && ch == gs1::FNC1 {
            // FLG(0) lives in the Punct table: a latch or a shift, then the
            // 3-bit digit count 0.
            let base = self.end_binary(s, index);
            let l = self.latch_and_append(base, PUNCT, 0);
            out.push(self.fnc_tail(l));
            if s.mode != PUNCT {
                let sh = self.shift_and_append(base, PUNCT, 0);
                out.push(self.fnc_tail(sh));
            }
            return;
        }
        let in_current = char_value(s.mode, ch) > 0;
        let mut base: Option<State> = None;
        for mode in [UPPER, LOWER, DIGIT, MIXED, PUNCT] {
            let v = char_value(mode, ch);
            if v == 0 {
                continue;
            }
            let b = *base.get_or_insert_with(|| self.end_binary(s, index));
            if !in_current || mode == s.mode || mode == DIGIT {
                out.push(self.latch_and_append(b, mode, v));
            }
            if !in_current && shift_code(s.mode, mode).is_some() {
                out.push(self.shift_and_append(b, mode, v));
            }
        }
        if s.binary > 0 || !in_current {
            out.push(self.add_binary(s, index));
        }
    }

    fn fnc_tail(&mut self, mut s: State) -> State {
        s.token = self.push(s.token, 0, 3);
        s.bits += 3;
        s
    }

    fn update_pair(&mut self, s: State, index: usize, code: u32, out: &mut Vec<State>) {
        let base = self.end_binary(s, index);
        out.push(self.latch_and_append(base, PUNCT, code));
        if s.mode != PUNCT {
            out.push(self.shift_and_append(base, PUNCT, code));
        }
        if code == 3 || code == 4 {
            // Both characters exist in Digit: sometimes cheaper as two digit-table codes.
            let first = self.latch_and_append(base, DIGIT, 16 - code);
            out.push(self.latch_and_append(first, DIGIT, 1));
        }
        if s.binary > 0 {
            let one = self.add_binary(s, index);
            out.push(self.add_binary(one, index + 1));
        }
    }

    fn binary_cost(s: State) -> usize {
        match s.binary {
            0 => 0,
            1..=31 => 10,
            32..=62 => 20,
            _ => 21,
        }
    }

    fn better_or_equal(a: State, b: State) -> bool {
        let mut n = a.bits + (LATCH[a.mode][b.mode] >> 16) as usize;
        if a.binary < b.binary {
            n += Self::binary_cost(b) - Self::binary_cost(a);
        } else if a.binary > b.binary && b.binary > 0 {
            n += 10;
        }
        n <= b.bits
    }

    /// Keeps the states of `produced` that no other state beats, in `result`.
    fn simplify(produced: &[State], result: &mut Vec<State>) {
        result.clear();
        for &new in produced {
            let mut add = true;
            let mut i = 0;
            while i < result.len() {
                let old = result[i];
                if Self::better_or_equal(old, new) {
                    add = false;
                    break;
                }
                if Self::better_or_equal(new, old) {
                    result.remove(i);
                } else {
                    i += 1;
                }
            }
            if add {
                result.push(new);
            }
        }
    }

    /// Run the search from `start`; returns the token chain's bits.
    fn run(&mut self, start: State, out: &mut Bits) {
        let text = self.text;
        let mut states = vec![start];
        let mut produced = Vec::new();
        let mut index = 0;
        while index < text.len() {
            let next = text.get(index + 1).copied();
            let pair = match text[index] {
                b'\r' if next == Some(b'\n') => 2,
                b'.' if next == Some(b' ') => 3,
                b',' if next == Some(b' ') => 4,
                b':' if next == Some(b' ') => 5,
                _ => 0,
            };
            produced.clear();
            for &s in &states {
                if pair > 0 {
                    self.update_pair(s, index, pair, &mut produced);
                } else {
                    self.update_char(s, index, &mut produced);
                }
            }
            if pair > 0 {
                index += 1;
            }
            index += 1;
            Self::simplify(&produced, &mut states);
        }
        let best = states
            .iter()
            .copied()
            .min_by_key(|s| s.bits)
            .unwrap_or(start);
        let best = self.end_binary(best, text.len());
        self.emit(best.token, out);
    }

    fn emit(&self, mut at: u32, out: &mut Bits) {
        let mut chain = Vec::new();
        while at != NONE {
            chain.push(self.arena[at as usize]);
            at = self.arena[at as usize].prev;
        }
        for t in chain.iter().rev() {
            if t.binary {
                let (start, count) = (t.a as usize, t.b as usize);
                for i in 0..count {
                    if i == 0 || (i == 31 && count <= 62) {
                        out.push(31, 5);
                        if count > 62 {
                            out.push(t.b - 31, 16);
                        } else if i == 0 {
                            out.push(t.b.min(31), 5);
                        } else {
                            out.push(t.b - 31, 5);
                        }
                    }
                    out.push(u32::from(self.text[start + i]), 8);
                }
            } else {
                out.push(t.a, t.b as usize);
            }
        }
    }
}

/// FLG(n) written from Upper mode (P/S, FLG, digit count, digits).
fn flg_tokens(he: &mut HighLevel, mut token: u32, bits: &mut usize, eci: u32) -> u32 {
    let digits = eci.to_string();
    token = he.push(token, 0, 5);
    token = he.push(token, 0, 5);
    token = he.push(token, u32::try_from(digits.len()).unwrap_or(0), 3);
    for d in digits.bytes() {
        token = he.push(token, u32::from(d - b'0') + 2, 4);
    }
    *bits += 13 + 4 * digits.len();
    token
}

fn high_level(text: &[u8], o: &Options, sa: bool, flg0: bool) -> Bits {
    let mut he = HighLevel {
        text,
        gs1: o.gs1,
        arena: Vec::with_capacity(text.len() * 16 + 64),
    };
    let (mut token, mut bits) = (NONE, 0usize);
    if sa {
        // Upper -> Mixed latch, Mixed -> Upper latch: the structured append marker.
        token = he.push(token, 29, 5);
        token = he.push(token, 29, 5);
        bits += 10;
    }
    if flg0 {
        token = he.push(token, 0, 5);
        token = he.push(token, 0, 5);
        token = he.push(token, 0, 3);
        bits += 13;
    }
    if let Some(eci) = o.eci {
        token = flg_tokens(&mut he, token, &mut bits, eci);
    }
    let mut out = Bits::new();
    he.run(
        State {
            mode: UPPER,
            token,
            binary: 0,
            bits,
        },
        &mut out,
    );
    out
}

fn word_size(layers: usize) -> usize {
    match layers {
        1..=2 => 6,
        3..=8 => 8,
        9..=22 => 10,
        _ => 12,
    }
}

fn poly(ws: usize) -> u32 {
    match ws {
        4 => 0x13,
        6 => 0x43,
        8 => 0x12d,
        10 => 0x409,
        _ => 0x1069,
    }
}

fn total_bits(layers: usize, compact: bool) -> usize {
    ((if compact { 88 } else { 112 }) + 16 * layers) * layers
}

/// Insert the complementary bit after every run of `ws - 1` equal bits and pad
/// the last word with ones.
fn stuff(bits: &Bits, ws: usize) -> Bits {
    let n = bits.len();
    let mask = (1u32 << ws) - 2;
    let mut out = Bits {
        bits: Vec::with_capacity(n + n / ws + ws),
    };
    let mut i = 0;
    while i < n {
        let mut word = 0u32;
        for j in 0..ws {
            if i + j >= n || bits.bits[i + j] {
                word |= 1 << (ws - 1 - j);
            }
        }
        if word & mask == mask {
            out.push(word & mask, ws);
            i += ws - 1;
        } else if word & mask == 0 {
            out.push(word | 1, ws);
            i += ws - 1;
        } else {
            out.push(word, ws);
            i += ws;
        }
    }
    out
}

fn mode_message(info: u32, info_bits: usize, check: usize) -> Bits {
    let gf = Gf::new(4, 0x13);
    let data_words = info_bits / 4;
    let words: Vec<u16> = (0..data_words)
        .map(|i| u16::try_from((info >> (4 * (data_words - 1 - i))) & 15).unwrap_or(0))
        .collect();
    let mut all = words.clone();
    all.extend(gf.encode(&words, check, 1));
    let mut bits = Bits::new();
    for w in all {
        bits.push(u32::from(w), 4);
    }
    bits
}

fn draw_bullseye(m: &mut BitMatrix, center: usize, size: usize) {
    for i in (0..size).step_by(2) {
        for j in center - i..=center + i {
            m.set(j, center - i, true);
            m.set(j, center + i, true);
            m.set(center - i, j, true);
            m.set(center + i, j, true);
        }
    }
    // Orientation marks.
    m.set(center - size, center - size, true);
    m.set(center - size + 1, center - size, true);
    m.set(center - size, center - size + 1, true);
    m.set(center + size, center - size, true);
    m.set(center + size, center - size + 1, true);
    m.set(center + size, center + size - 1, true);
}

fn draw_mode_message(m: &mut BitMatrix, compact: bool, size: usize, msg: &Bits) {
    let center = size / 2;
    let get = |i: usize| msg.bits[i];
    if compact {
        for i in 0..7 {
            let off = center - 3 + i;
            m.set(off, center - 5, get(i));
            m.set(center + 5, off, get(i + 7));
            m.set(off, center + 5, get(20 - i));
            m.set(center - 5, off, get(27 - i));
        }
    } else {
        for i in 0..10 {
            let off = center - 5 + i + i / 5;
            m.set(off, center - 7, get(i));
            m.set(center + 7, off, get(i + 10));
            m.set(off, center + 7, get(29 - i));
            m.set(center - 7, off, get(39 - i));
        }
    }
}

/// Aztec Rune: a value 0-255 in the mode message of an 11x11 compact core.
fn rune(data: &[u8]) -> Result<Encoded> {
    let text = crate::ascii(data, "Aztec Rune")?;
    let value = (!text.is_empty() && text.len() <= 3 && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse::<u32>().ok())
        .flatten()
        .filter(|&v| v <= 255)
        .ok_or_else(|| Error::InvalidData("Aztec Rune carries a number 0-255".into()))?;
    let mut msg = mode_message(value, 8, 5);
    // The rune message is XORed with the alternating pattern 1010 per word.
    for (i, b) in msg.bits.iter_mut().enumerate() {
        *b ^= i % 2 == 0;
    }
    let mut m = BitMatrix::new(11, 11);
    draw_mode_message(&mut m, true, 11, &msg);
    draw_bullseye(&mut m, 5, 5);
    Ok((SymbolKind::Matrix(m), format!("{value:03}")))
}

/// Symbol sizes to try, in order of preference.
fn candidates(o: &Options) -> Result<Vec<(bool, usize)>> {
    let full = |range: std::ops::RangeInclusive<usize>| range.map(|l| (false, l));
    Ok(match (o.compact, o.version) {
        (_, Some(0)) => {
            return Err(Error::InvalidOption(
                "Aztec layers must be 1-32 (0 is the rune with compact set)".into(),
            ));
        }
        (c, Some(v)) => {
            let v = usize::from(v);
            if v > 32 || (c == Some(true) && v > 4) {
                return Err(Error::InvalidOption(format!(
                    "Aztec {} symbols have 1-{} layers",
                    if c == Some(true) { "compact" } else { "full" },
                    if c == Some(true) { 4 } else { 32 }
                )));
            }
            match c {
                Some(true) => vec![(true, v)],
                None if v <= 4 => vec![(true, v), (false, v)],
                Some(false) | None => vec![(false, v)],
            }
        }
        (Some(true), None) => (1..=4).map(|l| (true, l)).collect(),
        (Some(false), None) => full(1..=32).collect(),
        (None, None) => (1..=4).map(|l| (true, l)).chain(full(4..=32)).collect(),
    })
}

fn structured_header(o: &Options) -> Result<Vec<u8>> {
    let Some((index, count, id)) = o.structured_append else {
        return Ok(Vec::new());
    };
    if !(2..=26).contains(&count) || index == 0 || index > count {
        return Err(Error::InvalidOption(
            "Aztec structured append needs 2-26 symbols and an index within them".into(),
        ));
    }
    let mut h = Vec::new();
    if id != 0 {
        h.extend_from_slice(format!(" {id} ").as_bytes());
    }
    h.push(b'A' + index - 1);
    h.push(b'A' + count - 1);
    Ok(h)
}

pub(crate) fn encode(data: &[u8], o: &Options) -> Result<Encoded> {
    if o.compact == Some(true) && o.version == Some(0) {
        return rune(data);
    }
    let ecc = usize::from(o.ecc.unwrap_or(23));
    if ecc > 100 {
        return Err(Error::InvalidOption("Aztec ecc is a percentage".into()));
    }
    if o.eci.is_some_and(|e| e > 999_999) {
        return Err(Error::InvalidOption("ECI must be 0-999999".into()));
    }
    let candidates = candidates(o)?;
    let header = structured_header(o)?;
    let payload = if o.gs1 {
        gs1::parse(data)?
    } else {
        data.to_vec()
    };
    if payload.is_empty() {
        return Err(Error::InvalidData("Aztec needs at least one byte".into()));
    }
    let mut text = header.clone();
    text.extend_from_slice(&payload);
    let bits = high_level(&text, o, !header.is_empty(), o.gs1);

    let mut stuffed: Option<(usize, Bits)> = None;
    let mut chosen = None;
    let mut fits_without_init = false;
    for (compact, layers) in candidates {
        let ws = word_size(layers);
        if stuffed.as_ref().is_none_or(|(w, _)| *w != ws) {
            stuffed = Some((ws, stuff(&bits, ws)));
        }
        let Some((_, sb)) = &stuffed else { continue };
        let total_words = total_bits(layers, compact) / ws;
        let data_words = sb.len() / ws;
        // At least 3 check words plus the requested share of the capacity.
        let needed = 3 + total_words * ecc / 100;
        if data_words + needed > total_words || data_words > if compact { 64 } else { 2048 } {
            continue;
        }
        let flag = if compact { 32 } else { 1024 };
        if o.reader_init && total_words > flag {
            fits_without_init = true;
            continue;
        }
        chosen = Some((compact, layers, ws, total_words, data_words));
        break;
    }
    let Some((compact, layers, ws, total_words, data_words)) = chosen else {
        return Err(if fits_without_init {
            Error::InvalidOption("Aztec reader initialization needs a smaller symbol".into())
        } else {
            Error::DataTooLong
        });
    };
    let sb = stuffed.map(|(_, b)| b).unwrap_or_default();
    let mut words: Vec<u16> = sb
        .words(ws)
        .into_iter()
        .map(|w| u16::try_from(w).unwrap_or(0))
        .collect();
    let gf = Gf::new(u32::try_from(ws).unwrap_or(6), poly(ws));
    words.extend(gf.encode(&words, total_words - data_words, 1));
    let start_pad = total_bits(layers, compact) % ws;
    let mut message = Bits::new();
    message.push(0, start_pad);
    for &w in &words {
        message.push(u32::from(w), ws);
    }

    let count_flag = u32::from(o.reader_init) << if compact { 5 } else { 10 };
    let count = u32::try_from(data_words - 1).unwrap_or(0) | count_flag;
    let layer_field = u32::try_from(layers - 1).unwrap_or(0);
    let mode = if compact {
        mode_message((layer_field << 6) | count, 8, 5)
    } else {
        mode_message((layer_field << 11) | count, 16, 6)
    };
    let matrix = draw(compact, layers, &message, &mode);
    Ok((
        SymbolKind::Matrix(matrix),
        String::from_utf8_lossy(data).into_owned(),
    ))
}

fn draw(compact: bool, layers: usize, message: &Bits, mode: &Bits) -> BitMatrix {
    let base = layers * 4 + if compact { 11 } else { 14 };
    let (size, map): (usize, Vec<usize>) = if compact {
        (base, (0..base).collect())
    } else {
        let size = base + 1 + 2 * ((base / 2 - 1) / 15);
        let mut map = vec![0; base];
        let (orig, center) = (base / 2, size / 2);
        for i in 0..orig {
            let off = i + i / 15;
            map[orig - i - 1] = center - off - 1;
            map[orig + i] = center + off + 1;
        }
        (size, map)
    };
    let mut m = BitMatrix::new(size, size);
    let mut row_offset = 0;
    for i in 0..layers {
        let row = (layers - i) * 4 + if compact { 9 } else { 12 };
        for j in 0..row {
            let col = j * 2;
            for k in 0..2 {
                let at = |q: usize| message.bits[row_offset + row * q + col + k];
                m.set(map[i * 2 + k], map[i * 2 + j], at(0));
                m.set(map[i * 2 + j], map[base - 1 - i * 2 - k], at(2));
                m.set(map[base - 1 - i * 2 - k], map[base - 1 - i * 2 - j], at(4));
                m.set(map[base - 1 - i * 2 - j], map[i * 2 + k], at(6));
            }
        }
        row_offset += row * 8;
    }
    draw_mode_message(&mut m, compact, size, mode);
    if compact {
        draw_bullseye(&mut m, size / 2, 5);
    } else {
        draw_bullseye(&mut m, size / 2, 7);
        let (mut i, mut j) = (0, 0);
        while i < base / 2 {
            for k in ((size / 2) & 1..size).step_by(2) {
                m.set(size / 2 - j, k, true);
                m.set(size / 2 + j, k, true);
                m.set(k, size / 2 - j, true);
                m.set(k, size / 2 + j, true);
            }
            i += 15;
            j += 16;
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacities_match_the_specification() {
        assert_eq!(total_bits(1, true), 104);
        assert_eq!(total_bits(4, true), 608);
        assert_eq!(total_bits(1, false), 128);
        assert_eq!(total_bits(32, false), 19968);
        assert_eq!(word_size(2), 6);
        assert_eq!(word_size(8), 8);
        assert_eq!(word_size(22), 10);
        assert_eq!(word_size(23), 12);
    }

    #[test]
    fn upper_letter_is_one_five_bit_code() {
        let bits = high_level(b"A", &Options::default(), false, false);
        assert_eq!(bits.bits, [false, false, false, true, false]);
    }

    #[test]
    fn stuffing_breaks_runs_and_pads_with_ones() {
        let mut bits = Bits::new();
        bits.push(0, 5);
        let out = stuff(&bits, 6);
        // 00000 + padding 1 gives 000001, which has no uniform run to break.
        assert_eq!(out.words(6), [1]);
        let mut ones = Bits::new();
        ones.push(0b11111, 5);
        // 11111 padded with a one would be all ones: a zero is inserted.
        assert_eq!(stuff(&ones, 6).words(6), [0b11_1110]);
    }

    #[test]
    fn rune_reports_a_three_digit_number() {
        let enc = rune(b"42").unwrap();
        assert_eq!(enc.1, "042");
        assert!(rune(b"256").is_err());
    }
}
