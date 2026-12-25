//! Han Xin Code (ISO/IEC 20830) matrix decoding: function information, data
//! masks, codeword placement, Reed-Solomon blocks and the data modes.
//!
//! A symbol of version 1 to 84 has `2 * version + 21` modules per side, a
//! finder in every corner and, from version 4, a grid of alignment patterns.
//! The 34-bit function information (version, error correction level and mask
//! with Reed-Solomon parity over GF(16)) is stored twice. Data codewords are
//! split into Reed-Solomon blocks over GF(256), interleaved in groups of 13
//! and placed row by row into the remaining modules. Text without an ECI is GB
//! 18030; Zint's encoder served as cross-check for the layout and test symbols.
use crate::multiformat::bit_reader::BitReader;
use crate::multiformat::han_xin_tables::{
    BLOCKS, BOTTOM_RIGHT, MODULE_K, MODULE_M, SIDE, TOP_LEFT,
};
use crate::multiformat::numeric::usize_u32;
use crate::multiformat::qr::Payload;
use crate::multiformat::{encoding, reed_solomon};

/// Smallest and largest version.
pub const VERSIONS: std::ops::RangeInclusive<usize> = 1..=84;

/// Modules per side of `version`.
pub const fn size(version: usize) -> usize {
    2 * version + 21
}

/// Version of a symbol with `size` modules per side, or `None`.
pub const fn version(size: usize) -> Option<usize> {
    if size < 23 || size > 189 || size.is_multiple_of(2) {
        None
    } else {
        Some((size - 21) / 2)
    }
}

/// A module of the function layout.
#[derive(Clone, Copy, PartialEq)]
enum Module {
    /// Data and parity.
    Data,
    /// Function information.
    Info,
    /// A light function module (separator, finder or alignment).
    Light,
    /// A dark function module.
    Dark,
}

impl Module {
    fn fixed(dark: bool) -> Self {
        if dark { Self::Dark } else { Self::Light }
    }
}

/// The function layout of `version`, row-major.
fn layout(version: usize) -> Vec<Module> {
    let s = size(version);
    let module = |at: usize| {
        let (row, column) = (at / s, at % s);
        // How far the module lies from the nearest corner.
        match row.min(s - 1 - row).max(column.min(s - 1 - column)) {
            0..7 => {
                let rows = match (row < 7, column < 7) {
                    (true, true) => TOP_LEFT,
                    (false, false) => BOTTOM_RIGHT,
                    _ => SIDE,
                };
                Module::fixed(rows[row % (s - 7)] & 0x40 >> (column % (s - 7)) != 0)
            }
            7 => Module::Light,
            8 => Module::Info,
            _ => Module::Data,
        }
    };
    let mut grid: Vec<Module> = (0..s * s).map(module).collect();
    if version > 3 {
        alignment(&mut grid, version);
    }
    grid
}

/// The modules of a symbol with `size` modules per side, row by row, that are dark
/// (`Some(true)`) or light in every such symbol.
pub(crate) fn shared(size: usize) -> Vec<Option<bool>> {
    let layout = version(size).map_or(Vec::new(), layout);
    let fixed = |module| match module {
        Module::Data | Module::Info => None,
        Module::Light => Some(false),
        Module::Dark => Some(true),
    };
    layout.into_iter().map(fixed).collect()
}

/// Alignment and assistant alignment patterns (ISO/IEC 20830 annex A). They lie on lines
/// that are counted from the right and from the top end.
fn alignment(grid: &mut [Module], version: usize) {
    let side = size(version);
    let [spacing, last] = [MODULE_K, MODULE_M].map(|table| usize::from(table[version - 1]));
    let line = |n: usize| if n <= last { n * spacing } else { side - 1 };
    // Function modules already placed keep their value.
    let mut plot = |right: usize, down: usize, dark: bool| {
        if right < side && down < side {
            let module = &mut grid[down * side + side - 1 - right];
            if *module == Module::Data {
                *module = Module::fixed(dark);
            }
        }
    };
    let crossings = (0..last + 2).flat_map(|row| (0..last + 2).map(move |column| [column, row]));
    let is_corner = |[column, row]: [usize; 2]| (column + row).is_multiple_of(2);
    for at in crossings.clone() {
        let [right, down] = at.map(line);
        let [first, second] = [at[0].min(at[1]), at[0].max(at[1])];
        if (is_corner(at) && second > last) || (!is_corner(at) && first == 0) {
            for i in 0..9 {
                // Modules left of or above the symbol wrap around to no module.
                let [x, y] = [right + i % 3, down + i / 3].map(|v| v.wrapping_sub(1));
                plot(x, y, i == 4);
            }
        }
    }
    for at in crossings.filter(|&at| is_corner(at) && at != [0, 0]) {
        let [right, down] = at.map(line);
        let [wide, high] = at.map(|n| if n > last { 0 } else { line(n + 1) - line(n) });
        for i in 0..=wide {
            plot(right + i, down, true);
            plot(right + i + 1, down + 1, false);
        }
        for i in 0..=high {
            plot(right, down + i, true);
            plot(right + 1, down + i + 1, false);
        }
    }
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

/// Reed-Solomon parity over GF(16) of the bits of the function information, last bit first.
/// That of several bits is the sum of theirs.
const INFO_PARITY: [u32; 12] = [
    0xDC87, 0x9B3E, 0x156F, 0x2ACD, 0x2B55, 0x45AA, 0x8A77, 0x37EE, 0x2E6E, 0x4FCF, 0x8DBD, 0x3959,
];

/// The 34 function information bits, first bit in bit 33.
fn info_bits(version: usize, level: usize, mask: usize) -> u64 {
    let data = (version + 20) << 4 | level << 2 | mask;
    let set = (0..12).filter(|bit| data >> bit & 1 == 1);
    let parity = set.fold(0, |sum, bit| sum ^ INFO_PARITY[bit]);
    u64::from(usize_u32(data) << 16 | parity) << 6
}

/// Function information of a symbol.
pub struct Info {
    /// The error correction level, 0 to 3.
    level: usize,
    /// The data mask, 0 to 3.
    mask: usize,
    /// How many of its 68 modules differ.
    pub errors: u32,
}

/// The function information nearest to that of a symbol with `side` modules per side, whose
/// modules are dark where `is_dark` says so. One that differs in more than 10 modules is not
/// trusted.
pub fn info(side: usize, is_dark: impl Fn(usize) -> bool) -> Option<Info> {
    let version = version(side)?;
    let positions = info_positions(side);
    let read = [0, 1].map(|copy| {
        let bits = positions.iter().map(|pair| u64::from(is_dark(pair[copy])));
        bits.fold(0, |word, bit| word << 1 | bit)
    });
    let infos = (0..16).map(|value| {
        let (level, mask) = (value / 4, value % 4);
        let bits = info_bits(version, level, mask);
        Info {
            level,
            mask,
            errors: read.map(|read| (bits ^ read).count_ones()).iter().sum(),
        }
    });
    infos
        .min_by_key(|info| info.errors)
        .filter(|info| info.errors <= 10)
}

/// Whether data mask `mask` inverts the module at `row`, `column`.
fn masked(mask: usize, row: usize, column: usize) -> bool {
    let (i, j) = (row + 1, column + 1);
    match mask {
        1 => (i + j) % 2 == 0,
        2 => ((i + j) % 3 + j % 3) % 2 == 0,
        3 => (i % j + j % i + i % 3 + j % 3) % 2 == 0,
        _ => false,
    }
}

/// Decode a square module matrix (`true` dark, row-major).
pub(crate) fn decode_matrix(modules: &[bool], s: usize) -> Option<Payload> {
    let version = version(s)?;
    if modules.len() != s * s {
        return None;
    }
    let Info { level, mask, .. } = info(s, |at| modules[at])?;
    let layout = layout(version);
    let mut bits = (0..s * s)
        .filter(|&at| layout[at] == Module::Data)
        .map(|at| modules[at] ^ masked(mask, at / s, at % s));
    let blocks = BLOCKS[version - 1][level].as_chunks::<3>().0;
    let blocks = blocks.iter().map(|batch| batch.map(usize::from));
    let total = blocks
        .clone()
        .map(|[count, k, parity]| count * (k + parity));
    // Codewords beside each other in the symbol are 13 apart.
    let mut codewords = vec![0u8; total.sum()];
    for start in 0..13 {
        for codeword in codewords.iter_mut().skip(start).step_by(13) {
            for _ in 0..8 {
                *codeword = *codeword << 1 | u8::from(bits.next()?);
            }
        }
    }
    let field = reed_solomon::gf256(0x163);
    let mut data = Vec::with_capacity(codewords.len());
    let mut corrected = 0;
    let mut rest = &mut codewords[..];
    for [count, k, parity] in blocks {
        for _ in 0..count {
            let block = rest.split_off_mut(..k + parity)?;
            corrected += field.correct(block, parity, 1)?;
            data.extend_from_slice(&block[..k]);
        }
    }
    let (text, bytes) = parse(&data)?;
    Some(Payload {
        bytes,
        text,
        corrected,
        ..Payload::default()
    })
}

/// Text of one segment: its ECI's character set, else GB 18030 (after GB
/// modes), UTF-8 or GB 18030 for byte data, or Latin-1.
fn segment_text(bytes: &[u8], eci: Option<usize>, chinese: bool) -> Option<String> {
    if eci.is_some() {
        return encoding::decode(bytes, eci);
    }
    if !chinese && let Ok(text) = std::str::from_utf8(bytes) {
        return Some(text.to_owned());
    }
    encoding::decode(bytes, Some(32)).or_else(|| encoding::decode(bytes, Some(3)))
}

fn push_digits(bytes: &mut Vec<u8>, value: usize, digits: usize) -> Option<()> {
    if value >= 10usize.pow(u32::try_from(digits).ok()?) {
        return None;
    }
    let text = format!("{value:0digits$}");
    bytes.extend_from_slice(text.as_bytes());
    Some(())
}

/// The text and bytes of the data codewords.
fn parse(data: &[u8]) -> Option<(String, Vec<u8>)> {
    let mut bits = BitReader::new(data);
    let mut text = String::new();
    let mut all = Vec::new();
    let mut segment = Vec::new();
    let mut eci = None;
    let mut chinese = false;
    while bits.remaining() >= 4 {
        let mode = bits.take(4)?;
        match mode {
            0 => break,
            1 => numeric(&mut bits, &mut segment)?,
            2 => text_mode(&mut bits, &mut segment)?,
            3 => {
                for _ in 0..bits.take(13)? {
                    segment.push(u8::try_from(bits.take(8)?).ok()?);
                }
            }
            4 | 5 => region(&mut bits, &mut segment, mode)?,
            6 => double_byte(&mut bits, &mut segment)?,
            7 => four_byte(&mut bits, &mut segment)?,
            8 => {
                let value = eci_value(&mut bits)?;
                text.push_str(&segment_text(&segment, eci, chinese)?);
                all.append(&mut segment);
                eci = Some(value);
                chinese = false;
            }
            // Unicode, GS1 and URI modes are not read.
            _ => return None,
        }
        chinese |= (4..=7).contains(&mode);
    }
    text.push_str(&segment_text(&segment, eci, chinese)?);
    all.append(&mut segment);
    if text.is_empty() {
        return None;
    }
    Some((text, all))
}

/// Numeric mode: three digits per 10 bits, ended by the count of the last
/// group.
fn numeric(bits: &mut BitReader, segment: &mut Vec<u8>) -> Option<()> {
    let mut pending = None;
    loop {
        let value = bits.take(10)?;
        match value {
            0..1000 => {
                if let Some(previous) = pending.replace(value) {
                    push_digits(segment, previous, 3)?;
                }
            }
            1021..=1023 => return push_digits(segment, pending?, value - 1020),
            _ => return None,
        }
    }
}

/// Text mode: two 6-bit subsets switched by 62 and ended by 63.
fn text_mode(bits: &mut BitReader, segment: &mut Vec<u8>) -> Option<()> {
    let mut first = true;
    loop {
        let value = bits.take(6)?;
        let byte = match (value, first) {
            (63, _) => return Some(()),
            (62, _) => {
                first = !first;
                continue;
            }
            (0..10, true) => b'0' + u8::try_from(value).ok()?,
            (10..36, true) => b'A' + u8::try_from(value - 10).ok()?,
            (_, true) => b'a' + u8::try_from(value - 36).ok()?,
            (0..28, false) => u8::try_from(value).ok()?,
            (28..44, false) => b' ' + u8::try_from(value - 28).ok()?,
            (44..51, false) => b':' + u8::try_from(value - 44).ok()?,
            (51..57, false) => b'[' + u8::try_from(value - 51).ok()?,
            (_, false) => b'{' + u8::try_from(value - 57).ok()?,
        };
        segment.push(byte);
    }
}

/// GB 18030 region 1 (mode 4) or region 2 (mode 5): 12 bits per character,
/// 4094 switches region and 4095 ends.
fn region(bits: &mut BitReader, segment: &mut Vec<u8>, mut region: usize) -> Option<()> {
    loop {
        let glyph = bits.take(12)?;
        let pair = match (glyph, region) {
            (4095, _) => return Some(()),
            (4094, _) => {
                region = 9 - region;
                continue;
            }
            (0..0xEB0, 4) => [0xB0 + glyph / 0x5E, 0xA1 + glyph % 0x5E],
            (0xEB0..0xFCA, 4) => [0xA1 + (glyph - 0xEB0) / 0x5E, 0xA1 + (glyph - 0xEB0) % 0x5E],
            (0xFCA..0xFEA, 4) => [0xA8, 0xA1 + glyph - 0xFCA],
            (0..0xBC0, 5) => [0xD8 + glyph / 0x5E, 0xA1 + glyph % 0x5E],
            _ => return None,
        };
        for b in pair {
            segment.push(u8::try_from(b).ok()?);
        }
    }
}

/// GB 18030 two-byte mode: 15 bits per character, ended by 32767.
fn double_byte(bits: &mut BitReader, segment: &mut Vec<u8>) -> Option<()> {
    loop {
        let glyph = bits.take(15)?;
        if glyph == 32767 {
            return Some(());
        }
        let (first, rest) = (0x81 + glyph / 0xBE, glyph % 0xBE);
        let second = if rest < 0x3F {
            rest + 0x40
        } else {
            rest + 0x41
        };
        if first > 0xFE {
            return None;
        }
        segment.extend([first, second].map(|b| u8::try_from(b).unwrap_or(0)));
    }
}

/// GB 18030 four-byte mode: one character in 21 bits.
fn four_byte(bits: &mut BitReader, segment: &mut Vec<u8>) -> Option<()> {
    let glyph = bits.take(21)?;
    let (first, rest) = (0x81 + glyph / 0x3138, glyph % 0x3138);
    if first > 0xFE {
        return None;
    }
    let bytes = [
        first,
        0x30 + rest / 0x4EC,
        0x81 + rest % 0x4EC / 10,
        0x30 + rest % 10,
    ];
    segment.extend(bytes.map(|b| u8::try_from(b).unwrap_or(0)));
    Some(())
}

/// ECI designator of 7, 14 or 21 bits after a 1, 2 or 3-bit prefix.
fn eci_value(bits: &mut BitReader) -> Option<usize> {
    for width in [7, 14, 21] {
        if bits.take(1)? == 0 {
            return bits.take(width);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::han_xin_detect::testing::zint_modules;

    /// `zint --dump --barcode=HANXIN` matrices with their text.
    const SYMBOLS: [(&str, &str); 4] = [
        // --vers=1 --secure=3 (GB 18030 region 1 and 2)
        (
            "汉信码标准",
            "FE88FE 80E802 BEEEFA A0A40A AE04EA AEBCEA AE7CEA 002C00 15EF00 1D8828 C2FA00 C6A016 \
             1C9154 74B50E 01AB50 005000 FE0CEA 0256EA FA2CEA 0A1E0A EA8AFA EA5602 EA2AFE",
        ),
        // --vers=2 --secure=1 (binary bytes)
        (
            "Grüße aus Köln",
            "FEEABF8 80D5008 BEEABE8 A056028 AE303A8 AEA9BA8 AE2ABA8 0055000 1673800 D56C648 \
             AA91DA8 547B558 A532AA0 5A8D538 183AA38 F5355D0 008B340 0065000 FEAA3A8 02E7BA8 \
             FA7C3A8 0A55028 EAE6BE8 EA15808 EAAABF8",
        ),
        // --vers=3 --secure=3 --mask=3 (text and numeric)
        (
            "Hello 123",
            "FEB68FE 8092A02 BE98AFA A09900A AE524EA AE7A4EA AEC4AEA 007DC00 17FFA80 011B6A4 \
             2FC2A2C FFB5494 8527198 1AB2412 42E1FF2 F9336A4 3AC8352 FF69ABE 02A4BD0 001B400 \
             FE942EA 02248EA FA120EA 0A0DE0A EAA4AFA EA90E02 EA67EFE",
        ),
        // --vers=4 --secure=3 (numeric, first version with alignment patterns)
        (
            "12345678901234567890",
            "FEA2BBF8 80505808 BEAADBE8 A0BBD828 AEF70BA8 AED553A8 AE28C3A8 005F6800 18BAA400 \
             D558F900 AAAAA3E8 D55F2D58 EFAA9770 C3355420 FFFED408 00033540 F3BAA868 562313E8 \
             4AAB3248 B55347A8 0153A8C0 00D35000 FE2BD3A8 023ABBA8 FAEAABA8 0AD34828 EA92BBE8 \
             EAF35008 EAABFBF8",
        ),
    ];

    #[test]
    fn sizes() {
        assert_eq!(size(1), 23);
        assert_eq!(size(84), 189);
        assert_eq!(version(23), Some(1));
        assert_eq!(version(24), None);
        assert_eq!(version(191), None);
    }

    #[test]
    fn info_is_recovered() {
        for version in [1, 40, 84] {
            for level in 0..4 {
                for mask in 0..4 {
                    let bits = info_bits(version, level, mask);
                    let copies = [bits ^ 0b1000_0000_0100_0001, bits];
                    let positions = info_positions(size(version));
                    let is_dark = |at| {
                        let copy = usize::from(positions.iter().all(|pair| pair[0] != at));
                        let bit = positions.iter().position(|pair| pair[copy] == at).unwrap();
                        copies[copy] >> (33 - bit) & 1 == 1
                    };
                    let read = info(size(version), is_dark).unwrap();
                    assert_eq!((read.level, read.mask, read.errors), (level, mask, 3));
                }
            }
        }
    }

    #[test]
    fn decodes_zint_symbols() {
        for (text, rows) in SYMBOLS {
            let (modules, s) = zint_modules(rows);
            let read = decode_matrix(&modules, s).expect(text);
            assert_eq!((read.text.as_str(), read.corrected), (text, 0));
        }
    }

    #[test]
    fn corrects_damage_and_rejects_mirrors() {
        let (text, rows) = SYMBOLS[3];
        let (modules, s) = zint_modules(rows);
        let mut damaged = modules.clone();
        for i in [10 * s + 12, 14 * s + 14, 20 * s + 9] {
            damaged[i] = !damaged[i];
        }
        let read = decode_matrix(&damaged, s).expect("damaged");
        assert_eq!(read.text, text);
        assert!(read.corrected > 0);
        let mirrored: Vec<bool> = (0..s * s).map(|i| modules[(i % s) * s + i / s]).collect();
        assert!(decode_matrix(&mirrored, s).is_none());
    }
}
