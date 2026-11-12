//! Micro QR (M1-M4) and rMQR encoders, included from `qr.rs`.
//!
//! Micro QR: `options.version` 1-4, `options.ecc` 0 = L, 1 = M, 2 = Q (M4 only).
//! Without a version the smallest symbol that fits is used; without an ecc level
//! the default is M (with M1, which only detects errors, as the smallest choice).
//! An explicit version 1 accepts ecc `None`, 0 or 1. ECI, GS1 and structured
//! append do not exist in Micro QR and are rejected.
//!
//! rMQR: `options.version` 0-31 in ISO/IEC 23941 table order (R7x43 first, R17x139
//! last), default the smallest area that fits. `options.ecc` 0 or 1 selects level
//! M and 2 or 3 selects H (default M). `options.mask` is ignored (rMQR has one
//! fixed mask). ECI and GS1 are supported; structured append is rejected.

use super::{
    Grid, Modes, bch, codeword_bits, finish, gs1, interleave, push_eci, qr_pattern, to_u32,
};
use crate::bits::Bits;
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
    if o.eci.is_some() || o.gs1 || o.structured_append.is_some() {
        return Err(Error::InvalidOption(
            "Micro QR has no ECI, GS1 or structured append".into(),
        ));
    }
    if o.mask.is_some_and(|m| m > 3) {
        return Err(Error::InvalidOption("Micro QR mask must be 0-3".into()));
    }
    if o.ecc.is_some_and(|e| e > 2) {
        return Err(Error::InvalidOption("Micro QR ecc must be 0-2".into()));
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
        let all = interleave(&codewords, data_cw.div_ceil(1) + ecc_cw, 1);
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

const HEIGHT: [usize; 32] = [
    7, 7, 7, 7, 7, 9, 9, 9, 9, 9, 11, 11, 11, 11, 11, 11, 13, 13, 13, 13, 13, 13, 15, 15, 15, 15,
    15, 17, 17, 17, 17, 17,
];
const WIDTH: [usize; 32] = [
    43, 59, 77, 99, 139, 43, 59, 77, 99, 139, 27, 43, 59, 77, 99, 139, 27, 43, 59, 77, 99, 139, 43,
    59, 77, 99, 139, 43, 59, 77, 99, 139,
];
/// Data codewords: 32 sizes at level M, then 32 at level H.
const DATA_CODEWORDS: [usize; 64] = [
    6, 12, 20, 28, 44, 12, 21, 31, 42, 63, 7, 19, 31, 43, 57, 84, 12, 27, 38, 53, 73, 106, 33, 48,
    67, 88, 127, 39, 56, 78, 100, 152, 3, 7, 10, 14, 24, 7, 11, 17, 22, 33, 5, 11, 15, 23, 29, 42,
    7, 13, 20, 29, 35, 54, 15, 26, 31, 48, 69, 21, 28, 38, 56, 76,
];
const TOTAL_CODEWORDS: [usize; 32] = [
    13, 21, 32, 44, 68, 21, 33, 49, 66, 99, 15, 31, 47, 67, 89, 132, 21, 41, 60, 85, 113, 166, 51,
    74, 103, 136, 199, 61, 88, 122, 160, 232,
];
const NUMERIC_CCI: [usize; 32] = [
    4, 5, 6, 7, 7, 5, 6, 7, 7, 8, 4, 6, 7, 7, 8, 8, 5, 6, 7, 7, 8, 8, 7, 7, 8, 8, 9, 7, 8, 8, 8, 9,
];
const ALPHANUM_CCI: [usize; 32] = [
    3, 5, 5, 6, 6, 5, 5, 6, 6, 7, 4, 5, 6, 6, 7, 7, 5, 6, 6, 7, 7, 8, 6, 7, 7, 7, 8, 6, 7, 7, 8, 8,
];
const KANJI_CCI: [usize; 32] = [
    2, 3, 4, 5, 5, 3, 4, 5, 5, 6, 2, 4, 5, 5, 6, 6, 3, 5, 5, 6, 6, 7, 5, 5, 6, 6, 7, 5, 6, 6, 6, 7,
];
const BYTE_CCI: [usize; 32] = [
    3, 4, 5, 5, 6, 4, 5, 5, 6, 6, 3, 5, 5, 6, 6, 7, 4, 5, 6, 6, 7, 7, 6, 6, 7, 7, 7, 6, 6, 7, 7, 8,
];
/// Error-correction blocks, level M sizes then level H sizes.
const RMQR_BLOCKS: [usize; 64] = [
    1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 1, 1, 1, 1, 2, 2, 1, 1, 1, 2, 2, 3, 1, 1, 2, 2, 3, 1, 2, 2, 3, 4,
    1, 1, 1, 1, 2, 1, 1, 2, 2, 3, 1, 1, 2, 2, 2, 3, 1, 1, 2, 2, 3, 4, 2, 2, 3, 4, 5, 2, 2, 3, 4, 6,
];
/// Alignment pattern columns of the widths 43, 59, 77, 99 and 139 (four each).
const ALIGNMENT: [usize; 20] = [
    21, 0, 0, 0, 19, 39, 0, 0, 25, 51, 0, 0, 23, 49, 75, 0, 27, 55, 83, 111,
];
/// 18-bit format words (left copy, then right copy) by `size + 32 * (level H)`.
const FORMAT_LEFT: [u32; 64] = [
    129_714, 124_311, 121_821, 115_960, 112_748, 108_361, 104_707, 99878, 98062, 90155, 89697,
    82244, 81360, 74485, 72895, 66458, 61898, 61167, 53413, 53120, 45844, 44081, 37499, 36190,
    29814, 27475, 21785, 19004, 13992, 10637, 6087, 2274, 258_919, 257_090, 250_376, 249_133,
    242_105, 241_308, 233_686, 233_459, 227_035, 223_742, 219_060, 215_185, 209_925, 207_648,
    202_090, 199_247, 194_591, 190_266, 186_736, 181_845, 178_881, 173_540, 170_926, 165_003,
    163_235, 156_294, 154_828, 148_457, 147_325, 139_352, 138_770, 131_383,
];
const FORMAT_RIGHT: [u32; 64] = [
    133_755, 136_542, 142_100, 144_433, 149_669, 153_472, 158_154, 161_519, 167_879, 168_162,
    175_784, 176_525, 183_577, 184_892, 191_606, 193_363, 196_867, 204_326, 204_908, 212_809,
    213_981, 220_408, 221_874, 228_759, 230_591, 236_442, 239_056, 244_469, 247_393, 252_228,
    255_758, 260_139, 942, 7307, 8897, 15844, 16752, 24149, 24607, 32570, 34322, 39223, 42877,
    47192, 50380, 56297, 58787, 64134, 67798, 71667, 76217, 79516, 84488, 87341, 93031, 95298,
    101_738, 102_991, 109_573, 111_392, 118_708, 118_929, 126_683, 127_486,
];

pub(super) fn rmqr(data: &[u8], o: &Options) -> Result<BitMatrix> {
    if o.structured_append.is_some() {
        return Err(Error::InvalidOption("rMQR has no structured append".into()));
    }
    let high = match o.ecc {
        None | Some(0 | 1) => false,
        Some(2 | 3) => true,
        Some(_) => return Err(Error::InvalidOption("rMQR ecc must be 0-3".into())),
    };
    let mut sizes: Vec<usize> = match o.version {
        None => (0..32).collect(),
        Some(v @ 0..=31) => vec![usize::from(v)],
        Some(_) => return Err(Error::InvalidOption("rMQR version must be 0-31".into())),
    };
    sizes.sort_by_key(|&s| (WIDTH[s] * HEIGHT[s], s));
    let payload = super::sjis_units(
        &if o.gs1 {
            gs1::parse(data)?
        } else {
            data.to_vec()
        },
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
            version: Some(31),
            ..Options::default()
        };
        let m = rmqr(b"1", &v).unwrap();
        assert_eq!((m.width, m.height), (139, 17));
    }
}
