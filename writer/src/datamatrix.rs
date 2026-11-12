//! Data Matrix ECC 200 (ISO/IEC 16022, ISO/IEC 21471 for the rectangular
//! extended sizes).
//!
//! The encodation is a minimal-codeword search: a dynamic program over the
//! position in the data and the current encodation (ASCII, C40, Text, X12,
//! EDIFACT) with the number of pending values of the open triplet or group;
//! Base 256 runs are edges of the same graph. The search does not depend on the
//! symbol size; the end-of-data rules (unlatch omitted when the symbol is full,
//! padded final triplet, ASCII tail in the last codewords) are evaluated for
//! each candidate size, smallest first.

use crate::gf::Gf;
use crate::gs1;
use crate::symbol::{BitMatrix, SymbolKind};
use crate::{Encoded, Error, Options, Result, Shape};

/// (rows, columns, data codewords, check codewords, blocks).
type Row = (u16, u16, u16, u16, u8);

const SQUARE: [Row; 24] = [
    (10, 10, 3, 5, 1),
    (12, 12, 5, 7, 1),
    (14, 14, 8, 10, 1),
    (16, 16, 12, 12, 1),
    (18, 18, 18, 14, 1),
    (20, 20, 22, 18, 1),
    (22, 22, 30, 20, 1),
    (24, 24, 36, 24, 1),
    (26, 26, 44, 28, 1),
    (32, 32, 62, 36, 1),
    (36, 36, 86, 42, 1),
    (40, 40, 114, 48, 1),
    (44, 44, 144, 56, 1),
    (48, 48, 174, 68, 1),
    (52, 52, 204, 84, 2),
    (64, 64, 280, 112, 2),
    (72, 72, 368, 144, 4),
    (80, 80, 456, 192, 4),
    (88, 88, 576, 224, 4),
    (96, 96, 696, 272, 4),
    (104, 104, 816, 336, 6),
    (120, 120, 1050, 408, 6),
    (132, 132, 1304, 496, 8),
    (144, 144, 1558, 620, 10),
];

const RECT: [Row; 6] = [
    (8, 18, 5, 7, 1),
    (8, 32, 10, 11, 1),
    (12, 26, 16, 14, 1),
    (12, 36, 22, 18, 1),
    (16, 36, 32, 24, 1),
    (16, 48, 49, 28, 1),
];

const DMRE: [Row; 18] = [
    (8, 48, 18, 15, 1),
    (8, 64, 24, 18, 1),
    (8, 80, 32, 22, 1),
    (8, 96, 38, 28, 1),
    (8, 120, 49, 32, 1),
    (8, 144, 63, 36, 1),
    (12, 64, 43, 27, 1),
    (12, 88, 64, 36, 1),
    (16, 64, 62, 36, 1),
    (20, 36, 44, 28, 1),
    (20, 44, 56, 34, 1),
    (20, 64, 84, 42, 1),
    (22, 48, 72, 38, 1),
    (24, 48, 80, 41, 1),
    (24, 64, 108, 46, 1),
    (26, 40, 70, 38, 1),
    (26, 48, 90, 42, 1),
    (26, 64, 118, 50, 1),
];

/// All sizes: squares, rectangles, then the extended rectangles.
fn table() -> Vec<Row> {
    let mut v = Vec::with_capacity(48);
    v.extend(SQUARE);
    v.extend(RECT);
    v.extend(DMRE);
    v
}

pub(crate) fn sizes() -> Vec<(u16, u16)> {
    table().iter().map(|r| (r.0, r.1)).collect()
}

// Codeword values.
const PAD: u8 = 129;
const LATCH_C40: u8 = 230;
const LATCH_BASE256: u8 = 231;
const FNC1: u8 = 232;
const STRUCTURED_APPEND: u8 = 233;
const READER_INIT: u8 = 234;
const UPPER_SHIFT: u8 = 235;
const MACRO_05: u8 = 236;
const MACRO_06: u8 = 237;
const LATCH_X12: u8 = 238;
const LATCH_TEXT: u8 = 239;
const LATCH_EDIFACT: u8 = 240;
const ECI: u8 = 241;
const UNLATCH: u8 = 254;

/// Largest payload that can still fit the biggest symbol (all digits).
const MAX_CHARS: usize = 3200;

pub(crate) fn encode(data: &[u8], o: &Options) -> Result<Encoded> {
    let (index, codewords) = plan(data, o)?;
    let row = table()[index];
    let text = String::from_utf8_lossy(data).into_owned();
    Ok((SymbolKind::Matrix(build(row, &codewords)), text))
}

/// Chosen size index and the complete data codewords (padded) for `data`.
fn plan(data: &[u8], o: &Options) -> Result<(usize, Vec<u8>)> {
    if data.is_empty() {
        return Err(Error::InvalidData("Data Matrix needs data".into()));
    }
    let table = table();
    let candidates = candidates(&table, o)?;
    let mut payload = if o.gs1 {
        gs1::parse(data)?
    } else {
        data.to_vec()
    };
    let mut prefix = Vec::new();
    if let Some((index, count, id)) = o.structured_append {
        if o.reader_init {
            return Err(Error::InvalidOption(
                "structured append and reader initialization cannot be combined".into(),
            ));
        }
        if !(2..=16).contains(&count) || index == 0 || index > count || id > 64515 {
            return Err(Error::InvalidOption(
                "structured append needs 1 <= index <= count <= 16 (count >= 2) and an id of 0-64515"
                    .into(),
            ));
        }
        let sequence = ((index - 1) << 4) | (17 - count);
        let id1 = u8::try_from(id / 254 + 1).unwrap_or(1);
        let id2 = u8::try_from(id % 254 + 1).unwrap_or(1);
        prefix.extend([STRUCTURED_APPEND, sequence, id1, id2]);
    } else if o.reader_init {
        prefix.push(READER_INIT);
    }
    if o.gs1 {
        prefix.push(FNC1);
    }
    if let Some(eci) = o.eci {
        push_eci(&mut prefix, eci)?;
    }
    if prefix.is_empty() {
        for (header, code) in [(b"[)>\x1e05\x1d", MACRO_05), (b"[)>\x1e06\x1d", MACRO_06)] {
            if payload.len() >= header.len() + 2
                && payload.starts_with(header)
                && payload.ends_with(b"\x1e\x04")
            {
                payload = payload[header.len()..payload.len() - 2].to_vec();
                prefix.push(code);
                break;
            }
        }
    }
    if payload.len() > MAX_CHARS {
        return Err(Error::DataTooLong);
    }
    let search = Search::new(&payload, o.gs1, prefix.len());
    for &index in &candidates {
        let capacity = usize::from(table[index].2);
        if let Some(end) = search.finish(capacity) {
            let mut cw = prefix;
            search.emit(&payload, o.gs1, end, &mut cw);
            pad(&mut cw, capacity);
            return Ok((index, cw));
        }
    }
    Err(Error::DataTooLong)
}

/// Size indices allowed by the options, smallest capacity first (squares
/// before rectangles on ties).
fn candidates(table: &[Row], o: &Options) -> Result<Vec<usize>> {
    if let Some(v) = o.version {
        let index = usize::from(v);
        let Some(row) = table.get(index) else {
            return Err(Error::InvalidOption(format!(
                "Data Matrix size index {v} is out of range (0-{})",
                table.len() - 1
            )));
        };
        let square = row.0 == row.1;
        match o.shape {
            Shape::Square if !square => {
                return Err(Error::InvalidOption(
                    "the chosen Data Matrix size is not square".into(),
                ));
            }
            Shape::Rectangular if square => {
                return Err(Error::InvalidOption(
                    "the chosen Data Matrix size is not rectangular".into(),
                ));
            }
            _ => {}
        }
        return Ok(vec![index]);
    }
    let mut list: Vec<usize> = (0..table.len())
        .filter(|&i| {
            let square = i < SQUARE.len();
            let extended = i >= SQUARE.len() + RECT.len();
            match o.shape {
                Shape::Auto => !extended || o.dmre,
                Shape::Square => square,
                Shape::Rectangular => !square && (!extended || o.dmre),
            }
        })
        .collect();
    list.sort_by_key(|&i| table[i].2);
    Ok(list)
}

fn push_eci(out: &mut Vec<u8>, eci: u32) -> Result<()> {
    let byte = |v: u32| u8::try_from(v).unwrap_or(0);
    out.push(ECI);
    match eci {
        0..=126 => out.push(byte(eci + 1)),
        127..=16382 => {
            let v = eci - 127;
            out.extend([byte(v / 254 + 128), byte(v % 254 + 1)]);
        }
        16383..=999_999 => {
            let v = eci - 16383;
            out.extend([
                byte(v / 64516 + 192),
                byte(v % 64516 / 254 + 1),
                byte(v % 254 + 1),
            ]);
        }
        _ => return Err(Error::InvalidOption("ECI must be 0-999999".into())),
    }
    Ok(())
}

/// Pad with 129 and then the 253-state pseudo-random sequence.
fn pad(cw: &mut Vec<u8>, capacity: usize) {
    if cw.len() < capacity {
        cw.push(PAD);
    }
    while cw.len() < capacity {
        let position = cw.len() + 1;
        let mut r = 129 + (149 * position) % 253 + 1;
        if r > 254 {
            r -= 254;
        }
        cw.push(u8::try_from(r).unwrap_or(0));
    }
}

// ---------------------------------------------------------------------------
// Character classes

fn basic(c: u8, text: bool) -> Option<u8> {
    match c {
        b' ' => Some(3),
        b'0'..=b'9' => Some(c - b'0' + 4),
        b'A'..=b'Z' if !text => Some(c - b'A' + 14),
        b'a'..=b'z' if text => Some(c - b'a' + 14),
        _ => None,
    }
}

/// C40 or Text values of a character (1 to 4 values).
fn c40_values(c: u8, text: bool, gs1: bool, out: &mut Vec<u8>) {
    if c >= 128 {
        out.extend([1, 30]);
        c40_values(c - 128, text, false, out);
    } else if gs1 && c == gs1::FNC1 {
        out.extend([1, 27]);
    } else if let Some(v) = basic(c, text) {
        out.push(v);
    } else if c < 32 {
        out.extend([0, c]);
    } else if c <= 47 {
        out.extend([1, c - 33]);
    } else if (58..=64).contains(&c) {
        out.extend([1, c - 43]);
    } else if (91..=95).contains(&c) {
        out.extend([1, c - 69]);
    } else if text && (65..=90).contains(&c) {
        out.extend([2, c - 64]);
    } else {
        out.extend([2, c - 96]);
    }
}

fn x12_value(c: u8) -> Option<u8> {
    match c {
        13 => Some(0),
        b'*' => Some(1),
        b'>' => Some(2),
        b' ' => Some(3),
        b'0'..=b'9' => Some(c - b'0' + 4),
        b'A'..=b'Z' => Some(c - b'A' + 14),
        _ => None,
    }
}

fn edifact_value(c: u8) -> Option<u8> {
    (32..=94).contains(&c).then_some(c & 63)
}

// ---------------------------------------------------------------------------
// Minimal encodation search

// State numbering: 0 ASCII; 1..=3 C40 with 0-2 pending values; 4..=6 Text;
// 7..=9 X12; 10..=13 EDIFACT with 0-3 pending characters.
const STATES: usize = 14;
const INF: u32 = u32::MAX;
const ASCII: usize = 0;
const C40: usize = 1;
const TEXT: usize = 4;
const X12: usize = 7;
const EDIFACT: usize = 10;

#[derive(Clone, Copy)]
struct Parent {
    position: u32,
    state: u8,
    /// 1 for a Base 256 run.
    binary: bool,
}

/// How the last codewords are written.
#[derive(Clone, Copy)]
enum Ending {
    /// Data ends in ASCII or the symbol is exactly full in a mode.
    Plain,
    /// Unlatch from C40/Text/X12/EDIFACT.
    Unlatch,
    /// Pad the open C40/Text triplet with Shift 1, then unlatch if space remains.
    PadTriplet { unlatch: bool },
    /// Switch to ASCII without unlatch for the remaining characters.
    AsciiTail,
}

#[derive(Clone, Copy)]
struct End {
    position: usize,
    state: usize,
    ending: Ending,
}

struct Search {
    n: usize,
    cost: Vec<u32>,
    parent: Vec<Parent>,
    /// Cheapest ASCII encoding of `data[i..]`.
    tail: Vec<u32>,
}

fn is_digit_pair(data: &[u8], i: usize) -> bool {
    data.get(i).is_some_and(u8::is_ascii_digit) && data.get(i + 1).is_some_and(u8::is_ascii_digit)
}

impl Search {
    #[allow(
        clippy::too_many_lines,
        reason = "one table-driven pass over all encodation transitions"
    )]
    fn new(data: &[u8], gs1: bool, start: usize) -> Self {
        let n = data.len();
        let mut cost = vec![INF; (n + 1) * STATES];
        let none = Parent {
            position: 0,
            state: 0,
            binary: false,
        };
        let mut parent = vec![none; (n + 1) * STATES];
        let mut tail = vec![0u32; n + 2];
        let ascii_cost = |c: u8| 1 + u32::from(c >= 128);
        for i in (0..n).rev() {
            let mut best = tail[i + 1] + ascii_cost(data[i]);
            if is_digit_pair(data, i) {
                best = best.min(tail[i + 2] + 1);
            }
            tail[i] = best;
        }
        // Values per character in C40 and Text.
        let mut counts = [vec![0usize; n], vec![0usize; n]];
        let mut scratch = Vec::with_capacity(4);
        for (t, list) in counts.iter_mut().enumerate() {
            for (i, &c) in data.iter().enumerate() {
                scratch.clear();
                c40_values(c, t == 1, gs1, &mut scratch);
                list[i] = scratch.len();
            }
        }
        let binary_ok: Vec<bool> = data.iter().map(|&c| !(gs1 && c == gs1::FNC1)).collect();

        cost[ASCII] = u32::try_from(start).unwrap_or(0);
        let relax = |cost: &mut Vec<u32>,
                     parent: &mut Vec<Parent>,
                     from: (usize, usize),
                     to: (usize, usize),
                     add: u32,
                     binary: bool| {
            let base = cost[from.0 * STATES + from.1];
            let value = base + add;
            let slot = to.0 * STATES + to.1;
            if value < cost[slot] {
                cost[slot] = value;
                parent[slot] = Parent {
                    position: u32::try_from(from.0).unwrap_or(0),
                    state: u8::try_from(from.1).unwrap_or(0),
                    binary,
                };
            }
        };
        for i in 0..=n {
            // Unlatch to ASCII at the same position.
            for s in 1..STATES {
                if cost[i * STATES + s] == INF {
                    continue;
                }
                let exit = match s {
                    C40 | TEXT | X12 => 1,
                    EDIFACT..=13 => [1, 2, 3, 3][s - EDIFACT],
                    _ => continue,
                };
                relax(&mut cost, &mut parent, (i, s), (i, ASCII), exit, false);
            }
            // Latch from ASCII.
            if cost[i * STATES] != INF {
                for s in [C40, TEXT, X12, EDIFACT] {
                    relax(&mut cost, &mut parent, (i, ASCII), (i, s), 1, false);
                }
            }
            if i == n {
                break;
            }
            let c = data[i];
            // ASCII: single character, digit pair.
            if cost[i * STATES] != INF {
                relax(
                    &mut cost,
                    &mut parent,
                    (i, ASCII),
                    (i + 1, ASCII),
                    ascii_cost(c),
                    false,
                );
                if is_digit_pair(data, i) {
                    relax(&mut cost, &mut parent, (i, ASCII), (i + 2, ASCII), 1, false);
                }
                // Base 256 run of k bytes.
                let mut k = 0;
                while i + k < n && binary_ok[i + k] {
                    k += 1;
                    let length_field = if k < 250 { 1 } else { 2 };
                    let add = 1 + length_field + u32::try_from(k).unwrap_or(0);
                    relax(
                        &mut cost,
                        &mut parent,
                        (i, ASCII),
                        (i + k, ASCII),
                        add,
                        true,
                    );
                }
            }
            // C40 and Text.
            for (t, base) in [C40, TEXT].into_iter().enumerate() {
                let count = counts[t][i];
                for p in 0..3 {
                    if cost[i * STATES + base + p] == INF {
                        continue;
                    }
                    let total = p + count;
                    relax(
                        &mut cost,
                        &mut parent,
                        (i, base + p),
                        (i + 1, base + total % 3),
                        u32::try_from(2 * (total / 3)).unwrap_or(0),
                        false,
                    );
                }
            }
            // X12.
            if x12_value(c).is_some() {
                for p in 0..3 {
                    if cost[i * STATES + X12 + p] != INF {
                        relax(
                            &mut cost,
                            &mut parent,
                            (i, X12 + p),
                            (i + 1, X12 + (p + 1) % 3),
                            if p == 2 { 2 } else { 0 },
                            false,
                        );
                    }
                }
            }
            // EDIFACT.
            if edifact_value(c).is_some() {
                for q in 0..4 {
                    if cost[i * STATES + EDIFACT + q] != INF {
                        relax(
                            &mut cost,
                            &mut parent,
                            (i, EDIFACT + q),
                            (i + 1, EDIFACT + (q + 1) % 4),
                            if q == 3 { 3 } else { 0 },
                            false,
                        );
                    }
                }
            }
        }
        Self {
            n,
            cost,
            parent,
            tail,
        }
    }

    fn at(&self, position: usize, state: usize) -> u32 {
        self.cost[position * STATES + state]
    }

    /// A way to end the data in a symbol with `capacity` data codewords.
    fn finish(&self, capacity: usize) -> Option<End> {
        let n = self.n;
        let capacity = u32::try_from(capacity).unwrap_or(0);
        let end = |state: usize, ending: Ending| {
            Some(End {
                position: n,
                state,
                ending,
            })
        };
        let t = self.at(n, ASCII);
        if t <= capacity {
            return end(ASCII, Ending::Plain);
        }
        for s in [C40, TEXT, X12, EDIFACT] {
            let t = self.at(n, s);
            if t == capacity {
                return end(s, Ending::Plain);
            }
            if t < capacity {
                return end(s, Ending::Unlatch);
            }
        }
        for s in [C40 + 2, TEXT + 2] {
            let t = self.at(n, s);
            if t.saturating_add(2) == capacity {
                return end(s, Ending::PadTriplet { unlatch: false });
            }
            if t.saturating_add(3) <= capacity {
                return end(s, Ending::PadTriplet { unlatch: true });
            }
        }
        for (q, extra) in [(1, 2), (2, 3), (3, 3)] {
            if self.at(n, EDIFACT + q).saturating_add(extra) <= capacity {
                return end(EDIFACT + q, Ending::Unlatch);
            }
        }
        // The last codewords as ASCII without unlatch.
        for position in n.saturating_sub(4)..n {
            let tail = self.tail[position];
            for s in [C40, TEXT, X12] {
                let t = self.at(position, s);
                if t != INF && t + 1 == capacity && tail == 1 {
                    return Some(End {
                        position,
                        state: s,
                        ending: Ending::AsciiTail,
                    });
                }
            }
            let t = self.at(position, EDIFACT);
            if t != INF && capacity - t.min(capacity) <= 2 && t + tail <= capacity {
                return Some(End {
                    position,
                    state: EDIFACT,
                    ending: Ending::AsciiTail,
                });
            }
        }
        None
    }

    fn emit(&self, data: &[u8], gs1: bool, end: End, cw: &mut Vec<u8>) {
        // Walk back to the start.
        let mut path = Vec::new();
        let (mut i, mut s) = (end.position, end.state);
        while i > 0 || s != ASCII {
            let p = self.parent[i * STATES + s];
            path.push((p.position as usize, usize::from(p.state), i, s, p.binary));
            i = p.position as usize;
            s = usize::from(p.state);
        }
        path.reverse();
        let mut w = Writer {
            cw,
            values: Vec::new(),
            bits: 0,
            bit_count: 0,
        };
        for (from_i, from_s, to_i, to_s, binary) in path {
            if from_i == to_i {
                if from_s == ASCII {
                    w.cw.push(match to_s {
                        C40 => LATCH_C40,
                        TEXT => LATCH_TEXT,
                        X12 => LATCH_X12,
                        _ => LATCH_EDIFACT,
                    });
                } else {
                    w.unlatch(from_s);
                }
            } else if binary {
                w.binary(&data[from_i..to_i]);
            } else {
                match from_s {
                    ASCII => {
                        if to_i - from_i == 2 {
                            w.cw.push(130 + (data[from_i] - b'0') * 10 + (data[from_i + 1] - b'0'));
                        } else {
                            w.ascii(data[from_i], gs1);
                        }
                    }
                    C40..=6 => w.triplet_char(data[from_i], from_s >= TEXT, gs1),
                    X12..=9 => {
                        w.values.push(x12_value(data[from_i]).unwrap_or(0));
                        w.flush_triplets();
                    }
                    _ => w.edifact(data[from_i]),
                }
            }
        }
        match end.ending {
            Ending::Plain => {}
            Ending::Unlatch => w.unlatch(end.state),
            Ending::PadTriplet { unlatch } => {
                w.values.push(0);
                w.flush_triplets();
                if unlatch {
                    w.cw.push(UNLATCH);
                }
            }
            Ending::AsciiTail => {
                let mut i = end.position;
                while i < self.n {
                    if is_digit_pair(data, i) && self.tail[i] == self.tail[i + 2] + 1 {
                        w.cw.push(130 + (data[i] - b'0') * 10 + (data[i + 1] - b'0'));
                        i += 2;
                    } else {
                        w.ascii(data[i], gs1);
                        i += 1;
                    }
                }
            }
        }
    }
}

struct Writer<'a> {
    cw: &'a mut Vec<u8>,
    values: Vec<u8>,
    bits: u32,
    bit_count: u32,
}

impl Writer<'_> {
    fn ascii(&mut self, c: u8, gs1: bool) {
        if gs1 && c == gs1::FNC1 {
            self.cw.push(FNC1);
        } else if c >= 128 {
            self.cw.extend([UPPER_SHIFT, c - 127]);
        } else {
            self.cw.push(c + 1);
        }
    }

    fn triplet_char(&mut self, c: u8, text: bool, gs1: bool) {
        c40_values(c, text, gs1, &mut self.values);
        self.flush_triplets();
    }

    fn flush_triplets(&mut self) {
        while self.values.len() >= 3 {
            let v = 1600 * u32::from(self.values[0])
                + 40 * u32::from(self.values[1])
                + u32::from(self.values[2])
                + 1;
            self.cw.push(u8::try_from(v >> 8).unwrap_or(0));
            self.cw.push(u8::try_from(v & 255).unwrap_or(0));
            self.values.drain(..3);
        }
    }

    fn edifact_bits(&mut self, value: u8) {
        self.bits = (self.bits << 6) | u32::from(value);
        self.bit_count += 6;
        while self.bit_count >= 8 {
            self.cw
                .push(u8::try_from((self.bits >> (self.bit_count - 8)) & 255).unwrap_or(0));
            self.bit_count -= 8;
        }
        self.bits &= (1 << self.bit_count) - 1;
    }

    fn edifact(&mut self, c: u8) {
        self.edifact_bits(c & 63);
    }

    fn unlatch(&mut self, state: usize) {
        if state >= EDIFACT {
            self.edifact_bits(31);
            if self.bit_count > 0 {
                let pad = 8 - self.bit_count;
                self.edifact_bits_raw(pad);
            }
        } else {
            self.cw.push(UNLATCH);
        }
    }

    /// Zero bits to reach a byte boundary.
    fn edifact_bits_raw(&mut self, count: u32) {
        self.cw
            .push(u8::try_from((self.bits << count) & 255).unwrap_or(0));
        self.bits = 0;
        self.bit_count = 0;
    }

    fn binary(&mut self, bytes: &[u8]) {
        let randomise = |value: u32, position: usize| -> u8 {
            let r = (value + (149 * u32::try_from(position).unwrap_or(0)) % 255 + 1) % 256;
            u8::try_from(r).unwrap_or(0)
        };
        self.cw.push(LATCH_BASE256);
        let k = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        if k < 250 {
            let p = self.cw.len() + 1;
            self.cw.push(randomise(k, p));
        } else {
            let p = self.cw.len() + 1;
            self.cw.push(randomise(k / 250 + 249, p));
            let p = self.cw.len() + 1;
            self.cw.push(randomise(k % 250, p));
        }
        for &b in bytes {
            let p = self.cw.len() + 1;
            self.cw.push(randomise(u32::from(b), p));
        }
    }
}

// ---------------------------------------------------------------------------
// Error correction and module placement

/// Number of data regions along a dimension of `n` modules.
fn regions(n: usize) -> usize {
    [1, 2, 4, 6]
        .into_iter()
        .find(|&k| (n - 2 * k).is_multiple_of(k) && (n - 2 * k) / k <= 24)
        .unwrap_or(1)
}

fn build(row: Row, data: &[u8]) -> BitMatrix {
    let (rows, cols) = (usize::from(row.0), usize::from(row.1));
    let (n_data, n_ecc, blocks) = (usize::from(row.2), usize::from(row.3), usize::from(row.4));
    debug_assert_eq!(data.len(), n_data);
    // Split into blocks and compute the check words.
    let lengths: Vec<usize> = (0..blocks)
        .map(|b| n_data / blocks + usize::from(b < n_data % blocks))
        .collect();
    let per_block = n_ecc / blocks;
    let field = Gf::new(8, 0x12d);
    let mut block_data: Vec<Vec<u8>> = vec![Vec::new(); blocks];
    for (i, &d) in data.iter().enumerate() {
        block_data[i % blocks].push(d);
    }
    debug_assert!(block_data.iter().zip(&lengths).all(|(b, &l)| b.len() == l));
    let block_ecc: Vec<Vec<u8>> = block_data
        .iter()
        .map(|b| field.encode_u8(b, per_block, 1))
        .collect();
    let mut codewords = data.to_vec();
    codewords.resize(n_data + n_ecc, 0);
    for i in 0..n_ecc {
        let b = if blocks == 10 {
            (i % blocks + 8) % blocks
        } else {
            i % blocks
        };
        codewords[n_data + i] = block_ecc[b][i / blocks];
    }

    let (rv, rh) = (regions(rows), regions(cols));
    let (mapping_rows, mapping_cols) = (rows - 2 * rv, cols - 2 * rh);
    let (region_rows, region_cols) = (mapping_rows / rv, mapping_cols / rh);
    let mapping = place(mapping_rows, mapping_cols);

    let mut m = BitMatrix::new(cols, rows);
    for r in 0..mapping_rows {
        for c in 0..mapping_cols {
            let code = mapping[r * mapping_cols + c];
            let dark = match code {
                0 => false,
                1 => true,
                _ => {
                    let cw = codewords[code / 10 - 1];
                    cw & (0x80 >> (code % 10 - 1)) != 0
                }
            };
            let y = r + 2 * (r / region_rows) + 1;
            let x = c + 2 * (c / region_cols) + 1;
            m.set(x, y, dark);
        }
    }
    // Finder and timing patterns of every region.
    for vy in 0..rv {
        for vx in 0..rh {
            let (y0, x0) = (vy * (region_rows + 2), vx * (region_cols + 2));
            for k in 0..region_rows + 2 {
                m.set(x0, y0 + k, true);
                m.set(x0 + region_cols + 1, y0 + k, k % 2 == 1);
            }
            for k in 0..region_cols + 2 {
                m.set(x0 + k, y0 + region_rows + 1, true);
                m.set(x0 + k, y0, k % 2 == 0);
            }
        }
    }
    m
}

/// Utah placement (ISO/IEC 16022 Annex F): for every module of the mapping
/// matrix `10 * codeword number + bit` (both starting at 1), 1 for the fixed
/// dark corner modules, 0 for unused modules.
#[allow(clippy::too_many_lines)] // one long routine: ISO 21471 Annex F placement with its four corner cases
fn place(nr: usize, nc: usize) -> Vec<usize> {
    struct P {
        nr: isize,
        nc: isize,
        arr: Vec<usize>,
    }
    impl P {
        fn module(&mut self, mut row: isize, mut col: isize, chr: usize, bit: usize) {
            if row < 0 {
                row += self.nr;
                col += 4 - (self.nr + 4) % 8;
            }
            if col < 0 {
                col += self.nc;
                row += 4 - (self.nc + 4) % 8;
            }
            if row >= self.nr {
                // Only reached by sizes whose width is 4 modulo 8.
                row -= self.nr;
            }
            let i = (row * self.nc + col).cast_unsigned();
            self.arr[i] = 10 * chr + bit;
        }
        fn shape(&mut self, cells: [(isize, isize); 8], chr: usize) {
            for (bit, (r, c)) in cells.into_iter().enumerate() {
                self.module(r, c, chr, bit + 1);
            }
        }
        fn utah(&mut self, r: isize, c: isize, chr: usize) {
            self.shape(
                [
                    (r - 2, c - 2),
                    (r - 2, c - 1),
                    (r - 1, c - 2),
                    (r - 1, c - 1),
                    (r - 1, c),
                    (r, c - 2),
                    (r, c - 1),
                    (r, c),
                ],
                chr,
            );
        }
        fn free(&self, r: isize, c: isize) -> bool {
            self.arr[(r * self.nc + c).cast_unsigned()] == 0
        }
    }
    let (r, c) = (nr.cast_signed(), nc.cast_signed());
    let mut p = P {
        nr: r,
        nc: c,
        arr: vec![0; nr * nc],
    };
    let mut chr = 1;
    let (mut row, mut col) = (4isize, 0isize);
    loop {
        if row == r && col == 0 {
            p.shape(
                [
                    (r - 1, 0),
                    (r - 1, 1),
                    (r - 1, 2),
                    (0, c - 2),
                    (0, c - 1),
                    (1, c - 1),
                    (2, c - 1),
                    (3, c - 1),
                ],
                chr,
            );
            chr += 1;
        }
        if row == r - 2 && col == 0 && c % 4 != 0 {
            p.shape(
                [
                    (r - 3, 0),
                    (r - 2, 0),
                    (r - 1, 0),
                    (0, c - 4),
                    (0, c - 3),
                    (0, c - 2),
                    (0, c - 1),
                    (1, c - 1),
                ],
                chr,
            );
            chr += 1;
        }
        if row == r - 2 && col == 0 && c % 8 == 4 {
            p.shape(
                [
                    (r - 3, 0),
                    (r - 2, 0),
                    (r - 1, 0),
                    (0, c - 2),
                    (0, c - 1),
                    (1, c - 1),
                    (2, c - 1),
                    (3, c - 1),
                ],
                chr,
            );
            chr += 1;
        }
        if row == r + 4 && col == 2 && c % 8 == 0 {
            p.shape(
                [
                    (r - 1, 0),
                    (r - 1, c - 1),
                    (0, c - 3),
                    (0, c - 2),
                    (0, c - 1),
                    (1, c - 3),
                    (1, c - 2),
                    (1, c - 1),
                ],
                chr,
            );
            chr += 1;
        }
        loop {
            if row < r && col >= 0 && p.free(row, col) {
                p.utah(row, col, chr);
                chr += 1;
            }
            row -= 2;
            col += 2;
            if row < 0 || col >= c {
                break;
            }
        }
        row += 1;
        col += 3;
        loop {
            if row >= 0 && col < c && p.free(row, col) {
                p.utah(row, col, chr);
                chr += 1;
            }
            row += 2;
            col -= 2;
            if row >= r || col < 0 {
                break;
            }
        }
        row += 3;
        col += 1;
        if row >= r && col >= c {
            break;
        }
    }
    if p.arr[nr * nc - 1] == 0 {
        p.arr[nr * nc - 1] = 1;
        p.arr[nr * nc - nc - 2] = 1;
    }
    p.arr
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codewords(data: &[u8], o: &Options) -> (usize, Vec<u8>) {
        plan(data, o).expect("plan")
    }

    #[test]
    fn size_table() {
        let s = sizes();
        assert_eq!(s.len(), 48);
        assert_eq!(s[0], (10, 10));
        assert_eq!(s[23], (144, 144));
        assert_eq!(s[24], (8, 18));
        assert_eq!(s[30], (8, 48));
    }

    #[test]
    fn spec_examples() {
        let o = Options::default();
        // ISO/IEC 16022 Annex O: "A" in 10x10.
        assert_eq!(codewords(b"A", &o), (0, vec![66, 129, 70]));
        // Digit pairs.
        assert_eq!(codewords(b"123456", &o), (0, vec![142, 164, 186]));
    }

    #[test]
    fn check_words_of_the_annex_example() {
        // 10x10 symbol for "123456": data 142 164 186, check 114 25 5 88 102.
        let field = Gf::new(8, 0x12d);
        assert_eq!(
            field.encode_u8(&[142, 164, 186], 5, 1),
            vec![114, 25, 5, 88, 102]
        );
    }

    #[test]
    fn c40_and_edifact_lengths() {
        let o = Options::default();
        // 12 uppercase letters: C40 needs 1 + 8 + unlatch; ASCII needs 12.
        let (_, cw) = codewords(b"ABCDEFGHIJKL", &o);
        assert_eq!(cw[0], LATCH_C40);
        let (_, cw) = codewords(b"ABCDEFGHIJKL", &Options::default());
        assert!(cw.len() <= 12);
        // EDIFACT: 8 symbols with lowercase-free punctuation.
        let (_, cw) = codewords(b"!!!!!!!!!!!!!!!!", &o);
        assert_eq!(cw[0], LATCH_EDIFACT);
    }

    #[test]
    fn each_mode_is_chosen_for_its_alphabet() {
        let o = Options::default();
        let first = |data: &[u8]| codewords(data, &o).1[0];
        assert_eq!(first(b"abcdefghijklmnopqrstuvwxyz"), LATCH_TEXT);
        assert_eq!(first(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ"), LATCH_C40);
        assert_eq!(first(b"AB\rCD\rEF\rGH\rIJ\rKL\rMN\rOP\r"), LATCH_X12);
        assert_eq!(first(b"a1b2c3d4e5f6g7"), LATCH_TEXT);
        assert_eq!(first(b"\x80\x81\x82\x83\x84\x85\x86\x87"), LATCH_BASE256);
        assert_eq!(first(b"1234567890"), 142);
        assert_eq!(first(b"Hi"), b'H' + 1);
    }

    #[test]
    fn eci_codewords() {
        let eci = |v| {
            let mut out = Vec::new();
            push_eci(&mut out, v).unwrap();
            out
        };
        assert_eq!(eci(0), [ECI, 1]);
        assert_eq!(eci(26), [ECI, 27]);
        assert_eq!(eci(126), [ECI, 127]);
        assert_eq!(eci(127), [ECI, 128, 1]);
        assert_eq!(eci(899), [ECI, 131, 11]);
        assert_eq!(eci(16382), [ECI, 191, 254]);
        assert_eq!(eci(16383), [ECI, 192, 1, 1]);
        assert_eq!(eci(999_999), [ECI, 207, 63, 129]);
    }

    #[test]
    fn base256_for_binary() {
        let data: Vec<u8> = (128..=255).collect();
        let (_, cw) = codewords(&data, &Options::default());
        assert_eq!(cw[0], LATCH_BASE256);
    }

    #[test]
    fn placement_covers_every_module() {
        for row in table() {
            let (rv, rh) = (regions(usize::from(row.0)), regions(usize::from(row.1)));
            let (nr, nc) = (usize::from(row.0) - 2 * rv, usize::from(row.1) - 2 * rh);
            let arr = place(nr, nc);
            let total = usize::from(row.2) + usize::from(row.3);
            let mut seen = vec![0u8; total * 9];
            let mut fixed = 0;
            for &a in &arr {
                if a == 1 {
                    fixed += 1;
                } else if a > 1 {
                    seen[(a / 10 - 1) * 9 + a % 10 - 1] += 1;
                }
            }
            assert!(
                (0..total).all(|c| (0..8).all(|b| seen[c * 9 + b] == 1)),
                "{row:?}"
            );
            assert_eq!(
                nr * nc - total * 8,
                if fixed > 0 { 4 } else { 0 },
                "{row:?}"
            );
        }
    }
}
