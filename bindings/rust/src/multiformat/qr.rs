//! Independent QR Model 2 matrix decoder and finder-based localizer.
use crate::multiformat::bit_reader::BitReader;
use crate::multiformat::numeric::{usize_f32, usize_u16, usize_u32};
use crate::multiformat::qr_tables::{BLOCKS, ECC};
use crate::multiformat::syntax::Syntax;
use crate::multiformat::{StructuredAppend, encoding, reed_solomon};

/// The decoded data of a matrix or stacked symbol.
#[derive(Debug, Default)]
pub struct Payload {
    pub structured_append: Option<StructuredAppend>,
    pub reader_initialization: bool,
    pub bytes: Vec<u8>,
    pub text: String,
    /// Corrected codewords.
    pub corrected: usize,
    pub syntax: Syntax,
}
type Coordinates = [(usize, usize); 15];
fn format_coordinates(n: usize) -> (Coordinates, Coordinates) {
    let a = [
        (8, 0),
        (8, 1),
        (8, 2),
        (8, 3),
        (8, 4),
        (8, 5),
        (8, 7),
        (8, 8),
        (7, 8),
        (5, 8),
        (4, 8),
        (3, 8),
        (2, 8),
        (1, 8),
        (0, 8),
    ];
    let b = [
        (n - 1, 8),
        (n - 2, 8),
        (n - 3, 8),
        (n - 4, 8),
        (n - 5, 8),
        (n - 6, 8),
        (n - 7, 8),
        (n - 8, 8),
        (8, n - 7),
        (8, n - 6),
        (8, n - 5),
        (8, n - 4),
        (8, n - 3),
        (8, n - 2),
        (8, n - 1),
    ];
    (a, b)
}
/// The 15-bit format words of all five-bit data, under `mask`.
pub(crate) const fn format_words(mask: u16) -> [u16; 32] {
    let mut codes = [0; 32];
    let mut data = 0_u16;
    while data < 32 {
        let mut remainder = data;
        let mut bit = 0;
        while bit < 10 {
            remainder = (remainder << 1) ^ if remainder & 512 != 0 { 0x537 } else { 0 };
            bit += 1;
        }
        codes[data as usize] = ((data << 10) | remainder) ^ mask;
        data += 1;
    }
    codes
}
const FORMAT_CODES: [u16; 32] = format_words(0x5412);
fn format_code(data: u16) -> u16 {
    FORMAT_CODES[usize::from(data)]
}

/// The format-information copies read from a symbol grid: the first and second
/// copy as they stand, then both mirrored. `None` when a module lies outside the image.
fn read_format_words(
    n: usize,
    mut read: impl FnMut(usize, usize) -> Option<bool>,
) -> Option<[u16; 4]> {
    let (a, b) = format_coordinates(n);
    let mut formats = [0u16; 4];
    for (index, coordinates) in [a, b].iter().enumerate() {
        for (bit, &(x, y)) in coordinates.iter().enumerate() {
            let (normal, mirrored) = (read(x, y)?, read(y, x)?);
            formats[index] |= u16::from(normal) << bit;
            formats[index + 2] |= u16::from(mirrored) << bit;
        }
    }
    Some(formats)
}

/// Cheap geometric header screening before allocating and sampling a full grid.
/// Both mirror orientations remain eligible. Timing damage is tolerated, but
/// random cross-symbol triples should not consume full payload decoding work.
pub fn plausible_image_header(
    n: usize,
    mut read: impl FnMut(usize, usize) -> Option<bool>,
) -> bool {
    let Some(formats) = read_format_words(n, &mut read) else {
        return false;
    };
    if !(0..32).any(|data| {
        let code = format_code(data);
        formats
            .iter()
            .any(|&value| (value ^ code).count_ones() <= 3)
    }) {
        return false;
    }
    let mut errors = 0;
    let mut total = 0;
    for i in 8..n - 8 {
        for (x, y) in [(6, i), (i, 6)] {
            total += 1;
            errors += usize::from(read(x, y) != Some(i % 2 == 0));
        }
    }
    errors * 5 <= total * 2
}
pub fn alignment_positions(version: usize) -> Vec<usize> {
    if version == 1 {
        return vec![];
    }
    let n = version / 7 + 2;
    let step = if version == 32 {
        26
    } else {
        (version * 4 + n * 2 + 1) / (n * 2 - 2) * 2
    };
    let mut p = vec![6];
    for i in (0..n - 1).rev() {
        p.push(version * 4 + 10 - i * step);
    }
    p
}
/// Whether QR data mask `mask` inverts module (`x`, `y`); Micro QR uses masks 1, 4, 6 and 7.
pub(crate) fn masked(mask: usize, x: usize, y: usize) -> bool {
    match mask {
        0 => (x + y).is_multiple_of(2),
        1 => y.is_multiple_of(2),
        2 => x.is_multiple_of(3),
        3 => (x + y).is_multiple_of(3),
        4 => (x / 3 + y / 2).is_multiple_of(2),
        5 => (x * y) % 2 + (x * y) % 3 == 0,
        6 => ((x * y) % 2 + (x * y) % 3).is_multiple_of(2),
        _ => ((x + y) % 2 + (x * y) % 3).is_multiple_of(2),
    }
}

// At most forty immutable geometry layouts, initialized only when used.
// Packed (cell index, eight mask flags) entries occupy under 2 MiB in total.
static LAYOUTS: [std::sync::OnceLock<Vec<(u16, u8)>>; 40] =
    [const { std::sync::OnceLock::new() }; 40];
fn layout(version: usize) -> Vec<(u16, u8)> {
    let n = 17 + version * 4;
    let (a, b) = format_coordinates(n);
    let mut function = vec![false; n * n];
    for y in 0..n {
        for x in 0..n {
            if ((x <= 8 || x >= n - 8) && y <= 8) || (x <= 8 && y >= n - 8) || x == 6 || y == 6 {
                function[y * n + x] = true;
            }
        }
    }
    let positions = alignment_positions(version);
    for (i, &x) in positions.iter().enumerate() {
        for (j, &y) in positions.iter().enumerate() {
            if (i == 0 && (j == 0 || j + 1 == positions.len()))
                || (j == 0 && i + 1 == positions.len())
            {
                continue;
            }
            for yy in y - 2..=y + 2 {
                for xx in x - 2..=x + 2 {
                    function[yy * n + xx] = true;
                }
            }
        }
    }
    for (x, y) in a.into_iter().chain(b) {
        function[y * n + x] = true;
    }
    function[(n - 8) * n + 8] = true;
    if version >= 7 {
        for y in 0..6 {
            for x in n - 11..n - 8 {
                function[y * n + x] = true;
                function[x * n + y] = true;
            }
        }
    }
    let mut bits = Vec::with_capacity(n * n);
    let mut right = n - 1;
    let mut up = true;
    while right > 0 {
        if right == 6 {
            right = 5;
        }
        for i in 0..n {
            let y = if up { n - 1 - i } else { i };
            for x in [right, right - 1] {
                if !function[y * n + x] {
                    let masks = (0..8).fold(0u8, |value, mask| {
                        value | (u8::from(masked(mask, x, y)) << mask)
                    });
                    bits.push((usize_u16(y * n + x), masks));
                }
            }
        }
        up = !up;
        right = right.saturating_sub(2);
    }
    bits
}

pub fn decode_matrix(matrix: &[bool], n: usize) -> Option<Payload> {
    if !(21..=177).contains(&n) || !(n - 17).is_multiple_of(4) || matrix.len() != n * n {
        return None;
    }
    let version = (n - 17) / 4;
    let copies = format_copies(matrix, n);
    let (format, errors) = nearest((0..32).map(|data| {
        let [a, b] = copies.map(|copy| (copy ^ format_code(data)).count_ones());
        a.min(b)
    }))?;
    if errors > 3 {
        return None;
    }
    let level = match format >> 3 {
        1 => 0,
        0 => 1,
        3 => 2,
        _ => 3,
    };
    let mask = format & 7;
    let layout = LAYOUTS[version - 1].get_or_init(|| layout(version));
    let code: Vec<u8> = layout
        .as_chunks::<8>()
        .0
        .iter()
        .map(|chunk| {
            chunk.iter().fold(0, |value, &(index, masks)| {
                (value << 1) | (u8::from(matrix[index as usize]) ^ ((masks >> mask) & 1))
            })
        })
        .collect();
    let ecc = ECC[level][version];
    let count = BLOCKS[level][version];
    let short = code.len() / count;
    let longs = code.len() % count;
    let short_count = count - longs;
    let lengths: Vec<usize> = (0..count)
        .map(|i| short - ecc + usize::from(i >= short_count))
        .collect();
    let mut blocks: Vec<Vec<u8>> = lengths.iter().map(|&l| vec![0; l + ecc]).collect();
    let mut at = 0;
    for column in 0..*lengths.iter().max()? {
        for (block, &data_length) in blocks.iter_mut().zip(&lengths) {
            if let Some(value) = block[..data_length].get_mut(column) {
                *value = *code.get(at)?;
                at += 1;
            }
        }
    }
    for j in 0..ecc {
        for i in 0..count {
            blocks[i][lengths[i] + j] = *code.get(at)?;
            at += 1;
        }
    }
    if at != code.len() {
        return None;
    }
    let field = reed_solomon::gf256(0x11d);
    let mut corrected = 0;
    let mut data = Vec::new();
    for (mut block, length) in blocks.into_iter().zip(lengths) {
        corrected += field.correct(&mut block, ecc, 0)?;
        data.extend_from_slice(&block[..length]);
    }
    Some(Payload {
        corrected,
        ..parse(&data, version, false)?
    })
}
/// The bytes of a segment of `count` characters: numeric (mode 1), alphanumeric (2), bytes
/// (4), kanji (8) or hanzi (13).
pub(crate) fn segment(bits: &mut BitReader, mode: usize, count: usize) -> Option<Vec<u8>> {
    const ALPHANUMERIC: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";
    let mut out = Vec::new();
    match mode {
        1 => {
            for at in (0..count).step_by(3) {
                let n = (count - at).min(3);
                let x = bits.take([0, 4, 7, 10][n])?;
                if x >= 10usize.pow(usize_u32(n)) {
                    return None;
                }
                out.extend(format!("{x:0n$}").as_bytes());
            }
        }
        2 => {
            for _ in 0..count / 2 {
                let x = bits.take(11)?;
                out.extend([*ALPHANUMERIC.get(x / 45)?, ALPHANUMERIC[x % 45]]);
            }
            if count % 2 == 1 {
                out.push(*ALPHANUMERIC.get(bits.take(6)?)?);
            }
        }
        4 => {
            for _ in 0..count {
                out.push(bits.take(8)?.to_le_bytes()[0]);
            }
        }
        _ => {
            for _ in 0..count {
                let x = bits.take(13)?;
                let value = if mode == 8 {
                    let a = (x / 192) * 256 + x % 192;
                    a + if a < 0x1f00 { 0x8140 } else { 0xc140 }
                } else {
                    let a = (x / 96) * 256 + x % 96;
                    // The rows A1 to AA, then those from B0 on.
                    a + if a < 0xa00 { 0xa1a1 } else { 0xa6a1 }
                };
                out.extend([(value >> 8).to_le_bytes()[0], value.to_le_bytes()[0]]);
            }
        }
    }
    Some(out)
}
/// The character set (ECI) of the modes that name one themselves.
fn own_encoding(mode: usize) -> Option<usize> {
    match mode {
        1 | 2 => Some(3),
        8 => Some(20),
        13 => Some(29),
        _ => None,
    }
}
/// The length of the character counts in the mode's segments.
fn count_bits(mode: usize, version: usize, rectangular: bool) -> Option<usize> {
    let kind = [1, 2, 4, 8].iter().position(|&kind| kind == mode);
    if rectangular {
        use crate::multiformat::rmqr_tables as t;
        let counts = [
            &t::NUMERIC_CCI,
            &t::ALPHANUM_CCI,
            &t::BYTE_CCI,
            &t::KANJI_CCI,
        ];
        return counts[kind?].get(version).copied();
    }
    let size = usize::from(version > 9) + usize::from(version > 26);
    let counts = [[10, 12, 14], [9, 11, 13], [8, 16, 16], [8, 10, 12]];
    let hanzi = (mode == 13).then_some(3);
    Some(counts[kind.or(hanzi)?][size])
}
/// The payload of the data codewords; the caller counts the corrections.
pub(crate) fn parse(data: &[u8], version: usize, rectangular: bool) -> Option<Payload> {
    let mut payload = Payload::default();
    let mut bits = BitReader::new(data);
    let mut eci = None;
    let mut segments = Vec::new();
    // FNC1 in second position: not GS1, but the format of the application named here.
    let mut application = None;
    let mode_bits = if rectangular { 3 } else { 4 };
    while bits.remaining() >= mode_bits {
        let mode = match (rectangular, bits.take(mode_bits)?) {
            (true, 3) => 4,
            (true, 4) => 8,
            (true, 6) => 9,
            (_, mode) => mode,
        };
        match mode {
            0 => break,
            3 => {
                if payload.structured_append.is_some() || !payload.bytes.is_empty() {
                    return None;
                }
                let index = bits.take(4)? + 1;
                let count = bits.take(4)? + 1;
                let parity = Some(bits.take(8)?.to_le_bytes()[0]);
                if index > count {
                    return None;
                }
                payload.structured_append = Some(StructuredAppend {
                    index,
                    count,
                    parity,
                    id: None,
                });
            }
            5 => payload.syntax = Syntax::Gs1,
            7 => {
                let first = bits.take(8)?;
                eci = Some(match first.to_le_bytes()[0].leading_ones() {
                    0 => first,
                    1 => (first & 0x3F) << 8 | bits.take(8)?,
                    2 => (first & 0x1F) << 16 | bits.take(16)?,
                    _ => return None,
                });
            }
            9 => application = Some(bits.take(8)?),
            _ => {
                if mode == 13 && bits.take(4)? != 1 {
                    return None;
                }
                let count = bits.take(count_bits(mode, version, rectangular)?)?;
                let mut segment = segment(&mut bits, mode, count)?;
                if (payload.syntax == Syntax::Gs1 || application.is_some()) && mode == 2 {
                    // A percent sign is the separator, a pair of them the sign itself.
                    let mut rest = segment.iter().peekable();
                    let mut separated = Vec::new();
                    while let Some(&byte) = rest.next() {
                        let sign = byte != b'%' || rest.next_if_eq(&&b'%').is_some();
                        separated.push(if sign { byte } else { 29 });
                    }
                    segment = separated;
                }
                payload.bytes.extend(&segment);
                segments.push((mode, eci, segment));
            }
        }
    }
    if payload.bytes.is_empty() {
        return None;
    }
    payload.text = text(&segments, encoding::decode)?;
    if let Some(indicator) = application.and_then(application_indicator) {
        payload.text.insert_str(0, &indicator);
        payload.bytes.splice(..0, indicator.bytes());
        if payload.syntax == Syntax::Plain {
            payload.syntax = Syntax::Application;
        }
    }
    Some(payload)
}

/// The text of `segments`, each its mode, the ECI that it stands under and its bytes. Bytes
/// that are neither in that character set nor in UTF-8 are read by `guess`.
pub(crate) fn text(
    segments: &[(usize, Option<usize>, Vec<u8>)],
    guess: fn(&[u8], Option<usize>) -> Option<String>,
) -> Option<String> {
    // Encoders cut characters of several bytes at the end of a segment.
    let runs = segments.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1));
    runs.map(|run| {
        let (mode, eci, _) = run[0];
        let bytes: Vec<u8> = run.iter().flat_map(|part| &part.2).copied().collect();
        if let own @ Some(_) = own_encoding(mode) {
            // Invalid Kanji and Hanzi are misread.
            return encoding::decode(&bytes, own);
        }
        eci.and_then(|_| encoding::decode(&bytes, eci))
            .or_else(|| String::from_utf8(bytes).ok())
            .or_else(|| run.iter().map(|part| guess(&part.2, None)).collect())
    })
    .collect()
}

/// The two digits or the letter that stand before the data of an FNC1 in second position.
fn application_indicator(value: usize) -> Option<String> {
    match value {
        0..=99 => Some(format!("{value:02}")),
        _ => char::from_u32(usize_u32(value) - 100)
            .filter(char::is_ascii_alphabetic)
            .map(String::from),
    }
}

/// The two copies of the format word of a sampled grid.
fn format_copies(matrix: &[bool], n: usize) -> [u16; 2] {
    let (a, b) = format_coordinates(n);
    [a, b].map(|copy| {
        let bits = copy.iter().map(|&(x, y)| u16::from(matrix[y * n + x]));
        bits.enumerate().fold(0, |word, (i, bit)| word | bit << i)
    })
}

/// The place and the distance of the least of `distances`; none if two are equally small.
pub(crate) fn nearest(distances: impl Iterator<Item = u32>) -> Option<(usize, u32)> {
    let mut best = None;
    let mut least = u32::MAX;
    for (place, distance) in distances.enumerate() {
        if distance < least {
            least = distance;
            best = Some((place, distance));
        } else if distance == least {
            best = None;
        }
    }
    best
}

/// Whether both format copies of a sampled grid lie within two bits of the same
/// format word.
pub fn format_copies_agree(matrix: &[bool], n: usize) -> bool {
    if n < 21 || matrix.len() != n * n {
        return false;
    }
    let [a, b] = format_copies(matrix, n);
    (0..32).any(|d| {
        let c = format_code(d);
        (a ^ c).count_ones() <= 2 && (b ^ c).count_ones() <= 2
    })
}

/// Conservative localization evidence after payload failure: two agreeing BCH
/// copies plus both timing tracks. This never manufactures a decoded value.
pub fn localization_score(matrix: &[bool], n: usize) -> Option<f32> {
    if !format_copies_agree(matrix, n) {
        return None;
    }
    let errors = (8..n - 8)
        .map(|i| {
            usize::from(matrix[6 * n + i] != (i % 2 == 0))
                + usize::from(matrix[i * n + 6] != (i % 2 == 0))
        })
        .sum::<usize>();
    let score = 1. - usize_f32(errors) / usize_f32(2 * (n - 16));
    (score >= 0.8).then_some(score)
}

#[cfg(test)]
mod payload_tests {
    use super::*;

    /// The payload of a version 1 symbol of `fields`, each a value and its number of bits.
    fn read(fields: &[(usize, usize)]) -> Option<Payload> {
        let bits = |&(v, n): &(usize, usize)| (0..n).rev().map(move |i| (v >> i) & 1 != 0);
        let bits: Vec<bool> = fields.iter().flat_map(bits).collect();
        let byte =
            |bits: &[bool]| (0..8).fold(0, |v, i| v << 1 | u8::from(bits.get(i) == Some(&true)));
        parse(&bits.chunks(8).map(byte).collect::<Vec<_>>(), 1, false)
    }

    /// A byte segment.
    fn bytes(data: &[u8]) -> Vec<(usize, usize)> {
        let mut fields = vec![(4, 4), (data.len(), 8)];
        fields.extend(data.iter().map(|&byte| (usize::from(byte), 8)));
        fields
    }

    #[test]
    fn preserves_sequence_index_count_and_parity() {
        let header = [(3, 4), (3, 4), (6, 4), (0x5a, 8)];
        let read = read(&[&header[..], &bytes(b"3456")].concat()).unwrap();
        assert_eq!(read.text, "3456");
        assert_eq!(
            read.structured_append,
            Some(StructuredAppend {
                index: 4,
                count: 7,
                id: None,
                parity: Some(0x5a)
            })
        );
    }

    #[test]
    fn hanzi_rows_before_and_after_the_gap_keep_their_characters() {
        let cells = [
            0xa1a1, 0xa4a2, 0xa5a2, 0xa6a1, 0xa7a1, 0xa8a1, 0xb0a1, 0xf7a1,
        ];
        let mut fields = vec![(13, 4), (1, 4), (cells.len(), 8)];
        for cell in cells {
            let place = cell - if cell < 0xb000 { 0xa1a1 } else { 0xa6a1 };
            fields.push(((place >> 8) * 96 + (place & 255), 13));
        }
        let read = read(&fields).unwrap();
        assert_eq!(
            read.bytes,
            cells
                .map(|cell: usize| [cell >> 8, cell & 255].map(|b| b.to_le_bytes()[0]))
                .concat()
        );
        assert_eq!(read.text, "\u{3000}あアΑАā啊鳌");
    }

    #[test]
    fn a_character_cut_between_two_segments_is_whole() {
        for eci in [&[][..], &[(7, 4), (26, 8)]] {
            let fields = [eci, &bytes(b"Z\xc3"), &bytes(b"\xbcrich")].concat();
            let read = read(&fields).unwrap();
            assert_eq!((&*read.text, &*read.bytes), ("Zürich", "Zürich".as_bytes()));
        }
    }

    #[test]
    fn bytes_outside_their_declared_character_set_lose_no_symbol() {
        // Shift JIS, UTF-8, ASCII and a number that names no character set.
        for eci in [20, 26, 27, 100] {
            let digits = [(1, 4), (2, 10), (42, 7)];
            let fields = [&digits[..], &[(7, 4), (eci, 8)][..], &bytes(b"Z\xfcrich")].concat();
            let read = read(&fields).unwrap();
            assert_eq!(
                (&*read.text, &*read.bytes),
                ("42Zürich", &b"42Z\xfcrich"[..])
            );
        }
        // Shift JIS where UTF-8 is declared.
        let japanese = [&[(7, 4), (26, 8)][..], &bytes(b"\x93\xfa\x96{")].concat();
        assert_eq!(read(&japanese).unwrap().text, "日本");
        let no_kanji = [(8, 4), (1, 8), (0x1fff, 13)];
        assert!(read(&no_kanji).is_none());
    }

    #[test]
    fn segments_in_different_character_sets_keep_their_texts() {
        let mut fields = [bytes("é1".as_bytes()), bytes(b"caf\xe9")].concat();
        assert_eq!(read(&fields).unwrap().text, "é1café");
        // With UTF-8 declared.
        fields.splice(..0, [(7, 4), (26, 8)]);
        assert_eq!(read(&fields).unwrap().text, "é1café");
    }

    #[test]
    fn only_fnc1_in_first_position_means_gs1() {
        // "A%", where the percent sign is a separator.
        let data = [(2, 4), (2, 9), (10 * 45 + 38, 11)];
        let read = |header: &[(usize, usize)]| {
            let read = read(&[header, &data].concat()).unwrap();
            assert_eq!(read.text.as_bytes(), read.bytes);
            (read.text, read.syntax)
        };
        assert_eq!(read(&[]), ("A%".into(), Syntax::Plain));
        assert_eq!(read(&[(5, 4)]), ("A\u{1d}".into(), Syntax::Gs1));
        // Second position: an application of two digits or one letter, or none.
        assert_eq!(
            read(&[(9, 4), (7, 8)]),
            ("07A\u{1d}".into(), Syntax::Application)
        );
        assert_eq!(
            read(&[(9, 4), (165, 8)]),
            ("AA\u{1d}".into(), Syntax::Application)
        );
        assert_eq!(read(&[(9, 4), (255, 8)]), ("A\u{1d}".into(), Syntax::Plain));
    }
}

#[cfg(test)]
mod header_proposal_tests {
    use super::*;

    type CoordinateList = Vec<(usize, usize)>;
    fn reference_format_coordinates(n: usize) -> (CoordinateList, CoordinateList) {
        let mut a: Vec<_> = (0..6).map(|i| (8, i)).collect();
        a.extend([(8, 7), (8, 8), (7, 8)]);
        a.extend((9..15).map(|i| (14 - i, 8)));
        let mut b: Vec<_> = (0..8).map(|i| (n - 1 - i, 8)).collect();
        b.extend((8..15).map(|i| (8, n - 15 + i)));
        (a, b)
    }

    fn reference_format_code(data: u16) -> u16 {
        let mut r = data;
        for _ in 0..10 {
            r = (r << 1) ^ if r & 512 != 0 { 0x537 } else { 0 };
        }
        ((data << 10) | r) ^ 0x5412
    }

    #[test]
    fn fixed_header_tables_match_original_for_all_models_and_codes() {
        for n in (21..=177).step_by(4) {
            let (new_a, new_b) = format_coordinates(n);
            let (reference_a, reference_b) = reference_format_coordinates(n);
            assert_eq!(new_a.as_slice(), reference_a.as_slice());
            assert_eq!(new_b.as_slice(), reference_b.as_slice());
        }
        for data in 0..32 {
            assert_eq!(format_code(data), reference_format_code(data));
        }
    }
}
