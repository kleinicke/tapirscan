//! PDF417 (ISO/IEC 15438) and `MicroPDF417` (ISO/IEC 24728).
//!
//! Compaction is a shortest-path search over text sub-modes, byte and numeric
//! compaction, so the codeword count is minimal for the mode switching rules
//! of the standard (latches, text shifts, byte shift 913).

use crate::gf::pdf417_ecc;
use crate::symbol::{BitMatrix, SymbolKind};
use crate::{Encoded, Error, Format, Options, Result};

// The reader's symbol tables, compiled into the writer too so they cannot differ.
#[path = "../../bindings/rust/src/multiformat/pdf417_tables.rs"]
mod tables;

#[path = "../../bindings/rust/src/multiformat/micro_pdf417_tables.rs"]
#[allow(dead_code)] // The writer keeps its own variant sizes and skips `VARIANTS`.
mod micro_tables;

pub(crate) fn encode(format: Format, data: &[u8], options: &Options) -> Result<Encoded> {
    let kind = if format == Format::MicroPdf417 {
        micro(data, options)?
    } else {
        full(data, options)?
    };
    Ok((kind, String::from_utf8_lossy(data).into_owned()))
}

// ---------------------------------------------------------------------------
// Compaction

/// Text sub-modes: 0 Alpha, 1 Lower, 2 Mixed, 3 Punctuation.
/// Mixed sub-mode values 0-25 (26 is space); not longer than `PUNCT`.
const MIXED: &[u8] = b"0123456789&\r\t,:#-.$/+%*=^";
const PUNCT: &[u8] = b";<>@[\\]_`~!\r\t,:\n-.$/\"|*()?{}'";

/// Text value of each byte per sub-mode; `NO_VALUE` where it has none.
const NO_VALUE: u8 = u8::MAX;
const TEXT_VALUES: [[u8; 256]; 4] = {
    let mut t = [[NO_VALUE; 256]; 4];
    let mut i = 0u8;
    while i < 26 {
        t[0][(b'A' + i) as usize] = i;
        t[1][(b'a' + i) as usize] = i;
        i += 1;
    }
    t[0][b' ' as usize] = 26;
    t[1][b' ' as usize] = 26;
    t[2][b' ' as usize] = 26;
    // The first occurrence wins, as a search would.
    let mut i = 0u8;
    while (i as usize) < PUNCT.len() {
        if (i as usize) < MIXED.len() && t[2][MIXED[i as usize] as usize] == NO_VALUE {
            t[2][MIXED[i as usize] as usize] = i;
        }
        if t[3][PUNCT[i as usize] as usize] == NO_VALUE {
            t[3][PUNCT[i as usize] as usize] = i;
        }
        i += 1;
    }
    t
};

fn text_value(sub: usize, c: u8) -> Option<u8> {
    let v = TEXT_VALUES[sub.min(3)][usize::from(c)];
    (v != NO_VALUE).then_some(v)
}

/// Text values that latch from one sub-mode to another.
const fn latch(from: usize, to: usize) -> &'static [u8] {
    match (from, to) {
        (0 | 2, 1) => &[27],
        (0 | 1, 2) | (2, 0) => &[28],
        (0 | 1, 3) => &[28, 25],
        (1, 0) => &[28, 28],
        (2, 3) => &[25],
        (3, 0) => &[29],
        (3, 1) => &[29, 27],
        _ => &[29, 28],
    }
}

// DP states: text (sub-mode * 2 + parity of pending values), byte (6 + bytes
// into the current group modulo 6), and after a numeric segment.
const BYTE0: usize = 8;
const AFTER_NUM: usize = 14;
const STATES: usize = 15;
const INF: u32 = u32::MAX / 4;
// Costs in hundredths of a codeword; each text value costs one more unit so
// that, among equal codeword counts, the sequence with fewer values wins.
const CW: u32 = 100;
const VALUE: u32 = 51;
const PAD: u32 = 50;

const K_DIRECT: u8 = 0;
const K_SHIFT: u8 = 1;
const K_BYTE_SHIFT: u8 = 2;
const K_LATCH_SUB: u8 = 3;
const K_LATCH_BYTE: u8 = 4;
const K_BYTE: u8 = 5;
const K_LATCH_TEXT: u8 = 6;
const K_NUMERIC: u8 = 7;

#[derive(Clone, Copy, Default)]
struct Parent {
    pos: u32,
    state: u8,
    kind: u8,
}

struct Dp {
    cost: Vec<[u32; STATES]>,
    parent: Vec<[Parent; STATES]>,
}

impl Dp {
    fn relax(&mut self, pos: usize, state: usize, cost: u32, from: (usize, usize), kind: u8) {
        if cost < self.cost[pos][state] {
            self.cost[pos][state] = cost;
            self.parent[pos][state] = Parent {
                pos: u32::try_from(from.0).unwrap_or(0),
                state: u8::try_from(from.1).unwrap_or(0),
                kind,
            };
        }
    }

    /// Mode switches that consume no input, until costs settle.
    fn close(&mut self, i: usize) {
        let (mut cost, mut parent) = (self.cost[i], self.parent[i]);
        let pos = u32::try_from(i).unwrap_or(0);
        let mut relax = |cost: &mut [u32; STATES], to: usize, c: u32, from: usize, kind: u8| {
            if c < cost[to] {
                cost[to] = c;
                parent[to] = Parent {
                    pos,
                    state: u8::try_from(from).unwrap_or(0),
                    kind,
                };
            }
        };
        loop {
            let before = cost;
            for from in 0..STATES {
                let c = cost[from];
                if c >= INF {
                    continue;
                }
                if from < BYTE0 {
                    let (sub, par) = (from / 2, from % 2);
                    for (to, &path) in LATCH_LEN[sub].iter().enumerate() {
                        if to == sub {
                            continue;
                        }
                        let parity = (par + path) % 2;
                        let step = VALUE * u32::try_from(path).unwrap_or(0);
                        relax(&mut cost, to * 2 + parity, c + step, from, K_LATCH_SUB);
                    }
                    let pad = PAD * u32::from(par == 1);
                    relax(&mut cost, BYTE0, c + CW + pad, from, K_LATCH_BYTE);
                } else {
                    if from == AFTER_NUM {
                        relax(&mut cost, BYTE0, c + CW, from, K_LATCH_BYTE);
                    }
                    relax(&mut cost, 0, c + CW, from, K_LATCH_TEXT);
                }
            }
            if cost == before {
                break;
            }
        }
        (self.cost[i], self.parent[i]) = (cost, parent);
    }
}

/// `latch(from, to).len()`.
const LATCH_LEN: [[usize; 4]; 4] = {
    let mut t = [[0; 4]; 4];
    let mut from = 0;
    while from < 4 {
        let mut to = 0;
        while to < 4 {
            t[from][to] = latch(from, to).len();
            to += 1;
        }
        from += 1;
    }
    t
};

/// Codewords needed for a numeric chunk of `d` (< 44) digits, indexed by `d`:
/// the base-900 length of a leading 1 followed by `d` digits.
const NUMERIC_LENGTHS: [u32; 44] = [
    0, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 5, 6, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 10,
    11, 11, 11, 12, 12, 12, 13, 13, 13, 14, 14, 14, 15, 15,
];

/// Decimal digits (most significant first) as base-900 codewords, appended
/// to `out`. `dec` is used as scratch space.
fn to_base900(dec: &mut [u32], out: &mut Vec<u16>) {
    let start = out.len();
    let mut lead = dec.iter().position(|&d| d != 0).unwrap_or(dec.len());
    while lead < dec.len() {
        let mut rem = 0;
        for d in &mut dec[lead..] {
            let cur = rem * 10 + *d;
            *d = cur / 900;
            rem = cur % 900;
        }
        out.push(u16::try_from(rem).unwrap_or(0));
        while lead < dec.len() && dec[lead] == 0 {
            lead += 1;
        }
    }
    out[start..].reverse();
}

/// Numeric compaction of ASCII digits, 44 digits per 15 codewords.
fn numeric_codewords(digits: &[u8], out: &mut Vec<u16>) {
    for chunk in digits.chunks(44) {
        let mut dec = [0u32; 45];
        dec[0] = 1;
        for (slot, d) in dec[1..].iter_mut().zip(chunk) {
            *slot = u32::from(d - b'0');
        }
        to_base900(&mut dec[..=chunk.len()], out);
    }
}

fn flush_text(values: &mut Vec<u8>, out: &mut Vec<u16>) {
    if values.len() % 2 == 1 {
        values.push(29);
    }
    out.extend(
        values
            .chunks(2)
            .map(|p| u16::from(p[0]) * 30 + u16::from(p[1])),
    );
    values.clear();
}

/// Byte compaction data words: six bytes become five base-900 codewords, any
/// remainder goes out one codeword per byte.
fn push_byte_groups(bytes: &[u8], out: &mut Vec<u16>) {
    for chunk in bytes.chunks(6) {
        if chunk.len() == 6 {
            let mut v = chunk.iter().fold(0u64, |a, &b| (a << 8) | u64::from(b));
            let mut group = [0u16; 5];
            for slot in group.iter_mut().rev() {
                *slot = u16::try_from(v % 900).unwrap_or(0);
                v /= 900;
            }
            out.extend(group);
        } else {
            out.extend(chunk.iter().map(|&b| u16::from(b)));
        }
    }
}

/// Byte compaction of `bytes` with its latch (924 for multiples of six, else 901).
pub(crate) fn byte_codewords(bytes: &[u8], out: &mut Vec<u16>) {
    out.push(if bytes.len().is_multiple_of(6) {
        924
    } else {
        901
    });
    push_byte_groups(bytes, out);
}

fn flush_bytes(bytes: &mut Vec<u8>, out: &mut Vec<u16>, implicit: &mut bool) {
    if !bytes.is_empty() {
        if bytes.len().is_multiple_of(6) {
            out.push(924);
        } else if !*implicit {
            out.push(901);
        }
        push_byte_groups(bytes, out);
        bytes.clear();
    }
    *implicit = false;
}

// A single Viterbi pass over the compaction states; splitting it would only
// scatter the shared tables.
#[allow(clippy::too_many_lines)]
/// Shortest codeword sequence for `data`. `micro` starts in byte compaction
/// (no leading latch), PDF417 in text compaction, Alpha sub-mode.
fn compact(data: &[u8], micro: bool) -> Result<Vec<u16>> {
    let n = data.len();
    if n > 3000 {
        return Err(Error::DataTooLong);
    }
    let mut dp = Dp {
        cost: vec![[INF; STATES]; n + 1],
        parent: vec![[Parent::default(); STATES]; n + 1],
    };
    let start = if micro { BYTE0 } else { 0 };
    dp.cost[0][start] = 0;
    for i in 0..=n {
        dp.close(i);
        if i == n {
            break;
        }
        let c = data[i];
        let row = dp.cost[i];
        for (s, &base) in row.iter().enumerate() {
            if base >= INF {
                continue;
            }
            let at = (i, s);
            if s < BYTE0 {
                let (sub, par) = (s / 2, s % 2);
                let direct = text_value(sub, c).is_some();
                if direct {
                    dp.relax(i + 1, sub * 2 + 1 - par, base + VALUE, at, K_DIRECT);
                } else {
                    let punct = text_value(3, c).is_some();
                    let shiftable = match sub {
                        0 | 2 => punct,
                        1 => punct || text_value(0, c).is_some(),
                        _ => false,
                    };
                    if shiftable {
                        dp.relax(i + 1, s, base + 2 * VALUE, at, K_SHIFT);
                    }
                }
                let pad = PAD * u32::try_from(par).unwrap_or(0);
                dp.relax(i + 1, sub * 2, base + pad + 2 * CW, at, K_BYTE_SHIFT);
            } else if s < AFTER_NUM {
                let r = s - BYTE0;
                let step = if r < 5 { CW } else { 0 };
                dp.relax(i + 1, BYTE0 + (r + 1) % 6, base + step, at, K_BYTE);
            }
        }
        if c.is_ascii_digit() {
            // Latch to numeric from the cheapest state, then every run length.
            let entry = dp.cost[i]
                .iter()
                .enumerate()
                .map(|(s, &b)| {
                    (
                        b.saturating_add(CW + PAD * u32::from(s < BYTE0 && s % 2 == 1)),
                        s,
                    )
                })
                .min()
                .unwrap_or((INF, 0));
            for j in i + 1..=n {
                if !data[j - 1].is_ascii_digit() {
                    break;
                }
                let d = j - i;
                let words = 15 * u32::try_from(d / 44).unwrap_or(0) + NUMERIC_LENGTHS[d % 44];
                dp.relax(j, AFTER_NUM, entry.0 + CW * words, (i, entry.1), K_NUMERIC);
            }
        }
    }
    let (_, mut state) = dp.cost[n]
        .iter()
        .enumerate()
        .map(|(s, &b)| {
            let pad = PAD * u32::from(s < BYTE0 && s % 2 == 1);
            // On ties prefer ending on data over a trailing latch used as padding.
            let by_latch = dp.parent[n][s].kind == K_LATCH_SUB;
            ((b.saturating_add(pad), by_latch), s)
        })
        .min()
        .unwrap_or(((INF, false), 0));
    // Walk back to the start, then replay forward.
    let mut steps = Vec::new();
    let mut pos = n;
    while !(pos == 0 && state == start) {
        let p = dp.parent[pos][state];
        steps.push((p, state, pos));
        pos = p.pos as usize;
        state = usize::from(p.state);
    }
    steps.reverse();
    let (mut out, mut values, mut bytes, mut implicit) =
        (Vec::new(), Vec::new(), Vec::new(), micro);
    for (p, to, pos) in steps {
        let (from, at) = (usize::from(p.state), p.pos as usize);
        match p.kind {
            K_DIRECT => values.push(text_value(from / 2, data[at]).unwrap_or(0)),
            K_SHIFT => {
                let c = data[at];
                if from / 2 == 1 && text_value(0, c).is_some() {
                    values.extend([27, text_value(0, c).unwrap_or(0)]);
                } else {
                    values.extend([29, text_value(3, c).unwrap_or(0)]);
                }
            }
            K_BYTE_SHIFT => {
                flush_text(&mut values, &mut out);
                out.extend([913, u16::from(data[at])]);
            }
            K_LATCH_SUB => values.extend_from_slice(latch(from / 2, to / 2)),
            K_LATCH_BYTE => {
                flush_text(&mut values, &mut out);
                implicit = false;
            }
            K_BYTE => bytes.push(data[at]),
            K_LATCH_TEXT => {
                flush_bytes(&mut bytes, &mut out, &mut implicit);
                out.push(900);
            }
            _ => {
                debug_assert_eq!(p.kind, K_NUMERIC);
                flush_text(&mut values, &mut out);
                flush_bytes(&mut bytes, &mut out, &mut implicit);
                out.push(902);
                numeric_codewords(&data[at..pos], &mut out);
            }
        }
    }
    flush_text(&mut values, &mut out);
    flush_bytes(&mut bytes, &mut out, &mut implicit);
    Ok(out)
}

// ---------------------------------------------------------------------------
// Options: ECI, reader initialization, Macro PDF417

fn eci_codewords(eci: u32, out: &mut Vec<u16>) -> Result<()> {
    let word = |v: u32| u16::try_from(v).unwrap_or(0);
    match eci {
        0..=899 => out.extend([927, word(eci)]),
        900..=810_899 => {
            let v = eci - 900;
            out.extend([926, word(v / 900), word(v % 900)]);
        }
        810_900..=811_799 => out.extend([925, word(eci - 810_900)]),
        _ => return Err(Error::InvalidOption("ECI must be 0-811799".into())),
    }
    Ok(())
}

/// Macro control block: segment index, file id, segment count, and the last
/// segment terminator.
fn macro_codewords(index: u8, total: u8, id: u16, out: &mut Vec<u16>) -> Result<()> {
    if index == 0 || index > total {
        return Err(Error::InvalidOption(
            "structured append needs 1 <= index <= total".into(),
        ));
    }
    out.push(928);
    numeric_codewords(format!("{:05}", index - 1).as_bytes(), out);
    out.extend([id / 900, id % 900]);
    out.extend([923, 1]);
    numeric_codewords(total.to_string().as_bytes(), out);
    if index == total {
        out.push(922);
    }
    Ok(())
}

/// The data codewords of a symbol.
struct DataWords {
    words: Vec<u16>,
    /// Where `MicroPDF417` data begins in byte compaction without a latch; a
    /// 901 inserted there states the same.
    implicit_byte_at: Option<usize>,
}

/// Prefix (reader init, ECI), compacted data and Macro suffix.
fn data_codewords(data: &[u8], options: &Options, micro: bool) -> Result<DataWords> {
    if data.is_empty() {
        return Err(Error::InvalidData("PDF417 needs at least one byte".into()));
    }
    let mut words = Vec::new();
    if options.reader_init && !micro {
        words.push(921);
    }
    if let Some(eci) = options.eci {
        eci_codewords(eci, &mut words)?;
    }
    let start = words.len();
    words.extend(compact(data, micro)?);
    let implicit_byte_at = (micro && words[start] < 900).then_some(start);
    if let Some(crate::StructuredAppend { index, count, id }) = options.structured_append {
        macro_codewords(index, count, id, &mut words)?;
    }
    Ok(DataWords {
        words,
        implicit_byte_at,
    })
}

// ---------------------------------------------------------------------------
// PDF417

const START: u32 = 0x1_FEA8;
const STOP: u32 = 0x3_FA29;

pub(crate) fn push_bits(row: &mut Vec<bool>, value: u32, count: usize) {
    row.extend((0..count).rev().map(|i| (value >> i) & 1 == 1));
}

/// Copy each row of `rows` `repeat` times into a matrix.
fn stack_rows(rows: &[Vec<bool>], repeat: usize) -> BitMatrix {
    let width = rows[0].len();
    let mut matrix = BitMatrix::new(width, rows.len() * repeat);
    for (i, bits) in rows.iter().enumerate() {
        for y in i * repeat..(i + 1) * repeat {
            matrix.modules[y * width..(y + 1) * width].copy_from_slice(bits);
        }
    }
    matrix
}

/// Recommended error correction level for `data` codewords (spec Table E.1).
fn default_level(data: usize) -> usize {
    match data {
        0..=40 => 2,
        41..=160 => 3,
        161..=320 => 4,
        _ => 5,
    }
}

/// Columns and rows for `total` codewords, honouring forced values; the
/// automatic choice is the one closest to a 2:1 width to height ratio.
fn dimensions(total: usize, columns: Option<u8>, rows: Option<u8>) -> Result<(usize, usize)> {
    let fit = |c: usize| (c, total.div_ceil(c).max(3));
    let (c, r) = match (columns.map(usize::from), rows.map(usize::from)) {
        (Some(c), Some(r)) => (c, r),
        (Some(c), None) => fit(c),
        (None, Some(r)) => (total.div_ceil(r).max(1), r),
        (None, None) => (1..=30)
            .map(fit)
            .filter(|&(c, r)| r <= 90 && c * r <= 928)
            .min_by_key(|&(c, r)| (69 + 17 * c).abs_diff(6 * r))
            .ok_or(Error::DataTooLong)?,
    };
    if c > 30 || r > 90 || c * r < total {
        return Err(Error::DataTooLong);
    }
    // The length descriptor and pad words are codewords too, so they must stay
    // below 929.
    if c * r > 928 {
        return Err(Error::InvalidOption(
            "PDF417 columns x rows must not exceed 928 codewords".into(),
        ));
    }
    Ok((c, r))
}

fn full(data: &[u8], options: &Options) -> Result<SymbolKind> {
    if options.ecc.is_some_and(|e| e > 8) {
        return Err(Error::InvalidOption("PDF417 ECC level is 0-8".into()));
    }
    if options.columns.is_some_and(|c| !(1..=30).contains(&c)) {
        return Err(Error::InvalidOption("PDF417 columns are 1-30".into()));
    }
    if options.rows.is_some_and(|r| !(3..=90).contains(&r)) {
        return Err(Error::InvalidOption("PDF417 rows are 3-90".into()));
    }
    let mut words = data_codewords(data, options, false)?.words;
    let level = options
        .ecc
        .map_or_else(|| default_level(words.len() + 1), usize::from);
    let ecc_count = 2usize << level;
    let total = words.len() + 1 + ecc_count;
    if total > 928 {
        return Err(Error::DataTooLong);
    }
    let (cols, rows) = dimensions(total, options.columns, options.rows)?;
    // Length descriptor counts itself, the data and the padding, not the check words.
    let data_len = cols * rows - ecc_count;
    words.resize(data_len - 1, 900);
    words.insert(0, u16::try_from(data_len).unwrap_or(0));
    let check = pdf417_ecc(&words, ecc_count);
    words.extend(check);

    Ok(SymbolKind::Matrix(stack_rows(
        &full_rows(&words, cols, level),
        3,
    )))
}

/// Bit rows of a PDF417 symbol with error correction `level`: `words` holds
/// every codeword (data and check), `cols` per row.
pub(crate) fn full_rows(words: &[u16], cols: usize, level: usize) -> Vec<Vec<bool>> {
    let rows = words.len() / cols;
    let (rows_m1, level_cols) = (rows - 1, level * 3);
    (0..rows)
        .map(|row| {
            let cluster = row % 3;
            let base = 30 * (row / 3);
            let (left, right) = match cluster {
                0 => (base + rows_m1 / 3, base + cols - 1),
                1 => (base + level_cols + rows_m1 % 3, base + rows_m1 / 3),
                _ => (base + cols - 1, base + level_cols + rows_m1 % 3),
            };
            let mut bits = Vec::with_capacity(69 + 17 * cols);
            push_bits(&mut bits, START, 17);
            let code = |v: usize| tables::CODES[cluster][v];
            push_bits(&mut bits, code(left), 17);
            for &w in &words[row * cols..(row + 1) * cols] {
                push_bits(&mut bits, code(usize::from(w)), 17);
            }
            push_bits(&mut bits, code(right), 17);
            push_bits(&mut bits, STOP, 18);
            bits
        })
        .collect()
}

// ---------------------------------------------------------------------------
// MicroPDF417

/// Rows and check codewords of the 34 variants: 1 column (6), 2 (7), 3 (10), 4 (11).
pub(crate) const MICRO_ROWS: [u8; 34] = [
    11, 14, 17, 20, 24, 28, 8, 11, 14, 17, 20, 23, 26, 6, 8, 10, 12, 15, 20, 26, 32, 38, 44, 4, 6,
    8, 10, 12, 15, 20, 26, 32, 38, 44,
];
pub(crate) const MICRO_ECC: [u8; 34] = [
    7, 7, 7, 8, 8, 8, 8, 9, 9, 10, 11, 13, 15, 12, 14, 16, 18, 21, 26, 32, 38, 44, 50, 8, 12, 14,
    16, 18, 21, 26, 32, 38, 44, 50,
];

pub(crate) fn micro_columns(variant: usize) -> usize {
    match variant {
        0..=5 => 1,
        6..=12 => 2,
        13..=22 => 3,
        _ => 4,
    }
}

fn micro(data: &[u8], options: &Options) -> Result<SymbolKind> {
    if options.columns.is_some_and(|c| !(1..=4).contains(&c)) {
        return Err(Error::InvalidOption("MicroPDF417 columns are 1-4".into()));
    }
    let candidates: Vec<usize> = (0..34)
        .filter(|&v| {
            options
                .columns
                .is_none_or(|c| usize::from(c) == micro_columns(v))
                && options.rows.is_none_or(|r| r == MICRO_ROWS[v])
        })
        .collect();
    if candidates.is_empty() {
        return Err(Error::InvalidOption(
            "no MicroPDF417 size has these rows and columns".into(),
        ));
    }
    let DataWords {
        mut words,
        implicit_byte_at,
    } = data_codewords(data, options, true)?;
    let capacity =
        |v: usize| micro_columns(v) * usize::from(MICRO_ROWS[v]) - usize::from(MICRO_ECC[v]);
    let smallest = |length: usize| {
        candidates
            .iter()
            .copied()
            .filter(|&v| capacity(v) >= length)
            .min_by_key(|&v| capacity(v) + usize::from(MICRO_ECC[v]))
    };
    let variant = smallest(words.len()).ok_or(Error::DataTooLong)?;
    // MicroPDF417 starts in byte compaction (ISO/IEC 24728), but some readers
    // assume PDF417's text compaction: state the latch when the symbol that
    // holds the data has room for it.
    if let Some(at) = implicit_byte_at
        && smallest(words.len() + 1) == Some(variant)
    {
        words.insert(at, 901);
    }
    let ecc_count = usize::from(MICRO_ECC[variant]);
    words.resize(capacity(variant), 900);
    let check = pdf417_ecc(&words, ecc_count);
    words.extend(check);

    Ok(SymbolKind::Matrix(stack_rows(
        &micro_rows(&words, variant),
        2,
    )))
}

/// A ten-module row address pattern, by its number counted from zero.
fn push_pattern(bits: &mut Vec<bool>, table: &[usize; 52], number: usize) {
    let pattern = u32::try_from(table[number % 52]).expect("a ten-bit pattern");
    push_bits(bits, pattern, 10);
}

/// Bit rows of a `MicroPDF417` variant; `words` holds data and check codewords.
pub(crate) fn micro_rows(words: &[u16], variant: usize) -> Vec<Vec<bool>> {
    let rap = |offset: usize| micro_tables::RAP_START[variant + offset];
    rap_rows(
        words,
        micro_columns(variant),
        usize::from(MICRO_ROWS[variant]),
        true,
        (rap(0), rap(34), rap(68)),
        rap(102) / 3,
    )
}

/// Rows of `cols` codewords between a left row address pattern (optional), a
/// centre pattern in the middle of three or four columns and a right pattern.
/// `start` holds the first row's left, centre and right pattern numbers (1-52,
/// advancing one per row); the cluster advances from `start_cluster`.
pub(crate) fn rap_rows(
    words: &[u16],
    cols: usize,
    rows: usize,
    with_left: bool,
    start: (usize, usize, usize),
    start_cluster: usize,
) -> Vec<Vec<bool>> {
    let (left, centre, right) = start;
    (0..rows)
        .map(|row| {
            let cluster = (start_cluster + row) % 3;
            let mut bits = Vec::with_capacity(120);
            if with_left {
                push_pattern(&mut bits, &micro_tables::SIDE, left - 1 + row);
            }
            for col in 0..cols {
                if (cols == 3 && col == 1) || (cols == 4 && col == 2) {
                    push_pattern(&mut bits, &micro_tables::CENTRE, centre - 1 + row);
                }
                let w = words[row * cols + col];
                push_bits(&mut bits, tables::CODES[cluster][usize::from(w)], 17);
            }
            push_pattern(&mut bits, &micro_tables::SIDE, right - 1 + row);
            bits.push(true);
            bits
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn micro_states_the_byte_latch_when_it_fits() {
        // The smallest size, one column of eleven rows, holds four data words.
        let drawn = |data: &[u8]| match micro(data, &Options::default()).unwrap() {
            SymbolKind::Matrix(matrix) => matrix,
            _ => unreachable!(),
        };
        let expected = |data: &[u16]| {
            let mut words = data.to_vec();
            words.extend(pdf417_ecc(&words, usize::from(MICRO_ECC[0])));
            stack_rows(&micro_rows(&words, 0), 2)
        };
        assert_eq!(drawn(&[0x80, 0x81]), expected(&[901, 128, 129, 900]));
        // No room for the latch: the symbol keeps its size and starts in the
        // byte mode that MicroPDF417 implies.
        assert_eq!(
            drawn(&[0x80, 0x81, 0x82, 0x83]),
            expected(&[128, 129, 130, 131])
        );
    }

    #[test]
    fn rejects_more_than_928_codewords() {
        let options = Options {
            columns: Some(30),
            rows: Some(90),
            ..Options::default()
        };
        assert!(full(b"A", &options).is_err());
        assert_eq!(
            dimensions(928, None, None).map(|(c, r)| c * r <= 928),
            Ok(true)
        );
    }

    #[test]
    fn spec_example_text() {
        // ISO/IEC 15438 example: PDF417 -> 453 178 121 239.
        assert_eq!(compact(b"PDF417", false).unwrap(), [453, 178, 121, 239]);
    }

    #[test]
    fn numeric_lengths_table() {
        for (d, &want) in NUMERIC_LENGTHS.iter().enumerate().skip(1) {
            let mut dec = vec![0u32; d + 1];
            dec[0] = 1;
            let mut out = Vec::new();
            to_base900(&mut dec, &mut out);
            assert_eq!(out.len(), want as usize, "{d} digits");
        }
    }

    #[test]
    fn numeric_and_byte() {
        let mut w = Vec::new();
        numeric_codewords(b"000213298174000", &mut w);
        assert_eq!(w, [1, 624, 434, 632, 282, 200]);
        // Six bytes make five codewords; 924 latch when the count is a multiple of six.
        let w = compact(&[0x80, 1, 2, 3, 4, 5], false).unwrap();
        assert_eq!(w.len(), 6);
        assert_eq!(w[0], 924);
        let w = compact(&[0x80, 1], false).unwrap();
        assert_eq!(w, [901, 128, 1]);
    }

    #[test]
    fn eci_layout() {
        let eci = |v| {
            let mut w = Vec::new();
            eci_codewords(v, &mut w).unwrap();
            w
        };
        assert_eq!(eci(26), [927, 26]);
        assert_eq!(eci(900), [926, 0, 0]);
        assert_eq!(eci(12345), [926, 12, 645]);
        assert_eq!(eci(810_899), [926, 899, 899]);
        assert_eq!(eci(810_900), [925, 0]);
        assert_eq!(eci(811_799), [925, 899]);
        assert!(eci_codewords(811_800, &mut Vec::new()).is_err());
    }

    #[test]
    fn single_byte_in_text_uses_shift() {
        let w = compact(b"ab\x80cd", false).unwrap();
        assert!(w.contains(&913));
    }

    #[test]
    fn digits_prefer_numeric_when_long() {
        let w = compact(b"12345678901234567890", false).unwrap();
        assert_eq!(w[0], 902);
        let w = compact(b"1", false).unwrap();
        assert_ne!(w[0], 902);
    }

    #[test]
    fn sizes_and_options() {
        let o = Options::default();
        let SymbolKind::Matrix(m) = full(b"Hello", &o).unwrap() else {
            panic!()
        };
        assert_eq!(m.height % 3, 0);
        assert_eq!((m.width - 69) % 17, 0);
        let o = Options {
            columns: Some(3),
            rows: Some(10),
            ecc: Some(1),
            ..Options::default()
        };
        let SymbolKind::Matrix(m) = full(b"Hello", &o).unwrap() else {
            panic!()
        };
        assert_eq!((m.width, m.height), (69 + 3 * 17, 30));
        assert!(
            full(
                b"x",
                &Options {
                    ecc: Some(9),
                    ..Options::default()
                }
            )
            .is_err()
        );
        assert!(full(&[b'x'; 2000], &Options::default()).is_err());
    }
}
