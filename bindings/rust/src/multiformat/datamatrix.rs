//! Independent ECC200 matrix decoding. Dimensions and Utah placement follow
//! ISO/IEC 16022. No external barcode decoder is linked.
use crate::multiformat::bit_reader::BitReader;
use crate::multiformat::qr::Payload;
use crate::multiformat::syntax::Syntax;
use crate::multiformat::{StructuredAppend, encoding, reed_solomon};
#[derive(Clone, Copy, Debug)]
pub struct Size {
    pub h: usize,
    pub w: usize,
    pub rh: usize,
    pub rw: usize,
    pub data: usize,
    pub ecc: usize,
    pub blocks: usize,
}
/// The symbol and one of its regions, each height and width in modules, the data and error
/// correction codewords, and the blocks they are split into.
const fn size(
    (h, w): (usize, usize),
    (rh, rw): (usize, usize),
    (data, ecc): (usize, usize),
    blocks: usize,
) -> Size {
    Size {
        h,
        w,
        rh,
        rw,
        data,
        ecc,
        blocks,
    }
}
pub const SIZES: &[Size] = &[
    size((8, 48), (6, 22), (18, 15), 1),
    size((8, 64), (6, 14), (24, 18), 1),
    size((8, 80), (6, 18), (32, 22), 1),
    size((8, 96), (6, 22), (38, 28), 1),
    size((8, 120), (6, 18), (49, 32), 1),
    size((8, 144), (6, 22), (63, 36), 1),
    size((12, 64), (10, 14), (43, 27), 1),
    size((12, 88), (10, 20), (64, 36), 1),
    size((16, 64), (14, 14), (62, 36), 1),
    size((20, 36), (18, 16), (44, 28), 1),
    size((20, 44), (18, 20), (56, 34), 1),
    size((20, 64), (18, 14), (84, 42), 1),
    size((22, 48), (20, 22), (72, 38), 1),
    size((24, 48), (22, 22), (80, 41), 1),
    size((24, 64), (22, 14), (108, 46), 1),
    size((26, 40), (24, 18), (70, 38), 1),
    size((26, 48), (24, 22), (90, 42), 1),
    size((26, 64), (24, 14), (118, 50), 1),
    size((10, 10), (8, 8), (3, 5), 1),
    size((12, 12), (10, 10), (5, 7), 1),
    size((14, 14), (12, 12), (8, 10), 1),
    size((16, 16), (14, 14), (12, 12), 1),
    size((18, 18), (16, 16), (18, 14), 1),
    size((20, 20), (18, 18), (22, 18), 1),
    size((22, 22), (20, 20), (30, 20), 1),
    size((24, 24), (22, 22), (36, 24), 1),
    size((26, 26), (24, 24), (44, 28), 1),
    size((32, 32), (14, 14), (62, 36), 1),
    size((36, 36), (16, 16), (86, 42), 1),
    size((40, 40), (18, 18), (114, 48), 1),
    size((44, 44), (20, 20), (144, 56), 1),
    size((48, 48), (22, 22), (174, 68), 1),
    size((52, 52), (24, 24), (204, 84), 2),
    size((64, 64), (14, 14), (280, 112), 2),
    size((72, 72), (16, 16), (368, 144), 4),
    size((80, 80), (18, 18), (456, 192), 4),
    size((88, 88), (20, 20), (576, 224), 4),
    size((96, 96), (22, 22), (696, 272), 4),
    size((104, 104), (24, 24), (816, 336), 6),
    size((120, 120), (18, 18), (1050, 408), 6),
    size((132, 132), (20, 20), (1304, 496), 8),
    size((144, 144), (22, 22), (1558, 620), 10),
    size((8, 18), (6, 16), (5, 7), 1),
    size((8, 32), (6, 14), (10, 11), 1),
    size((12, 26), (10, 24), (16, 14), 1),
    size((12, 36), (10, 16), (22, 18), 1),
    size((16, 36), (14, 16), (32, 24), 1),
    size((16, 48), (14, 22), (49, 28), 1),
];
/// The rows and the columns of the eight modules of a codeword, from the first bit to the last
/// one.
type Modules = [[isize; 8]; 2];
/// A usual codeword, from its last module.
const UTAH: Modules = [
    [-2, -2, -1, -1, -1, 0, 0, 0],
    [-2, -1, -2, -1, 0, -2, -1, 0],
];
/// The codewords that lie in several corners; negative numbers count from the end.
const CORNERS: [Modules; 4] = [
    [[-1, -1, -1, 0, 0, 1, 2, 3], [0, 1, 2, -2, -1, -1, -1, -1]],
    [[-3, -2, -1, 0, 0, 0, 0, 1], [0, 0, 0, -4, -3, -2, -1, -1]],
    [[-3, -2, -1, 0, 0, 1, 2, 3], [0, 0, 0, -2, -1, -1, -1, -1]],
    [[-1, -1, 0, 0, 0, 1, 1, 1], [0, -1, -3, -2, -1, -3, -2, -1]],
];
struct Placement<'a> {
    bits: &'a [bool],
    seen: Vec<bool>,
    rows: isize,
    cols: isize,
}
impl Placement<'_> {
    fn bit(&mut self, mut r: isize, mut c: isize) -> Option<bool> {
        if r < 0 {
            r += self.rows;
            c += 4 - (self.rows + 4) % 8;
        }
        if c < 0 {
            c += self.cols;
            r += 4 - (self.cols + 4) % 8;
        }
        if r >= self.rows {
            r -= self.rows;
        }
        if r < 0 || c < 0 || r >= self.rows || c >= self.cols {
            return None;
        }
        let i = (r * self.cols + c).cast_unsigned();
        self.seen[i] = true;
        Some(self.bits[i])
    }
    fn byte(&mut self, [rows, cols]: Modules) -> Option<u8> {
        let mut value = 0;
        for (r, c) in rows.into_iter().zip(cols) {
            value = (value << 1) | u8::from(self.bit(r, c)?);
        }
        Some(value)
    }
    fn utah(&mut self, r: isize, c: isize) -> Option<u8> {
        let [rows, cols] = UTAH;
        self.byte([rows.map(|row| r + row), cols.map(|col| c + col)])
    }
    fn corner(&mut self, [rows, cols]: Modules) -> Option<u8> {
        let from_end = |at: isize, size: isize| if at < 0 { size + at } else { at };
        let (nr, nc) = (self.rows, self.cols);
        self.byte([rows.map(|r| from_end(r, nr)), cols.map(|c| from_end(c, nc))])
    }
    fn read(&mut self) -> Option<Vec<u8>> {
        let nr = self.rows;
        let nc = self.cols;
        let mut row = 4;
        let mut col = 0;
        let mut out = Vec::new();
        loop {
            let corner = match (row - nr, col) {
                (0, 0) => Some(0),
                (-2, 0) if nc % 4 != 0 => Some(1),
                (-2, 0) if nc % 8 == 4 => Some(2),
                (4, 2) if nc % 8 == 0 => Some(3),
                _ => None,
            };
            if let Some(corner) = corner {
                out.push(self.corner(CORNERS[corner])?);
            }
            loop {
                if row < nr && col >= 0 && !self.seen[(row * nc + col).cast_unsigned()] {
                    out.push(self.utah(row, col)?);
                }
                row -= 2;
                col += 2;
                if row < 0 || col >= nc {
                    break;
                }
            }
            row += 1;
            col += 3;
            loop {
                if row >= 0 && col < nc && !self.seen[(row * nc + col).cast_unsigned()] {
                    out.push(self.utah(row, col)?);
                }
                row += 2;
                col -= 2;
                if row >= nr || col < 0 {
                    break;
                }
            }
            row += 3;
            col += 1;
            if row >= nr && col >= nc {
                break;
            }
        }
        Some(out)
    }
}
/// Reads the grid `matrix`, or the mirror image of the square symbol on it, whose border
/// looks the same. Returns whether it is mirrored.
pub fn decode_grid(matrix: &[bool], w: usize, h: usize) -> Option<(Payload, bool)> {
    if let Some(read) = decode_matrix(matrix, w, h) {
        return Some((read, false));
    }
    if w != h {
        return None;
    }
    let flipped: Vec<bool> = (0..w * w)
        .map(|i| matrix[(w - 1 - i % w) * w + w - 1 - i / w])
        .collect();
    decode_matrix(&flipped, w, h).map(|read| (read, true))
}
pub fn decode_matrix(matrix: &[bool], w: usize, h: usize) -> Option<Payload> {
    let size = SIZES.iter().find(|s| s.w == w && s.h == h)?;
    if matrix.len() != w * h {
        return None;
    }
    let cols = w / (size.rw + 2) * size.rw;
    let rows = h / (size.rh + 2) * size.rh;
    let mut bits = Vec::with_capacity(rows * cols);
    for y in 0..rows {
        for x in 0..cols {
            let xx = x + x / size.rw * 2 + 1;
            let yy = y + y / size.rh * 2 + 1;
            bits.push(matrix[yy * w + xx]);
        }
    }
    let code = Placement {
        bits: &bits,
        seen: vec![false; bits.len()],
        rows: (rows).cast_signed(),
        cols: (cols).cast_signed(),
    }
    .read()?;
    if code.len() != size.data + size.ecc {
        return None;
    }
    let lengths: Vec<usize> = (0..size.blocks)
        .map(|i| size.data / size.blocks + usize::from(i < size.data % size.blocks))
        .collect();
    let ec = size.ecc / size.blocks;
    let mut blocks: Vec<Vec<u8>> = lengths.iter().map(|&l| vec![0; l + ec]).collect();
    for i in 0..size.data {
        blocks[i % size.blocks][i / size.blocks] = code[i];
    }
    for i in 0..size.ecc {
        let block = if size.w == 144 {
            (i % size.blocks + 8) % size.blocks
        } else {
            i % size.blocks
        };
        blocks[block][lengths[block] + i / size.blocks] = code[size.data + i];
    }
    let field = reed_solomon::gf256(0x12d);
    let mut corrected = 0;
    for block in &mut blocks {
        corrected += field.correct(block, ec, 1)?;
    }
    let data: Vec<u8> = (0..size.data)
        .map(|i| blocks[i % size.blocks][i / size.blocks])
        .collect();
    Some(Payload {
        corrected,
        ..parse(&data)?
    })
}
/// The payload of the data codewords; the caller counts the corrections.
fn parse(data: &[u8]) -> Option<Payload> {
    let mut payload = Payload::default();
    let mut segment_start = 0;
    let mut eci = None;
    let mut upper = 0;
    let mut trailer: &[u8] = &[];
    let mut bits = BitReader::new(data);
    while let Some(c) = bits.take(8) {
        let first = bits.position() == 8;
        let out = &mut payload.bytes;
        match c {
            1..=128 => {
                out.push((c - 1).to_le_bytes()[0] + upper);
                upper = 0;
            }
            129 => break,
            130..=229 => out.extend(format!("{:02}", c - 130).as_bytes()),
            230 | 238 | 239 => triplets(c, &mut bits, out)?,
            231 => {
                let length = match usize::from(unrandomized(&mut bits)?) {
                    0 => bits.remaining() / 8,
                    long @ 250.. => (long - 249) * 250 + usize::from(unrandomized(&mut bits)?),
                    short => short,
                };
                for _ in 0..length {
                    out.push(unrandomized(&mut bits)?);
                }
            }
            232 => {
                if payload.syntax == Syntax::Plain {
                    payload.syntax = Syntax::after(out);
                }
                if !out.is_empty() {
                    out.push(29);
                }
            }
            233 if first => {
                let index = bits.take(4)? + 1;
                let count = 17 - bits.take(4)?;
                let id = [bits.take(8)?, bits.take(8)?];
                if !(index.max(2)..=16).contains(&count)
                    || id.iter().any(|v| !(1..=254).contains(v))
                {
                    return None;
                }
                payload.structured_append = Some(StructuredAppend {
                    index,
                    count,
                    id: Some(format!("{:03}{:03}", id[0], id[1])),
                    parity: None,
                });
            }
            234 if first => payload.reader_initialization = true,
            235 => upper = 128,
            236 | 237 => {
                let format = if c == 236 { b'5' } else { b'6' };
                out.extend([b'[', b')', b'>', 30, b'0', format, 29]);
                trailer = &[30, 4];
            }
            240 => {
                // EDIFACT: four characters in three codewords.
                while let Some(v) = bits.take(6).filter(|&v| v != 31) {
                    out.push((if v & 32 == 0 { v | 64 } else { v }).to_le_bytes()[0]);
                    if bits.position().is_multiple_of(8) && bits.remaining() <= 16 {
                        break;
                    }
                }
                bits.take(bits.position().wrapping_neg() % 8)?;
            }
            241 => {
                let segment = &out[segment_start..];
                payload.text += &encoding::decode_segment(segment, eci)?;
                segment_start = out.len();
                eci = Some(match bits.take(8)? {
                    short @ 0..=127 => short.checked_sub(1)?,
                    first @ 128..=191 => (first - 128) * 254 + bits.take(8)? + 126,
                    first => {
                        let middle = bits.take(8)?.checked_sub(1)?;
                        (first - 192) * 64516 + middle * 254 + bits.take(8)? + 16382
                    }
                });
            }
            254 if bits.remaining() == 0 => break,
            _ => return None,
        }
    }
    if payload.bytes.is_empty() || upper > 0 {
        return None;
    }
    payload.bytes.extend(trailer);
    payload.text += &encoding::decode_segment(&payload.bytes[segment_start..], eci)?;
    Some(payload)
}

/// The next byte of a Base 256 segment.
fn unrandomized(bits: &mut BitReader) -> Option<u8> {
    let value = bits.take(8)?.to_le_bytes()[0];
    let key = 149 * (bits.position() / 8) % 255 + 1;
    Some(value.wrapping_sub(key.to_le_bytes()[0]))
}

/// Reads the triplets of a C40 (230), X12 (238) or Text (239) segment, two codewords each,
/// up to the unlatch or the last codeword.
fn triplets(kind: usize, bits: &mut BitReader, out: &mut Vec<u8>) -> Option<()> {
    let letter = if kind == 239 { b'a' } else { b'A' };
    let mut shift = 0;
    let mut upper = 0;
    while bits.remaining() >= 16 {
        let first = bits.take(8)?;
        if first == 254 {
            break;
        }
        let value = (first * 256 + bits.take(8)?).checked_sub(1)?;
        for v in [value / 1600, value / 40 % 40, value % 40] {
            let byte = v.to_le_bytes()[0];
            let decoded = match (shift, byte) {
                (0, 0..=2) if kind == 238 => b"\r*>"[v],
                (0, 0..=2) => {
                    shift = v + 1;
                    continue;
                }
                (0, 3) => b' ',
                (0, 4..=13) => b'0' + byte - 4,
                (0, 14..=39) => letter + byte - 14,
                (0, _) => return None,
                (1, _) => byte,
                (2, 27) => {
                    out.push(29);
                    shift = 0;
                    continue;
                }
                (2, 30) => {
                    upper = 128;
                    shift = 0;
                    continue;
                }
                (2, _) => *b"!\"#$%&'()*+,-./:;<=>?@[\\]^_".get(v)?,
                _ if kind == 239 => *b"`ABCDEFGHIJKLMNOPQRSTUVWXYZ{|}~\x7f".get(v)?,
                _ => byte + 96,
            };
            out.push(decoded.wrapping_add(upper));
            upper = 0;
            shift = 0;
        }
    }
    Some(())
}

#[cfg(test)]
mod metadata_tests {
    use super::*;
    #[test]
    fn a_character_set_number_with_a_zero_codeword_is_refused() {
        assert_eq!(parse(&[241, 27, 66]).unwrap().text, "A");
        assert!(parse(&[241, 192, 0, 1, 66]).is_none());
    }
    #[test]
    fn reader_initialization_is_only_a_leading_control() {
        let read = parse(&[234, 66, 129]).unwrap();
        assert_eq!(read.text, "A");
        assert!(read.reader_initialization);
        assert!(parse(&[66, 234, 129]).is_none());
    }
    #[test]
    fn the_place_of_fnc1_says_what_the_text_is() {
        for (data, text, syntax) in [
            (&[66, 67, 129][..], "AB", Syntax::Plain),
            (&[232, 66, 232, 67, 129], "A\x1dB", Syntax::Gs1),
            (&[66, 232, 67, 129], "A\x1dB", Syntax::Application),
            (&[142, 232, 67, 129], "12\x1dB", Syntax::Application),
            (&[66, 67, 232, 67, 129], "AB\x1dB", Syntax::Plain),
        ] {
            let read = parse(data).unwrap();
            assert_eq!((&*read.text, read.syntax), (text, syntax));
        }
    }
    #[test]
    fn sequence_header_preserves_payload_and_file_identifier() {
        let read = parse(&[233, 0x3a, 1, 1, 66, 67, 129]).unwrap();
        assert_eq!(read.text, "AB");
        assert_eq!(
            read.structured_append,
            Some(StructuredAppend {
                index: 4,
                count: 7,
                id: Some("001001".into()),
                parity: None
            })
        );
        assert!(parse(&[233, 0xfa, 1, 1, 66, 129]).is_none());
    }
}
