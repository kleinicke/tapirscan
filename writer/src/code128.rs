//! Code 128 and GS1-128 with the shortest code set sequence.

use crate::symbol::{Linear, SymbolKind};
use crate::{Encoded, Error, Options, Result, gs1};

pub(crate) const PATTERNS: [&[u8; 6]; 107] = [
    b"212222", b"222122", b"222221", b"121223", b"121322", b"131222", b"122213", b"122312",
    b"132212", b"221213", b"221312", b"231212", b"112232", b"122132", b"122231", b"113222",
    b"123122", b"123221", b"223211", b"221132", b"221231", b"213212", b"223112", b"312131",
    b"311222", b"321122", b"321221", b"312212", b"322112", b"322211", b"212123", b"212321",
    b"232121", b"111323", b"131123", b"131321", b"112313", b"132113", b"132311", b"211313",
    b"231113", b"231311", b"112133", b"112331", b"132131", b"113123", b"113321", b"133121",
    b"313121", b"211331", b"231131", b"213113", b"213311", b"213131", b"311123", b"311321",
    b"331121", b"312113", b"312311", b"332111", b"314111", b"221411", b"431111", b"111224",
    b"111422", b"121124", b"121421", b"141122", b"141221", b"112214", b"112412", b"122114",
    b"122411", b"142112", b"142211", b"241211", b"221114", b"413111", b"241112", b"134111",
    b"111242", b"121142", b"121241", b"114212", b"124112", b"124211", b"411212", b"421112",
    b"421211", b"212141", b"214121", b"412121", b"111143", b"111341", b"131141", b"114113",
    b"114311", b"411113", b"411311", b"113141", b"114131", b"311141", b"411131", b"211412",
    b"211214", b"211232", b"233111",
];

const FNC1: u8 = 102;
const FNC3: u8 = 96;
const SHIFT: u8 = 98;
const START: [u8; 3] = [103, 104, 105];
/// Latch codewords: `LATCH[to]` (C=99, B=100, A=101).
const LATCH: [u8; 3] = [101, 100, 99];
const A: usize = 0;
const B: usize = 1;
const C: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Fnc1,
    Byte(u8),
}

/// Codeword of `byte` (low seven bits) in set A or B, if it has one.
fn value(byte: u8, set: usize) -> Option<u8> {
    let c = byte & 0x7f;
    match set {
        A if c < 0x20 => Some(c + 64),
        A if c < 0x60 => Some(c - 0x20),
        B if c >= 0x20 => Some(c - 0x20),
        _ => None,
    }
}

fn fnc4(set: usize) -> u8 {
    if set == A { 101 } else { 100 }
}

fn digit_pair(items: &[Item], i: usize) -> Option<u8> {
    match (items.get(i), items.get(i + 1)) {
        (Some(Item::Byte(a)), Some(Item::Byte(b))) if a.is_ascii_digit() && b.is_ascii_digit() => {
            Some((a - b'0') * 10 + (b - b'0'))
        }
        _ => None,
    }
}

/// Codewords (without start, check and stop) for `items` and the start set.
fn codewords(items: &[Item], reader_init: bool) -> (usize, Vec<u8>) {
    const INF: u32 = u32::MAX / 4;
    let n = items.len();
    // enc[i][s]: fewest codewords for items[i..] when already in set s.
    let mut enc = vec![[INF; 3]; n + 1];
    enc[n] = [0; 3];
    let mut best = vec![[INF; 3]; n + 1];
    best[n] = [0; 3];
    for i in (0..n).rev() {
        for s in 0..3 {
            let mut cost = INF;
            if s == C {
                if items[i] == Item::Fnc1 {
                    cost = 1 + best[i + 1][C];
                } else if digit_pair(items, i).is_some() {
                    cost = 1 + best[i + 2][C];
                }
            } else {
                match items[i] {
                    Item::Fnc1 => cost = 1 + best[i + 1][s],
                    Item::Byte(b) => {
                        let ext = u32::from(b >= 0x80);
                        if value(b, s).is_some() {
                            cost = 1 + ext + best[i + 1][s];
                        } else if value(b, 1 - s).is_some() {
                            cost = 2 + ext + best[i + 1][s];
                        }
                    }
                }
            }
            enc[i][s] = cost;
        }
        for (s, slot) in best[i].iter_mut().enumerate() {
            *slot = (0..3)
                .map(|t| enc[i][t] + u32::from(t != s))
                .min()
                .unwrap_or(INF);
        }
    }
    let starts: &[usize] = if reader_init { &[A, B] } else { &[A, B, C] };
    let mut set = *starts
        .iter()
        .min_by_key(|&&s| (enc[0][s], usize::from(s == A)))
        .unwrap_or(&B);
    let start = set;
    let mut out = Vec::with_capacity(n + 4);
    if reader_init {
        out.push(FNC3);
    }
    let mut i = 0;
    while i < n {
        if enc[i][set] > best[i][set] {
            let t = (0..3)
                .find(|&t| t != set && enc[i][t] + 1 == best[i][set])
                .unwrap_or(set);
            out.push(LATCH[t]);
            set = t;
        }
        match items[i] {
            Item::Fnc1 => {
                out.push(FNC1);
                i += 1;
            }
            Item::Byte(_) if set == C => {
                out.push(digit_pair(items, i).unwrap_or(0));
                i += 2;
            }
            Item::Byte(b) => {
                if b >= 0x80 {
                    out.push(fnc4(set));
                }
                if let Some(v) = value(b, set) {
                    out.push(v);
                } else {
                    out.push(SHIFT);
                    out.push(value(b, 1 - set).unwrap_or(0));
                }
                i += 1;
            }
        }
    }
    (start, out)
}

/// Zint's minimal Code 128 encodation of GS1 data (sets B and C only): the
/// same glyph count as [`codewords`] but ties go to set C first. Returns the
/// start code, the codewords after it and whether the final set is C.
fn gs1_zint_codewords(src: &[u8]) -> (u8, Vec<u8>, bool) {
    // memo[i][p] = (fewest glyphs for src[i..] after prior set p (0 start,
    // 1 B, 2 C), set to use at i). Filled backwards: entry i only needs
    // entries after it.
    let mut memo = vec![[(0u32, 0usize); 3]; src.len()];
    for i in (0..src.len()).rev() {
        let fnc1 = src[i] == gs1::FNC1;
        let can_c =
            fnc1 || (src[i].is_ascii_digit() && src.get(i + 1).is_some_and(u8::is_ascii_digit));
        for prior in 0..3 {
            let mut best = (u32::MAX, 0);
            for set in [C, B] {
                let step = if set == C {
                    if !can_c {
                        continue;
                    }
                    2 - usize::from(fnc1)
                } else {
                    1
                };
                let rest = memo.get(i + step).map_or(0, |m| m[set].0);
                let c = 1 + u32::from(prior != set) + rest;
                if c < best.0 {
                    best = (c, set);
                }
            }
            memo[i][prior] = best;
        }
    }
    let mut set = 0;
    let mut start: u8 = START[B];
    let mut out = Vec::new();
    let mut i = 0;
    while i < src.len() {
        let mode = memo[i][set].1;
        if set == 0 {
            start = START[mode];
        } else if mode != set {
            out.push(LATCH[mode]);
        }
        set = mode;
        if src[i] == gs1::FNC1 {
            out.push(FNC1);
            i += 1;
        } else if set == C {
            out.push((src[i] - b'0') * 10 + src[i + 1] - b'0');
            i += 2;
        } else {
            out.push(value(src[i], B).unwrap_or(0));
            i += 1;
        }
    }
    (start, out, set == C)
}

/// Element widths of start + `codewords` with the check character, the stop
/// pattern and its final bar appended. `codewords` starts with the start code.
fn widths(mut codewords: Vec<u8>) -> Vec<u8> {
    let check = (1u32..)
        .zip(&codewords[1..])
        .map(|(weight, &v)| weight * u32::from(v))
        .sum::<u32>()
        + u32::from(codewords[0]);
    codewords.push(u8::try_from(check % 103).expect("below 103"));
    codewords.push(106);
    let mut widths: Vec<u8> = codewords
        .iter()
        .flat_map(|&v| PATTERNS[usize::from(v)].iter().map(|w| w - b'0'))
        .collect();
    widths.push(2);
    widths
}

/// GS1-128 element widths (starting with a bar, ending with the stop's
/// final bar) for the linear part of a GS1 Composite symbol, as Zint writes
/// it: sets B and C only, and a linkage character before the check
/// character. `cc_mode` is 1 or 2 (CC-A/CC-B) or 3 (CC-C).
pub(crate) fn gs1_composite_widths(parsed: &[u8], cc_mode: u8) -> Result<Vec<u8>> {
    let mut src = vec![gs1::FNC1];
    src.extend_from_slice(parsed);
    let (start, cws, final_c) = gs1_zint_codewords(&src);
    let linkage = match (cc_mode, final_c) {
        (3, false) => 101,
        (3, true) => 100,
        (_, false) => 99,
        (_, true) => 101,
    };
    let mut all = Vec::with_capacity(cws.len() + 5);
    all.push(start);
    all.extend_from_slice(&cws);
    all.push(linkage);
    if all.len() > 102 {
        return Err(Error::DataTooLong);
    }
    Ok(widths(all))
}

pub(crate) fn encode(data: &[u8], options: &Options) -> Result<Encoded> {
    let items: Vec<Item> = if options.gs1 {
        let parsed = gs1::parse(data)?;
        std::iter::once(Item::Fnc1)
            .chain(parsed.iter().map(|&b| {
                if b == gs1::FNC1 {
                    Item::Fnc1
                } else {
                    Item::Byte(b)
                }
            }))
            .collect()
    } else {
        data.iter().map(|&b| Item::Byte(b)).collect()
    };
    if items.is_empty() {
        return Err(Error::InvalidData(
            "Code 128 needs at least one character".into(),
        ));
    }
    let (start, cws) = codewords(&items, options.reader_init);
    let mut all = Vec::with_capacity(cws.len() + 3);
    all.push(START[start]);
    all.extend_from_slice(&cws);
    // Zint's limit: 102 symbol characters before the check character.
    if all.len() > 102 {
        return Err(Error::DataTooLong);
    }
    let widths = widths(all);
    let text = String::from_utf8_lossy(data).into_owned();
    Ok((
        SymbolKind::Linear(Linear::new(widths, Linear::DEFAULT_HEIGHT)),
        text,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cw(s: &[u8]) -> (usize, Vec<u8>) {
        codewords(&s.iter().map(|&b| Item::Byte(b)).collect::<Vec<_>>(), false)
    }

    #[test]
    fn length_limit_matches_zint() {
        let o = Options::default();
        assert!(encode(&[b'A'; 101], &o).is_ok());
        assert!(matches!(encode(&[b'A'; 102], &o), Err(Error::DataTooLong)));
        assert!(encode(&[b'1'; 202], &o).is_ok());
        assert!(matches!(encode(&[b'1'; 204], &o), Err(Error::DataTooLong)));
    }

    #[test]
    fn digits_use_set_c() {
        assert_eq!(cw(b"123456"), (C, vec![12, 34, 56]));
        // Odd count: one digit in B is no longer than a latch.
        assert_eq!(cw(b"12345").1.len(), 4);
    }

    #[test]
    fn mixed_switches_sets() {
        let (start, out) = cw(b"AB1234567890");
        assert_eq!(start, B);
        assert_eq!(out, vec![33, 34, 99, 12, 34, 56, 78, 90]);
        let (start, out) = cw(b"a\nb");
        assert_eq!(start, B);
        assert_eq!(out, vec![65, SHIFT, 74, 66]);
    }
}
