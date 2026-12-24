//! A part of an image with even light. Shade, glare and dull print take contrast from a
//! symbol or from a part of it.
#![forbid(unsafe_code)]
use crate::multiformat::numeric::{f32_u8, usize_f32};
use crate::multiformat::sampling::Gray;

/// Side in pixels of the blocks whose darkest and lightest levels are compared.
const BLOCK: usize = 16;
/// Least difference between the two that is stretched to all levels: that of dull print, but
/// not that of noise.
const LEAST: f32 = 12.;

/// The gray levels of `image` between the columns `left` and `right` and the rows `top` and
/// `bottom`, stretched between the darkest and the lightest one around each pixel. Plain
/// ground gets the middle one.
pub(crate) fn evened(image: Gray<'_>, [left, top, right, bottom]: [usize; 4]) -> Vec<u8> {
    let columns = (right - left).div_ceil(BLOCK);
    let rows = |from: usize| {
        let rows = image.data[from * image.width..].chunks_exact(image.width);
        rows.map(|row| &row[left..right])
    };
    let mut ranges = Vec::new();
    for y in (top..bottom).step_by(BLOCK) {
        let mut range = vec![[u8::MAX, 0]; columns];
        for row in rows(y).take(BLOCK.min(bottom - y)) {
            for ([dark, light], pixels) in range.iter_mut().zip(row.chunks(BLOCK)) {
                *dark = pixels.iter().fold(*dark, |a, b| a.min(*b));
                *light = pixels.iter().fold(*light, |a, b| a.max(*b));
            }
        }
        ranges.extend(range.iter().map(|range| range.map(f32::from)));
    }
    // A block between two bars or inside a wide one shows no contrast of its own.
    let ranges = near(&ranges, columns, |[a, b, c]| {
        [a[0].min(b[0]).min(c[0]), a[1].max(b[1]).max(c[1])]
    });
    let ranges = near(&ranges, columns, |[a, b, c]| {
        [0, 1].map(|i| (a[i] + 2. * b[i] + c[i]) / 4.)
    });
    let blocks: Vec<_> = ranges
        .iter()
        .map(|[dark, light]| [(dark + light) / 2., 230. / (light - dark).max(LEAST)])
        .collect();
    let part: [f32; BLOCK] = std::array::from_fn(|i| (usize_f32(i) + 0.5) / usize_f32(BLOCK));
    let between = |a: [f32; 2], b: [f32; 2], part: f32| [0, 1].map(|i| a[i] + (b[i] - a[i]) * part);
    let last = blocks.len() / columns - 1;
    let mut out = Vec::with_capacity((right - left) * (bottom - top));
    for (y, row) in rows(top).take(bottom - top).enumerate() {
        let y = y + BLOCK / 2;
        let above = &blocks[(y / BLOCK).saturating_sub(1) * columns..][..columns];
        let below = &blocks[(y / BLOCK).min(last) * columns..][..columns];
        let nodes = above.iter().zip(below);
        let nodes: Vec<_> = nodes
            .map(|(a, b)| between(*a, *b, part[y % BLOCK]))
            .collect();
        let mut even = |pixels: &[u8], left: [f32; 2], right: [f32; 2]| {
            out.extend(pixels.iter().zip(&part).map(|(level, part)| {
                let [middle, gain] = between(left, right, *part);
                f32_u8(127. + (f32::from(*level) - middle) * gain)
            }));
        };
        let (first, rest) = row.split_at(row.len().min(BLOCK / 2));
        even(first, nodes[0], nodes[0]);
        for (i, pixels) in rest.chunks(BLOCK).enumerate() {
            even(pixels, nodes[i], nodes[(i + 1).min(columns - 1)]);
        }
    }
    out
}

/// `of` each block between its neighbours, first in its row, then in its column.
fn near(
    blocks: &[[f32; 2]],
    columns: usize,
    of: impl Fn([[f32; 2]; 3]) -> [f32; 2],
) -> Vec<[f32; 2]> {
    let mut wide = Vec::with_capacity(blocks.len());
    for row in blocks.chunks_exact(columns) {
        let at = |x: usize| row[x.min(columns - 1)];
        wide.extend((0..columns).map(|x| of([at(x.saturating_sub(1)), at(x), at(x + 1)])));
    }
    let at = |i: usize| wide.get(i).copied();
    let column = |i: usize| {
        let above = i.checked_sub(columns).and_then(at).unwrap_or(wide[i]);
        of([above, wide[i], at(i + columns).unwrap_or(wide[i])])
    };
    (0..wide.len()).map(column).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bars of 4 pixels in a light that falls to a quarter from left to right.
    #[test]
    fn bars_in_fading_light_get_the_same_levels() {
        let (width, height) = (400, 50);
        let row = (0..width).map(|x| {
            let light = 240. * 0.25_f32.powf(usize_f32(x) / usize_f32(width));
            f32_u8(if x / 4 % 2 == 0 { light } else { light * 0.6 })
        });
        let pixels = row.collect::<Vec<_>>().repeat(height);
        let part = evened(Gray::new(&pixels, width, height), [40, 3, 380, 47]);
        assert_eq!(part.len(), 340 * 44);
        for (i, level) in part.iter().enumerate() {
            let light = i % 340 / 4 % 2 == 0;
            assert!(
                if light { *level > 160 } else { *level < 90 },
                "{i}: {level}"
            );
        }
    }

    #[test]
    fn plain_images_of_any_size_get_the_middle_level() {
        for (width, height) in [(1, 1), (3, 40), (17, 7), (16, 33)] {
            let pixels = vec![100; width * height];
            let even = evened(Gray::new(&pixels, width, height), [0, 0, width, height]);
            assert_eq!(even, vec![127; width * height], "{width} x {height}");
        }
    }
}
