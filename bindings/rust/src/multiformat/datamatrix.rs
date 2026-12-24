//! Independent ECC200 matrix decoding. Dimensions and Utah placement follow
//! ISO/IEC 16022. No external barcode decoder is linked.
use crate::multiformat::bit_reader::BitReader;
use crate::multiformat::qr::Payload;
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
pub const SIZES: &[Size] = &[
    Size {
        h: 8,
        w: 48,
        rh: 6,
        rw: 22,
        data: 18,
        ecc: 15,
        blocks: 1,
    },
    Size {
        h: 8,
        w: 64,
        rh: 6,
        rw: 14,
        data: 24,
        ecc: 18,
        blocks: 1,
    },
    Size {
        h: 8,
        w: 80,
        rh: 6,
        rw: 18,
        data: 32,
        ecc: 22,
        blocks: 1,
    },
    Size {
        h: 8,
        w: 96,
        rh: 6,
        rw: 22,
        data: 38,
        ecc: 28,
        blocks: 1,
    },
    Size {
        h: 8,
        w: 120,
        rh: 6,
        rw: 18,
        data: 49,
        ecc: 32,
        blocks: 1,
    },
    Size {
        h: 8,
        w: 144,
        rh: 6,
        rw: 22,
        data: 63,
        ecc: 36,
        blocks: 1,
    },
    Size {
        h: 12,
        w: 64,
        rh: 10,
        rw: 14,
        data: 43,
        ecc: 27,
        blocks: 1,
    },
    Size {
        h: 12,
        w: 88,
        rh: 10,
        rw: 20,
        data: 64,
        ecc: 36,
        blocks: 1,
    },
    Size {
        h: 16,
        w: 64,
        rh: 14,
        rw: 14,
        data: 62,
        ecc: 36,
        blocks: 1,
    },
    Size {
        h: 20,
        w: 36,
        rh: 18,
        rw: 16,
        data: 44,
        ecc: 28,
        blocks: 1,
    },
    Size {
        h: 20,
        w: 44,
        rh: 18,
        rw: 20,
        data: 56,
        ecc: 34,
        blocks: 1,
    },
    Size {
        h: 20,
        w: 64,
        rh: 18,
        rw: 14,
        data: 84,
        ecc: 42,
        blocks: 1,
    },
    Size {
        h: 22,
        w: 48,
        rh: 20,
        rw: 22,
        data: 72,
        ecc: 38,
        blocks: 1,
    },
    Size {
        h: 24,
        w: 48,
        rh: 22,
        rw: 22,
        data: 80,
        ecc: 41,
        blocks: 1,
    },
    Size {
        h: 24,
        w: 64,
        rh: 22,
        rw: 14,
        data: 108,
        ecc: 46,
        blocks: 1,
    },
    Size {
        h: 26,
        w: 40,
        rh: 24,
        rw: 18,
        data: 70,
        ecc: 38,
        blocks: 1,
    },
    Size {
        h: 26,
        w: 48,
        rh: 24,
        rw: 22,
        data: 90,
        ecc: 42,
        blocks: 1,
    },
    Size {
        h: 26,
        w: 64,
        rh: 24,
        rw: 14,
        data: 118,
        ecc: 50,
        blocks: 1,
    },
    Size {
        h: 10,
        w: 10,
        rh: 8,
        rw: 8,
        data: 3,
        ecc: 5,
        blocks: 1,
    },
    Size {
        h: 12,
        w: 12,
        rh: 10,
        rw: 10,
        data: 5,
        ecc: 7,
        blocks: 1,
    },
    Size {
        h: 14,
        w: 14,
        rh: 12,
        rw: 12,
        data: 8,
        ecc: 10,
        blocks: 1,
    },
    Size {
        h: 16,
        w: 16,
        rh: 14,
        rw: 14,
        data: 12,
        ecc: 12,
        blocks: 1,
    },
    Size {
        h: 18,
        w: 18,
        rh: 16,
        rw: 16,
        data: 18,
        ecc: 14,
        blocks: 1,
    },
    Size {
        h: 20,
        w: 20,
        rh: 18,
        rw: 18,
        data: 22,
        ecc: 18,
        blocks: 1,
    },
    Size {
        h: 22,
        w: 22,
        rh: 20,
        rw: 20,
        data: 30,
        ecc: 20,
        blocks: 1,
    },
    Size {
        h: 24,
        w: 24,
        rh: 22,
        rw: 22,
        data: 36,
        ecc: 24,
        blocks: 1,
    },
    Size {
        h: 26,
        w: 26,
        rh: 24,
        rw: 24,
        data: 44,
        ecc: 28,
        blocks: 1,
    },
    Size {
        h: 32,
        w: 32,
        rh: 14,
        rw: 14,
        data: 62,
        ecc: 36,
        blocks: 1,
    },
    Size {
        h: 36,
        w: 36,
        rh: 16,
        rw: 16,
        data: 86,
        ecc: 42,
        blocks: 1,
    },
    Size {
        h: 40,
        w: 40,
        rh: 18,
        rw: 18,
        data: 114,
        ecc: 48,
        blocks: 1,
    },
    Size {
        h: 44,
        w: 44,
        rh: 20,
        rw: 20,
        data: 144,
        ecc: 56,
        blocks: 1,
    },
    Size {
        h: 48,
        w: 48,
        rh: 22,
        rw: 22,
        data: 174,
        ecc: 68,
        blocks: 1,
    },
    Size {
        h: 52,
        w: 52,
        rh: 24,
        rw: 24,
        data: 204,
        ecc: 84,
        blocks: 2,
    },
    Size {
        h: 64,
        w: 64,
        rh: 14,
        rw: 14,
        data: 280,
        ecc: 112,
        blocks: 2,
    },
    Size {
        h: 72,
        w: 72,
        rh: 16,
        rw: 16,
        data: 368,
        ecc: 144,
        blocks: 4,
    },
    Size {
        h: 80,
        w: 80,
        rh: 18,
        rw: 18,
        data: 456,
        ecc: 192,
        blocks: 4,
    },
    Size {
        h: 88,
        w: 88,
        rh: 20,
        rw: 20,
        data: 576,
        ecc: 224,
        blocks: 4,
    },
    Size {
        h: 96,
        w: 96,
        rh: 22,
        rw: 22,
        data: 696,
        ecc: 272,
        blocks: 4,
    },
    Size {
        h: 104,
        w: 104,
        rh: 24,
        rw: 24,
        data: 816,
        ecc: 336,
        blocks: 6,
    },
    Size {
        h: 120,
        w: 120,
        rh: 18,
        rw: 18,
        data: 1050,
        ecc: 408,
        blocks: 6,
    },
    Size {
        h: 132,
        w: 132,
        rh: 20,
        rw: 20,
        data: 1304,
        ecc: 496,
        blocks: 8,
    },
    Size {
        h: 144,
        w: 144,
        rh: 22,
        rw: 22,
        data: 1558,
        ecc: 620,
        blocks: 10,
    },
    Size {
        h: 8,
        w: 18,
        rh: 6,
        rw: 16,
        data: 5,
        ecc: 7,
        blocks: 1,
    },
    Size {
        h: 8,
        w: 32,
        rh: 6,
        rw: 14,
        data: 10,
        ecc: 11,
        blocks: 1,
    },
    Size {
        h: 12,
        w: 26,
        rh: 10,
        rw: 24,
        data: 16,
        ecc: 14,
        blocks: 1,
    },
    Size {
        h: 12,
        w: 36,
        rh: 10,
        rw: 16,
        data: 22,
        ecc: 18,
        blocks: 1,
    },
    Size {
        h: 16,
        w: 36,
        rh: 14,
        rw: 16,
        data: 32,
        ecc: 24,
        blocks: 1,
    },
    Size {
        h: 16,
        w: 48,
        rh: 14,
        rw: 22,
        data: 49,
        ecc: 28,
        blocks: 1,
    },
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
    fn byte(&mut self, coords: &[(isize, isize)]) -> Option<u8> {
        let mut value = 0;
        for &(r, c) in coords {
            value = (value << 1) | u8::from(self.bit(r, c)?);
        }
        Some(value)
    }
    fn utah(&mut self, r: isize, c: isize) -> Option<u8> {
        self.byte(&[
            (r - 2, c - 2),
            (r - 2, c - 1),
            (r - 1, c - 2),
            (r - 1, c - 1),
            (r - 1, c),
            (r, c - 2),
            (r, c - 1),
            (r, c),
        ])
    }
    fn read(&mut self) -> Option<Vec<u8>> {
        let nr = self.rows;
        let nc = self.cols;
        let mut row = 4;
        let mut col = 0;
        let mut out = Vec::new();
        loop {
            if row == nr && col == 0 {
                out.push(self.byte(&[
                    (nr - 1, 0),
                    (nr - 1, 1),
                    (nr - 1, 2),
                    (0, nc - 2),
                    (0, nc - 1),
                    (1, nc - 1),
                    (2, nc - 1),
                    (3, nc - 1),
                ])?);
            }
            if row == nr - 2 && col == 0 && nc % 4 != 0 {
                out.push(self.byte(&[
                    (nr - 3, 0),
                    (nr - 2, 0),
                    (nr - 1, 0),
                    (0, nc - 4),
                    (0, nc - 3),
                    (0, nc - 2),
                    (0, nc - 1),
                    (1, nc - 1),
                ])?);
            }
            if row == nr + 4 && col == 2 && nc % 8 == 0 {
                out.push(self.byte(&[
                    (nr - 1, 0),
                    (nr - 1, nc - 1),
                    (0, nc - 3),
                    (0, nc - 2),
                    (0, nc - 1),
                    (1, nc - 3),
                    (1, nc - 2),
                    (1, nc - 1),
                ])?);
            }
            if row == nr - 2 && col == 0 && nc % 8 == 4 {
                out.push(self.byte(&[
                    (nr - 3, 0),
                    (nr - 2, 0),
                    (nr - 1, 0),
                    (0, nc - 2),
                    (0, nc - 1),
                    (1, nc - 1),
                    (2, nc - 1),
                    (3, nc - 1),
                ])?);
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
            232 if out.is_empty() => payload.gs1 = true,
            232 => out.push(29),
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
