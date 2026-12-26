//! Micro QR (M1-M4) and rMQR encoders, included from `qr.rs`.
//!
//! Micro QR: `options.version` 1-4, `options.ecc` 0 = L, 1 = M, 2 = Q (M4 only).
//! Without a version the smallest symbol that fits is used; without an ecc level
//! the default is M (with M1, which only detects errors, as the smallest choice).
//! An explicit version 1 accepts ecc `None`, 0 or 1.
//!
//! rMQR: `options.rows` (7-17) and `options.columns` (27-139) in modules pick
//! the size; default the smallest area that fits. `options.ecc` 1 is level M
//! (default) and 3 is level H, numbered as in QR.

use super::{
    Grid, Modes, bch, codeword_bits, finish, gs1, interleave, push_eci, qr_pattern, to_u32,
};
use crate::bits::Bits;
use crate::rmqr_tables::{
    ALPHANUM_CCI, BLOCKS as RMQR_BLOCKS, BYTE_CCI, DATA_CODEWORDS, FORMAT_INFO_LEFT as FORMAT_LEFT,
    FORMAT_INFO_RIGHT as FORMAT_RIGHT, HEIGHT, KANJI_CCI, NUMERIC_CCI, TABLE_D1 as ALIGNMENT,
    TOTAL_CODEWORDS, WIDTH,
};
use crate::symbol::BitMatrix;
use crate::{Error, Options, Result};

/// (version, level, data codewords, ecc codewords, data bits) by symbol number.
const MICRO: [(usize, usize, usize, usize, usize); 8] = [
    (1, 0, 3, 2, 20),
    (2, 0, 5, 5, 40),
    (2, 1, 4, 6, 32),
    (3, 0, 11, 6, 84),
    (3, 1, 9, 8, 68),
    (4, 0, 16, 8, 128),
    (4, 1, 14, 10, 112),
    (4, 2, 10, 14, 80),
];
/// QR mask patterns used by the four Micro QR masks.
const MICRO_MASKS: [u8; 4] = [1, 4, 6, 7];

pub(super) fn micro(data: &[u8], o: &Options) -> Result<BitMatrix> {
    if o.mask.is_some_and(|m| m > 3) {
        return Err(Error::InvalidOption("Micro QR mask must be 0-3".into()));
    }
    if o.ecc.is_some_and(|e| e > 2) {
        return Err(Error::InvalidOption(
            "Micro QR `ecc` must be L, M or Q (0-2)".into(),
        ));
    }
    if o.version.is_some_and(|v| !(1..=4).contains(&v)) {
        return Err(Error::InvalidOption("Micro QR version must be 1-4".into()));
    }
    let units = super::sjis_units(data, o.multibyte);
    let mut matched = false;
    for (symbol, &(version, level, data_cw, ecc_cw, data_bits)) in MICRO.iter().enumerate() {
        let wanted = o.version.is_none_or(|v| usize::from(v) == version);
        let level_ok = match o.ecc {
            _ if version == 1 => o.version == Some(1) || (o.ecc.is_none() && o.version.is_none()),
            None => level == 1 || (level == 0 && version == 1),
            Some(e) => usize::from(e) == level,
        };
        let ecc_ok = version != 1 || o.ecc.is_none_or(|e| e <= 1);
        if !(wanted && level_ok && ecc_ok) {
            continue;
        }
        matched = true;
        let modes = Modes {
            indicator_bits: version - 1,
            indicator: [0, 1, 2, 3],
            count_bits: [
                Some([3, 4, 5, 6][version - 1]),
                (version >= 2).then(|| [3, 4, 5][version - 2]),
                (version >= 3).then(|| [4, 5][version - 3]),
                (version >= 3).then(|| [3, 4][version - 3]),
            ],
        };
        let Some((segs, bits)) = modes.plan(&units, false) else {
            continue;
        };
        if bits > data_bits {
            continue;
        }
        let mut stream = Bits::new();
        modes.write(&mut stream, &units, &segs, false);
        let codewords = finish(stream, data_bits, 2 * version + 1);
        let all = interleave(&codewords, data_cw + ecc_cw, 1);
        let mut payload = codeword_bits(&all[..data_cw])[..data_bits].to_vec();
        payload.extend(codeword_bits(&all[data_cw..]));
        return Ok(micro_matrix(version, symbol, &payload, o.mask));
    }
    Err(if matched {
        Error::DataTooLong
    } else {
        Error::InvalidOption("no Micro QR symbol has this version and ecc level".into())
    })
}

fn micro_matrix(version: usize, symbol: usize, payload: &[bool], mask: Option<u8>) -> BitMatrix {
    let side = 9 + 2 * version;
    let mut grid = Grid::new(side, side);
    for i in 8..side {
        grid.set(i, 0, i % 2 == 0);
        grid.set(0, i, i % 2 == 0);
    }
    for y in 0..8usize {
        for x in 0..8usize {
            let dist = x.abs_diff(3).max(y.abs_diff(3));
            grid.set(x, y, dist != 2 && dist < 4);
        }
    }
    for i in 1..9 {
        grid.set(i, 8, false);
        grid.set(8, i, false);
    }
    grid.place(payload, side - 1, false);
    let mut best: Option<(usize, u8, Grid)> = None;
    for number in mask.map_or(0..4, |m| m..m + 1) {
        let mut trial = grid.clone();
        trial.mask(|x, y| qr_pattern(MICRO_MASKS[usize::from(number)], x, y));
        let sum1 = (1..side).filter(|&y| trial.dark(side - 1, y)).count();
        let sum2 = (1..side).filter(|&x| trial.dark(x, side - 1)).count();
        let score = sum1.min(sum2) * 16 + sum1.max(sum2);
        if best.as_ref().is_none_or(|(s, ..)| score > *s) {
            best = Some((score, number, trial));
        }
    }
    let (_, number, mut trial) = best.unwrap_or((0, 0, grid));
    let word = micro_format_word(symbol, number);
    for i in 0..15 {
        let (x, y) = if i < 8 { (i + 1, 8) } else { (8, 15 - i) };
        trial.set(x, y, (word >> (14 - i)) & 1 == 1);
    }
    trial.into_matrix()
}

fn micro_format_word(symbol: usize, mask: u8) -> u32 {
    bch(to_u32(symbol) << 2 | u32::from(mask), 5, 0x537, 10) ^ 0x4445
}

// -------------------------------------------------------------------- rMQR

pub(super) fn rmqr(data: &[u8], o: &Options) -> Result<BitMatrix> {
    let high = match o.ecc {
        None | Some(1) => false,
        Some(3) => true,
        Some(_) => {
            return Err(Error::InvalidOption(
                "rMQR `ecc` must be M (1) or H (3)".into(),
            ));
        }
    };
    let mut sizes: Vec<usize> = (0..32)
        .filter(|&s| {
            o.rows.is_none_or(|r| usize::from(r) == HEIGHT[s])
                && o.columns.is_none_or(|c| usize::from(c) == WIDTH[s])
        })
        .collect();
    if sizes.is_empty() {
        return Err(Error::InvalidOption(
            "no rMQR size has these rows and columns (R7x43 to R17x139)".into(),
        ));
    }
    sizes.sort_by_key(|&s| (WIDTH[s] * HEIGHT[s], s));
    let payload = super::sjis_units(
        &gs1::payload(data, o.gs1)?,
        o.multibyte || o.eci == Some(20),
    );
    let mut prefix = Bits::new();
    if o.gs1 {
        prefix.push(5, 3);
    }
    if let Some(eci) = o.eci {
        push_eci(&mut prefix, 3, eci)?;
    }
    for size in sizes {
        let modes = Modes {
            indicator_bits: 3,
            indicator: [1, 2, 3, 4],
            count_bits: [
                Some(NUMERIC_CCI[size]),
                Some(ALPHANUM_CCI[size]),
                Some(BYTE_CCI[size]),
                Some(KANJI_CCI[size]),
            ],
        };
        let Some((segs, bits)) = modes.plan(&payload, o.gs1) else {
            continue;
        };
        let index = size + 32 * usize::from(high);
        let capacity = DATA_CODEWORDS[index] * 8;
        if prefix.len() + bits > capacity {
            continue;
        }
        let mut stream = prefix.clone();
        modes.write(&mut stream, &payload, &segs, o.gs1);
        let codewords = finish(stream, capacity, 3);
        let all = interleave(&codewords, TOTAL_CODEWORDS[size], RMQR_BLOCKS[index]);
        return Ok(rmqr_matrix(size, index, &all));
    }
    Err(Error::DataTooLong)
}

fn format_position(bit: usize, w: usize, h: usize, right: bool) -> (usize, usize) {
    match (right, bit < 15) {
        (true, true) => (w - 8 + bit / 5, h - 6 + bit % 5),
        (true, false) => (w - 5 + bit - 15, h - 6),
        (false, true) => (8 + bit / 5, 1 + bit % 5),
        (false, false) => (11, 1 + bit - 15),
    }
}

/// Function patterns of rMQR size `size` (format information excluded).
fn rmqr_frame(size: usize) -> Grid {
    let (w, h) = (WIDTH[size], HEIGHT[size]);
    let mut g = Grid::new(w, h);
    for x in 0..w {
        g.set(x, 0, x % 2 == 0);
        g.set(x, h - 1, x % 2 == 0);
    }
    for y in 0..h {
        g.set(0, y, y % 2 == 0);
        g.set(w - 1, y, y % 2 == 0);
    }
    // Corner marks, top right and bottom left.
    for x in w - 3..w {
        g.set(x, 0, true);
    }
    g.set(w - 1, 1, true);
    g.set(w - 2, 1, false);
    for x in 0..3 {
        g.set(x, h - 1, true);
    }
    g.set(0, h - 2, true);
    g.set(1, h - 2, false);
    if let Some(group) = WIDTH[..5].iter().position(|&width| width == w) {
        for &x in ALIGNMENT[group * 4..group * 4 + 4]
            .iter()
            .filter(|&&x| x != 0)
        {
            for y in 0..h {
                g.set(x, y, y % 2 == 0);
            }
            for (row, centre) in [(0, false), (1, true), (2, false)] {
                for y in [row, h - 1 - row] {
                    g.set(x - 1, y, true);
                    g.set(x, y, !centre);
                    g.set(x + 1, y, true);
                }
            }
        }
    }
    for y in h - 5..h {
        for x in w - 5..w {
            let dist = x.abs_diff(w - 3).max(y.abs_diff(h - 3));
            g.set(x, y, dist != 1);
        }
    }
    for y in 0..h.min(8) {
        for x in 0..8usize {
            let dist = x.abs_diff(3).max(y.abs_diff(3));
            g.set(x, y, dist != 2 && dist < 4);
        }
    }
    g
}

fn rmqr_matrix(size: usize, index: usize, codewords: &[u8]) -> BitMatrix {
    let (width, height) = (WIDTH[size], HEIGHT[size]);
    let mut grid = rmqr_frame(size);
    for (right, code) in [(false, FORMAT_LEFT[index]), (true, FORMAT_RIGHT[index])] {
        for bit in 0..18 {
            let (x, y) = format_position(bit, width, height, right);
            grid.set(x, y, (code >> bit) & 1 == 1);
        }
    }
    grid.place(&codeword_bits(codewords), width - 2, false);
    grid.mask(|x, y| (y / 2 + x / 3) % 2 == 0);
    grid.into_matrix()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn micro_format_words() {
        // Symbol 0, mask 0 and the largest word of the reader's table.
        assert_eq!(micro_format_word(0, 0), 0x4445);
        assert_eq!(micro_format_word(7, 3), bch(31, 5, 0x537, 10) ^ 0x4445);
    }

    #[test]
    fn rmqr_format_words_follow_the_bch_code() {
        for index in 0..64 {
            let data = to_u32(index);
            let word = bch(data, 6, 0x1F25, 12);
            assert_eq!(word ^ 0x1FAB2, FORMAT_LEFT[index], "left {index}");
            assert_eq!(word ^ 0x20A7B, FORMAT_RIGHT[index], "right {index}");
        }
    }

    #[test]
    fn symbol_sizes() {
        let o = Options::default();
        assert_eq!(micro(b"12345", &o).unwrap().width, 11);
        assert_eq!(micro(b"AB12", &o).unwrap().width, 13);
        let m = rmqr(b"1", &o).unwrap();
        assert_eq!((m.width, m.height), (27, 11));
        let v = Options {
            rows: Some(17),
            columns: Some(139),
            ..Options::default()
        };
        let m = rmqr(b"1", &v).unwrap();
        assert_eq!((m.width, m.height), (139, 17));
    }
}
