//! Independent Micro QR (M1-M4) matrix decoder, ISO/IEC 18004.
//!
//! A Micro QR symbol has one finder in its top-left corner, timing patterns along
//! row 0 and column 0, and 15 format bits beside the finder that name the symbol
//! (version and error correction level) and one of four data masks. Data and error
//! correction form a single Reed-Solomon block; M1 and M3 end their data with a
//! four-bit codeword. Symbols with little error correction must also show the
//! standard pad codewords, which keeps random grids from passing as M1/M2 reads.
use crate::multiformat::bit_reader::BitReader;
use crate::multiformat::qr::Payload;
use crate::multiformat::{encoding, qr, reed_solomon};

/// (version, data codewords, error correction codewords, data bits) per symbol number.
const SYMBOLS: [(usize, usize, usize, usize); 8] = [
    (1, 3, 2, 20),
    (2, 5, 5, 40),
    (2, 4, 6, 32),
    (3, 11, 6, 84),
    (3, 9, 8, 68),
    (4, 16, 8, 128),
    (4, 14, 10, 112),
    (4, 10, 14, 80),
];
/// Wrong codewords that each symbol corrects by the standard: M1 only detects errors, and M2,
/// M3-L and M4-L keep some of their codewords for that.
const CORRECTED: [usize; 8] = [0, 1, 2, 2, 4, 3, 5, 7];
/// QR mask patterns of the four Micro QR masks.
const MASKS: [usize; 4] = [1, 4, 6, 7];
/// The format words of `symbol number << 2 | mask`.
const FORMAT_WORDS: [u16; 32] = qr::format_words(0x4445);

/// Module (column, row) of format bit `i`, most significant first.
pub const fn format_position(i: usize) -> (usize, usize) {
    if i < 8 { (i + 1, 8) } else { (8, 15 - i) }
}

/// Symbol number, mask and bit distance of the closest format word; `None` when
/// two words are equally close.
pub fn read_format(word: u16) -> Option<(usize, usize, u32)> {
    let distances = FORMAT_WORDS.iter().map(|code| (word ^ code).count_ones());
    let (data, errors) = qr::nearest(distances)?;
    Some((data >> 2, data & 3, errors))
}

/// Side length of symbol number `symbol`.
pub fn size(symbol: usize) -> usize {
    9 + 2 * SYMBOLS[symbol].0
}

fn is_function(x: usize, y: usize) -> bool {
    x == 0 || y == 0 || (x <= 8 && y <= 8)
}

/// Data module order: two-column zigzags from the bottom right, as in QR.
fn layout(n: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut upward = true;
    let mut right = n - 1;
    while right >= 2 {
        for k in 0..n {
            let y = if upward { n - 1 - k } else { k };
            for x in [right, right - 1] {
                if !is_function(x, y) {
                    out.push((x, y));
                }
            }
        }
        upward = !upward;
        right -= 2;
    }
    out
}

/// Segments of the corrected data stream; returns bytes, text and the bit
/// position after the terminator.
fn parse(data: &[u8], version: usize, data_bits: usize) -> Option<(Vec<u8>, String, usize)> {
    let mut bits = BitReader::with_end(data, data_bits);
    let terminator = 2 * version + 1;
    let mut bytes = Vec::new();
    let mut segments = Vec::new();
    loop {
        let left = bits.remaining();
        if left == 0 {
            break;
        }
        let mut peek = bits;
        if peek.take(terminator.min(left))? == 0 {
            bits = peek;
            break;
        }
        let mode = bits.take(version - 1)?;
        let count_bits = match mode {
            0 => [3, 4, 5, 6][version - 1],
            1 if version >= 2 => [3, 4, 5][version - 2],
            2 if version >= 3 => [4, 5][version - 3],
            3 if version >= 3 => [3, 4][version - 3],
            _ => return None,
        };
        let count = bits.take(count_bits)?;
        let mode = [1, 2, 4, 8][mode];
        let segment = qr::segment(&mut bits, mode, count)?;
        bytes.extend(&segment);
        // Micro QR has no ECI.
        segments.push((mode, None, segment));
    }
    if bytes.is_empty() {
        return None;
    }
    // Shift JIS is not guessed for byte data: Micro QR has a kanji mode for it.
    let text = qr::text(&segments, encoding::decode_segment)?;
    Some((bytes, text, bits.position()))
}

/// Whether the data after the terminator is the standard padding: zero bits to the
/// codeword boundary, then alternating 0xEC/0x11 codewords and a zero half codeword.
fn padded(data: &[u8], data_bits: usize, mut at: usize) -> bool {
    let bit = |i: usize| (data[i / 8] >> (7 - i % 8)) & 1;
    while !at.is_multiple_of(8) && at < data_bits {
        if bit(at) != 0 {
            return false;
        }
        at += 1;
    }
    let mut pad = 0xEC;
    while at + 8 <= data_bits {
        if data[at / 8] != pad {
            return false;
        }
        pad ^= 0xEC ^ 0x11;
        at += 8;
    }
    (at..data_bits).all(|i| bit(i) == 0)
}

/// Bits of codeword `i` of symbol number `symbol`: the last data codeword of some has four.
fn width(symbol: usize, i: usize) -> usize {
    let (_, data_count, _, data_bits) = SYMBOLS[symbol];
    if data_bits % 8 != 0 && i == data_count - 1 {
        4
    } else {
        8
    }
}

/// [`decode_matrix`] for modules that are `sure` from 0 to 1. Where it fails, the codewords
/// with the least sure modules count as unknown, one more every time, until only two are left
/// to check the others.
pub fn decode_unsure(
    matrix: &[bool],
    sure: &[f32],
    n: usize,
    symbol: usize,
    mask: usize,
) -> Option<Payload> {
    if let Some(read) = decode_matrix(matrix, n, symbol, mask) {
        return Some(read);
    }
    let (_, data_count, ecc, _) = *SYMBOLS.get(symbol)?;
    let mut cells = layout(n).into_iter().map(|(x, y)| sure[y * n + x]);
    let mut words: Vec<(f32, usize)> = (0..data_count + ecc)
        .map(|i| {
            let modules = cells.by_ref().take(width(symbol, i));
            (modules.fold(1., f32::min), i)
        })
        .collect();
    words.sort_by(|a, b| a.0.total_cmp(&b.0));
    let words: Vec<usize> = words.into_iter().map(|(_, i)| i).collect();
    (1..=ecc - 2).find_map(|count| decode(matrix, n, symbol, mask, &words[..count]))
}

/// Decode a sampled `n`×`n` Micro QR grid (row-major, true = dark) whose format
/// bits name `symbol` and `mask`.
pub fn decode_matrix(matrix: &[bool], n: usize, symbol: usize, mask: usize) -> Option<Payload> {
    decode(matrix, n, symbol, mask, &[])
}

/// Decode a grid as [`decode_matrix`] does, with the codewords `unknown`.
fn decode(
    matrix: &[bool],
    n: usize,
    symbol: usize,
    mask: usize,
    unknown: &[usize],
) -> Option<Payload> {
    let (version, data_count, ecc, data_bits) = *SYMBOLS.get(symbol)?;
    if n != size(symbol) || matrix.len() != n * n || mask > 3 {
        return None;
    }
    let mut stream = Vec::with_capacity(data_count + ecc);
    let mut cells = layout(n)
        .into_iter()
        .map(|(x, y)| matrix[y * n + x] ^ qr::masked(MASKS[mask], x, y));
    for i in 0..data_count + ecc {
        let width = width(symbol, i);
        let mut value = 0_u8;
        for _ in 0..width {
            value = (value << 1) | u8::from(cells.next()?);
        }
        stream.push(if width == 4 { value << 4 } else { value });
    }
    let field = reed_solomon::gf256(0x11d);
    let corrected = if unknown.is_empty() {
        field
            .correct(&mut stream, ecc, 0)
            .filter(|&errors| errors <= CORRECTED[symbol])?
    } else {
        field.correct_with_erasures(&mut stream, ecc, 0, unknown, 2)?
    };
    if width(symbol, data_count - 1) == 4 && stream[data_count - 1] & 15 != 0 {
        return None;
    }
    let data = &stream[..data_count];
    let (bytes, text, end) = parse(data, version, data_bits)?;
    if version <= 2 && !padded(data, data_bits, end) {
        return None;
    }
    Some(Payload {
        bytes,
        text,
        corrected,
        ..Payload::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Zint 2.16 `-b 97 --vers=1 -d 12345`, mask from its format bits.
    const M1_12345: [&str; 11] = [
        "#######.#.#",
        "#.....#.##.",
        "#.###.#.#..",
        "#.###.#....",
        "#.###.#.###",
        "#.....#..##",
        "#######.#..",
        ".........##",
        "##..###..##",
        ".#.#...##..",
        "####.....##",
    ];

    /// Zint 2.16 `-b 97 --vers=2 --secure=1 -d AB12`.
    const M2_L_AB12: [&str; 13] = [
        "#######.#.#.#",
        "#.....#.#...#",
        "#.###.#.#.##.",
        "#.###.#.##.#.",
        "#.###.#.....#",
        "#.....#.#.#.#",
        "#######.#....",
        "........#....",
        "##.##.#.#.##.",
        ".#.#.#.##...#",
        "#.#..#####..#",
        "..##...#.##..",
        "####..##.###.",
    ];
    /// Zint 2.16 `-b 97 --vers=3 --secure=2 -d abc`.
    const M3_M_ABC: [&str; 15] = [
        "#######.#.#.#.#",
        "#.....#.#.##.##",
        "#.###.#..#.#..#",
        "#.###.#..#.#.#.",
        "#.###.#.##..##.",
        "#.....#..#..###",
        "#######.##.#..#",
        "........#...##.",
        "#.....#####...#",
        ".#####.....#.##",
        "#..##.######..#",
        ".#.#..#.####.#.",
        "##.###.######..",
        ".#.######.#.###",
        "#####.##......#",
    ];
    /// Zint 2.16 `-b 97 --vers=3 --secure=1 -d é1`.
    const M3_L_LATIN1: [&str; 15] = [
        "#######.#.#.#.#",
        "#.....#.#...###",
        "#.###.#.####...",
        "#.###.#.#.#.#..",
        "#.###.#.#.....#",
        "#.....#..#.#.##",
        "#######..###.##",
        "........####...",
        "####..##.####.#",
        ".##.####..#.##.",
        "###.###.......#",
        ".##..##...#.###",
        "##.##.#......#.",
        "....#.####.#.##",
        "###..#..####..#",
    ];
    /// Zint 2.16 `-b 97 --vers=4 --secure=3 -d 点茗`.
    const M4_Q_KANJI: [&str; 17] = [
        "#######.#.#.#.#.#",
        "#.....#...##.###.",
        "#.###.#..##.....#",
        "#.###.#.#.###...#",
        "#.###.#...######.",
        "#.....#.##.#####.",
        "#######.....#....",
        "........#..##....",
        "#.##...##.#######",
        ".#..#..#...##..#.",
        "####..######..##.",
        ".#.#.#.####..##.#",
        "####.###.#..#####",
        "...#..##....###..",
        "#..###.#.#..##..#",
        ".#.###.#..###..#.",
        "##..##..##.#..##.",
    ];

    fn grid(rows: &[&str]) -> Vec<bool> {
        rows.iter()
            .flat_map(|r| r.bytes().map(|b| b == b'#'))
            .collect()
    }

    fn format_of(matrix: &[bool], n: usize) -> u16 {
        (0..15).fold(0, |word, i| {
            let (x, y) = format_position(i);
            (word << 1) | u16::from(matrix[y * n + x])
        })
    }

    #[test]
    fn reads_a_zint_m1_symbol() {
        let m = grid(&M1_12345);
        let (symbol, mask, errors) = read_format(format_of(&m, 11)).unwrap();
        assert_eq!((symbol, errors), (0, 0));
        let payload = decode_matrix(&m, 11, symbol, mask).unwrap();
        assert_eq!(payload.text, "12345");
    }

    #[test]
    fn reads_zint_symbols_of_every_version() {
        // M2 alphanumeric, M3 byte data ending in the four-bit codeword, ISO-8859-1
        // bytes, M4 kanji.
        for (rows, symbol, text) in [
            (&M2_L_AB12[..], 1, "AB12"),
            (&M3_M_ABC[..], 4, "abc"),
            (&M3_L_LATIN1[..], 3, "é1"),
            (&M4_Q_KANJI[..], 7, "点茗"),
        ] {
            let n = rows.len();
            let m = grid(rows);
            let (found, mask, errors) = read_format(format_of(&m, n)).unwrap();
            assert_eq!((found, errors), (symbol, 0), "{text}");
            assert_eq!(decode_matrix(&m, n, found, mask).unwrap().text, text);
        }
    }

    #[test]
    fn m3_m_corrects_four_codewords() {
        let mut m = grid(&M3_M_ABC);
        let (symbol, mask, _) = read_format(format_of(&m, 15)).unwrap();
        for (damaged, (x, y)) in (1..).zip(layout(15).into_iter().step_by(8).take(5)) {
            m[y * 15 + x] ^= true;
            let read = decode_matrix(&m, 15, symbol, mask).map(|read| read.text);
            assert_eq!(read.as_deref() == Some("abc"), damaged <= 4, "{damaged}");
        }
    }

    #[test]
    fn a_character_cut_between_two_segments_is_whole() {
        // Two byte segments of an M4 symbol: their mode and length fill one byte.
        let (bytes, text, _) = parse(b"\x42Z\xc3\x41\xbc\0\0", 4, 56).unwrap();
        assert_eq!((&*text, &*bytes), ("Zü", "Zü".as_bytes()));
    }

    #[test]
    fn layouts_hold_every_codeword() {
        for (symbol, &(_, data, ecc, bits)) in SYMBOLS.iter().enumerate() {
            let n = size(symbol);
            assert_eq!(layout(n).len(), bits + 8 * ecc, "symbol {symbol}");
            assert!(bits <= 8 * data && bits > 8 * (data - 1));
        }
    }

    #[test]
    fn format_words_are_seven_bits_apart() {
        for (i, &a) in FORMAT_WORDS.iter().enumerate() {
            for &b in &FORMAT_WORDS[i + 1..] {
                assert!((a ^ b).count_ones() >= 7);
            }
        }
    }

    #[test]
    fn unsure_codewords_are_filled_in() {
        let mut m = grid(&M4_Q_KANJI);
        let (symbol, mask, _) = read_format(format_of(&m, 17)).unwrap();
        let mut sure = vec![1.; m.len()];
        // A patch over eleven codewords, and an error elsewhere.
        for (x, y) in (9..17).flat_map(|x| (4..13).map(move |y| (x, y))) {
            m[y * 17 + x] = true;
            sure[y * 17 + x] = 0.1;
        }
        assert!(decode_matrix(&m, 17, symbol, mask).is_none());
        assert_eq!(
            decode_unsure(&m, &sure, 17, symbol, mask).unwrap().text,
            "点茗"
        );
        // Nothing tells which codewords are wrong.
        assert!(decode_unsure(&m, &vec![1.; m.len()], 17, symbol, mask).is_none());
    }

    #[test]
    fn rejects_damaged_m1_beyond_detection() {
        let m = grid(&M1_12345);
        let (symbol, mask, _) = read_format(format_of(&m, 11)).unwrap();
        for (x, y) in layout(11) {
            let mut damaged = m.clone();
            damaged[y * 11 + x] ^= true;
            assert!(
                decode_matrix(&damaged, 11, symbol, mask).is_none(),
                "{x},{y}"
            );
        }
    }
}
