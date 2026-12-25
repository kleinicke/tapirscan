//! Rectangular Micro QR sampled-grid decoding for all 32 sizes, M/H correction.
//! This module does not locate symbols in images or guess a sampling transform.
use crate::multiformat::{qr, reed_solomon, rmqr_tables as table};

/// Wrong modules that a format word counts at most, and most in both words.
const LOST: usize = 5;
const FORMAT_ERRORS: usize = 8;

pub(crate) fn format_position(
    bit: usize,
    width: usize,
    height: usize,
    right: bool,
) -> (usize, usize) {
    if right {
        if bit < 15 {
            (width - 8 + bit / 5, height - 6 + bit % 5)
        } else {
            (width - 5 + bit - 15, height - 6)
        }
    } else {
        left_format_position(bit)
    }
}

/// Module of format bit `bit` in the copy beside the finder, which is in the
/// same place at every size.
pub(crate) fn left_format_position(bit: usize) -> (usize, usize) {
    if bit < 15 {
        (8 + bit / 5, 1 + bit % 5)
    } else {
        (11, 1 + bit - 15)
    }
}

/// The format of a symbol of size `version`, of which only the correction level is open: that
/// whose two words are nearer to the printed ones, of which one may be lost.
fn format(matrix: &[bool], version: usize) -> Option<usize> {
    let (width, height) = (table::WIDTH[version], table::HEIGHT[version]);
    let errors = |info: usize| -> usize {
        let wrong = |(right, words): (bool, [u32; 64])| {
            let wrong = |&bit: &usize| {
                let (x, y) = format_position(bit, width, height, right);
                matrix[y * width + x] != (words[info] >> bit & 1 == 1)
            };
            (0..18).filter(wrong).count().min(LOST)
        };
        let copies = [
            (false, table::FORMAT_INFO_LEFT),
            (true, table::FORMAT_INFO_RIGHT),
        ];
        copies.into_iter().map(wrong).sum()
    };
    let [medium, high] = [version, version + 32].map(|info| (errors(info), info));
    let best = medium.min(high);
    (medium.0 != high.0 && best.0 <= FORMAT_ERRORS).then_some(best.1)
}

/// Columns of the alignment patterns of symbols `width` modules wide.
fn alignment_columns(width: usize) -> impl Iterator<Item = usize> {
    let group = table::WIDTH[..5].iter().position(|&w| w == width);
    let columns = group.map_or(&[][..], |group| &table::TABLE_D1[group * 4..group * 4 + 4]);
    columns.iter().copied().filter(|&column| column > 0)
}

/// Whether all symbols of `width` and `height` have a dark (`Some(true)`) or a light module at
/// `x` and `y`.
pub(crate) fn shared(width: usize, height: usize, x: usize, y: usize) -> Option<bool> {
    let ring = |[column, row]: [usize; 2]| x.abs_diff(column).max(y.abs_diff(row));
    // From the corners without a finder pattern.
    let corner = (x + height - 1 - y).min(width - 1 - x + y);
    let aligned = alignment_columns(width).map(|column| x.abs_diff(column));
    let beside = aligned.min().unwrap_or(usize::MAX);
    if ring([3, 3]) <= 4 {
        Some(!matches!(ring([3, 3]), 2 | 4))
    } else if ring([width - 3, height - 3]) <= 2 {
        Some(ring([width - 3, height - 3]) != 1)
    } else if corner <= 1 {
        Some(true)
    } else if corner == 2 && (x == 1 || x == width - 2) {
        Some(false)
    } else if y == 0 || y == height - 1 {
        Some(beside <= 1 || x.is_multiple_of(2))
    } else if beside == 1 && (y <= 2 || y >= height - 3) {
        Some(true)
    } else {
        (x == 0 || x == width - 1 || beside == 0).then_some(y.is_multiple_of(2))
    }
}

fn reserved(w: usize, h: usize) -> Vec<bool> {
    let shared = (0..w * h).map(|at| shared(w, h, at % w, at / w).is_some());
    let mut mask: Vec<bool> = shared.collect();
    for (right, bit) in [false, true]
        .into_iter()
        .flat_map(|right| (0..18).map(move |bit| (right, bit)))
    {
        let (x, y) = format_position(bit, w, h, right);
        mask[y * w + x] = true;
    }
    mask
}

fn codewords(matrix: &[bool], w: usize, h: usize, count: usize) -> Option<Vec<u8>> {
    let mask = reserved(w, h);
    let mut bytes = vec![0; count];
    let mut at = 0;
    let mut up = true;
    for right in (1..w - 1).rev().step_by(2) {
        for offset in 0..h {
            let y = if up { h - 1 - offset } else { offset };
            for x in [right, right - 1] {
                if mask[y * w + x] {
                    continue;
                }
                if at < count * 8 {
                    let value = matrix[y * w + x] ^ (y / 2 + x / 3).is_multiple_of(2);
                    bytes[at / 8] |= u8::from(value) << (7 - at % 8);
                }
                at += 1;
            }
        }
        up = !up;
    }
    (at >= count * 8 && at < count * 8 + 8).then_some(bytes)
}

fn correct(stream: &[u8], data_count: usize, block_count: usize) -> Option<(Vec<u8>, usize)> {
    let ecc = (stream.len() - data_count) / block_count;
    if !(stream.len() - data_count).is_multiple_of(block_count) {
        return None;
    }
    let short = data_count / block_count;
    let short_count = block_count - data_count % block_count;
    let sizes: Vec<_> = (0..block_count)
        .map(|i| short + usize::from(i >= short_count))
        .collect();
    let mut blocks: Vec<_> = sizes.iter().map(|&n| vec![0; n + ecc]).collect();
    let mut at = 0;
    for col in 0..=short {
        for (block, &n) in blocks.iter_mut().zip(&sizes) {
            if col < n {
                block[col] = *stream.get(at)?;
                at += 1;
            }
        }
    }
    for col in 0..ecc {
        for (block, &n) in blocks.iter_mut().zip(&sizes) {
            block[n + col] = *stream.get(at)?;
            at += 1;
        }
    }
    let mut data = Vec::with_capacity(data_count);
    let mut corrected = 0;
    let field = reed_solomon::gf256(0x11d);
    for (block, &n) in blocks.iter_mut().zip(&sizes) {
        corrected += field.correct(block, ecc, 0)?;
        data.extend_from_slice(&block[..n]);
    }
    Some((data, corrected))
}

/// Decode an upright module grid without quiet zones. Dimensions and format
/// information must agree; ambiguous format copies are rejected.
pub fn decode_matrix(matrix: &[bool], width: usize, height: usize) -> Option<qr::Payload> {
    let version = (0..32).find(|&i| table::WIDTH[i] == width && table::HEIGHT[i] == height)?;
    if matrix.len() != width * height {
        return None;
    }
    let info = format(matrix, version)?;
    let stream = codewords(matrix, width, height, table::TOTAL_CODEWORDS[version])?;
    let (data, corrected) = correct(&stream, table::DATA_CODEWORDS[info], table::BLOCKS[info])?;
    let mut payload = qr::parse(&data, version, true)?;
    payload.corrected = corrected;
    Some(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_layout_has_the_standard_capacity() {
        for i in 0..32 {
            let (w, h) = (table::WIDTH[i], table::HEIGHT[i]);
            assert!(
                codewords(&vec![false; w * h], w, h, table::TOTAL_CODEWORDS[i]).is_some(),
                "{w}x{h}"
            );
            assert!(decode_matrix(&vec![false; w * h], w, h).is_none());
        }
    }

    #[test]
    fn malformed_dimensions_never_index_or_allocate() {
        for (w, h) in [(0, 0), (usize::MAX, 7), (43, 7), (43, usize::MAX)] {
            assert!(decode_matrix(&[], w, h).is_none());
        }
    }

    #[test]
    fn two_damaged_format_words_tell_the_level_together() {
        let symbol = crate::multiformat::qr_detect::rectangular::tests::SYMBOL;
        let (width, height) = (symbol[0].len(), symbol.len());
        let printed: Vec<bool> = symbol
            .concat()
            .bytes()
            .map(|module| module == b'1')
            .collect();
        // Wrong modules of the left and of the right word.
        for (wrong, reads) in [([4, 4], true), ([18, 3], true), ([7, 7], false)] {
            let mut matrix = printed.clone();
            for (right, wrong) in [false, true].into_iter().zip(wrong) {
                for bit in 0..wrong {
                    let (x, y) = format_position(bit * 7 % 18, width, height, right);
                    matrix[y * width + x] ^= true;
                }
            }
            let text = decode_matrix(&matrix, width, height).map(|read| read.text);
            assert_eq!(text.as_deref() == Some("TAPIR"), reads, "{wrong:?}");
        }
    }
}
