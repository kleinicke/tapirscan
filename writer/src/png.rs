//! PNG output without dependencies: 8-bit gray or RGBA, per-row adaptive
//! filters and a small LZ77 + fixed-Huffman deflate. Files are lossless and
//! about a quarter to a third larger than zlib's best; barcode images are mostly
//! long runs and stay small.

// Casts take the low byte of checksum and bit accumulators on purpose, and
// match lengths (<= 258), distances (<= 32 768) and table indices (< 30) fit
// in u16.
#![allow(clippy::cast_possible_truncation)]

use crate::Image;

/// Encode `image` (1 or 4 channels) as a PNG file with `dpi` pixels per inch.
///
/// # Panics
///
/// If `channels` is neither 1 nor 4, or `data` is shorter than the image.
#[must_use]
pub fn png(image: &Image, dpi: Option<f32>) -> Vec<u8> {
    let (w, h, c) = (image.width, image.height, image.channels);
    assert!(c == 1 || c == 4, "PNG needs 1 or 4 channels");
    assert!(image.data.len() >= w * h * c, "image data too short");
    let color_type = if c == 1 { 0 } else { 6 };
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&dim(w).to_be_bytes());
    ihdr.extend_from_slice(&dim(h).to_be_bytes());
    ihdr.extend_from_slice(&[8, color_type, 0, 0, 0]);
    chunk(&mut out, *b"IHDR", &ihdr);
    if let Some(dpi) = dpi {
        #[allow(clippy::cast_sign_loss)] // `as` makes a negative number 0.
        let per_metre = (f64::from(dpi) / 0.0254).round() as u32;
        let mut phys = per_metre.to_be_bytes().repeat(2);
        phys.push(1); // The unit is the metre.
        chunk(&mut out, *b"pHYs", &phys);
    }
    chunk(&mut out, *b"IDAT", &zlib(&filter(&image.data, w, h, c)));
    chunk(&mut out, *b"IEND", &[]);
    out
}

fn dim(v: usize) -> u32 {
    u32::try_from(v).expect("PNG dimension fits in u32")
}

fn chunk(out: &mut Vec<u8>, kind: [u8; 4], body: &[u8]) {
    out.extend_from_slice(&dim(body.len()).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(&kind);
    out.extend_from_slice(body);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (n, e) in (0u32..).zip(t.iter_mut()) {
            let mut c = n;
            for _ in 0..8 {
                c = if c & 1 == 1 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            *e = c;
        }
        t
    });
    !bytes
        .iter()
        .fold(!0u32, |c, &b| table[usize::from((c as u8) ^ b)] ^ (c >> 8))
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for block in bytes.chunks(5552) {
        for &x in block {
            a += u32::from(x);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

/// Filtered scanlines: each row gets the filter (None, Sub, Up, Paeth) with
/// the smallest sum of absolute signed bytes, the usual PNG heuristic.
fn filter(data: &[u8], w: usize, h: usize, c: usize) -> Vec<u8> {
    let stride = w * c;
    let mut out = Vec::with_capacity((stride + 1) * h);
    let zero = vec![0u8; stride];
    let mut cand = vec![0u8; stride];
    let mut best = vec![0u8; stride];
    for y in 0..h {
        let row = &data[y * stride..(y + 1) * stride];
        let up = if y == 0 {
            &zero[..]
        } else {
            &data[(y - 1) * stride..y * stride]
        };
        let mut best_kind = 0u8;
        let mut best_cost = u64::MAX;
        for kind in [0u8, 1, 2, 4] {
            for i in 0..stride {
                let a = if i >= c { row[i - c] } else { 0 };
                let b = up[i];
                let p = match kind {
                    0 => 0,
                    1 => a,
                    2 => b,
                    _ => paeth(a, b, if i >= c { up[i - c] } else { 0 }),
                };
                cand[i] = row[i].wrapping_sub(p);
            }
            let cost: u64 = cand
                .iter()
                .map(|&v| u64::from(v.cast_signed().unsigned_abs()))
                .sum();
            if cost < best_cost {
                best_cost = cost;
                best_kind = kind;
                std::mem::swap(&mut best, &mut cand);
            }
        }
        out.push(best_kind);
        out.extend_from_slice(&best);
    }
    out
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (i16::from(a), i16::from(b), i16::from(c));
    let p = ia + ib - ic;
    let (pa, pb, pc) = ((p - ia).abs(), (p - ib).abs(), (p - ic).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// LSB-first bit writer.
struct Bits {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits {
    fn put(&mut self, value: u32, count: u32) {
        self.acc |= u64::from(value) << self.n;
        self.n += count;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    /// A Huffman code, stored most significant bit first.
    fn code(&mut self, code: u32, len: u32) {
        self.put(code.reverse_bits() >> (32 - len), len);
    }

    fn literal(&mut self, v: u16) {
        let v = u32::from(v);
        match v {
            0..=143 => self.code(0x30 + v, 8),
            144..=255 => self.code(0x190 + v - 144, 9),
            256..=279 => self.code(v - 256, 7),
            _ => self.code(0xC0 + v - 280, 8),
        }
    }
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

const WINDOW: usize = 1 << 15;
const MAX_MATCH: usize = 258;
const HASH_BITS: u32 = 15;
const CHAIN: usize = 24;

/// Index of the last table entry whose base is at most `v`.
fn bucket(table: &[u16], v: u16) -> usize {
    table.partition_point(|&b| b <= v) - 1
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut bits = Bits {
        out: vec![0x78, 0x01],
        acc: 0,
        n: 0,
    };
    // One final block with the fixed Huffman codes.
    bits.put(1, 1);
    bits.put(1, 2);
    let hash = |i: usize| {
        let v = u32::from(data[i]) | u32::from(data[i + 1]) << 8 | u32::from(data[i + 2]) << 16;
        (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    };
    let mut head = vec![usize::MAX; 1 << HASH_BITS];
    let mut prev = vec![usize::MAX; WINDOW];
    let insert = |i: usize, head: &mut [usize], prev: &mut [usize]| {
        if i + 2 < data.len() {
            let k = hash(i);
            prev[i % WINDOW] = head[k];
            head[k] = i;
        }
    };
    let mut i = 0;
    while i < data.len() {
        let mut best = (0usize, 0usize);
        if i + 2 < data.len() {
            let limit = (data.len() - i).min(MAX_MATCH);
            let mut cand = head[hash(i)];
            for _ in 0..CHAIN {
                if cand == usize::MAX || i - cand > WINDOW - 1 {
                    break;
                }
                if data[cand + best.0.min(limit - 1)] == data[i + best.0.min(limit - 1)] {
                    let len = data[cand..cand + limit]
                        .iter()
                        .zip(&data[i..i + limit])
                        .take_while(|(a, b)| a == b)
                        .count();
                    if len > best.0 {
                        best = (len, i - cand);
                        if len == limit {
                            break;
                        }
                    }
                }
                let next = prev[cand % WINDOW];
                if next == usize::MAX || next >= cand {
                    break;
                }
                cand = next;
            }
        }
        if best.0 >= 3 {
            let (len, dist) = (best.0 as u16, best.1 as u16);
            let l = bucket(&LEN_BASE, len);
            bits.literal(257 + l as u16);
            bits.put(u32::from(len - LEN_BASE[l]), u32::from(LEN_EXTRA[l]));
            let d = bucket(&DIST_BASE, dist);
            bits.code(d as u32, 5);
            bits.put(u32::from(dist - DIST_BASE[d]), u32::from(DIST_EXTRA[d]));
            for k in i..i + best.0 {
                insert(k, &mut head, &mut prev);
            }
            i += best.0;
        } else {
            bits.literal(u16::from(data[i]));
            insert(i, &mut head, &mut prev);
            i += 1;
        }
    }
    bits.literal(256);
    bits.put(0, 7);
    let mut out = bits.out;
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_match_known_values() {
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn png_has_header_and_compresses_runs() {
        let image = Image {
            width: 300,
            height: 200,
            channels: 1,
            data: (0..300 * 200)
                .map(|i| if (i % 300) / 7 % 2 == 0 { 0 } else { 255 })
                .collect(),
        };
        let file = png(&image, Some(300.0));
        assert_eq!(&file[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&file[12..16], b"IHDR");
        assert_eq!(&file[37..50], b"pHYs\0\0\x2e\x23\0\0\x2e\x23\x01");
        assert!(file.ends_with(&[0xAE, 0x42, 0x60, 0x82]));
        assert!(file.len() < 1200, "{} bytes", file.len());
    }
}
