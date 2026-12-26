//! The noise of a camera in little light. Without it the readers find far fewer patterns to
//! check, and read more of the symbols.

use crate::multiformat::sampling::Gray;

/// Steps between pixels, in levels, from which on they are worth removing: for the readers of
/// bar codes, and for those of 2D and postal codes, which check every place that resembles one.
const LEAST: [u8; 2] = [20, 5];

/// `image`, or if it is noisy a copy in `buffer` with less noise, for readers of bar codes alone
/// or also of 2D or postal codes, `matrix`.
pub(crate) fn without_noise<'a>(
    image: Gray<'a>,
    matrix: bool,
    buffer: &'a mut Vec<u8>,
) -> Gray<'a> {
    let most = steps(image);
    if most < LEAST[usize::from(matrix)] {
        return image;
    }
    buffer.clear();
    buffer.extend_from_slice(&image.data[..image.width * image.height]);
    smooth(buffer, image.width, most);
    // That leaves about half of the noise.
    smooth(buffer, image.width, most / 2 + most / 10);
    Gray::new(buffer, image.width, image.height)
}

/// Largest step between two pixels that noise explains; 0 where hardly any place shows it.
/// Black and white pixels, where a camera clips its noise, do not count.
fn steps(image: Gray<'_>) -> u8 {
    /// Places along each side.
    const PLACES: usize = 64;
    let (width, height) = (image.width, image.height);
    if width.min(height) < 4 * PLACES {
        return 0;
    }
    let place = |i: usize, side: usize| (2 * i + 1) * side / (2 * PLACES);
    let [mut bends, mut corners] = [const { Vec::new() }; 2];
    for y in (0..PLACES).map(|y| place(y, height)) {
        let rows = [y - 1, y, y + 1].map(|y| &image.data[y * width..][..width]);
        for x in (0..PLACES).map(|x| place(x, width)) {
            if !(8..248).contains(&rows[1][x]) {
                continue;
            }
            let [above, bend, below] = rows.map(|row| {
                let [left, level, right] = [row[x - 1], row[x], row[x + 1]].map(i32::from);
                left + right - 2 * level
            });
            bends.push(bend.unsigned_abs());
            // Bars and the edges of modules bend alike in the rows above and below.
            corners.push((above + below - 2 * bend).unsigned_abs());
        }
    }
    let count = bends.len();
    if 4 * count < PLACES * PLACES {
        return 0;
    }
    let bend = *bends.select_nth_unstable(count / 2).1;
    let corner = *corners.select_nth_unstable(count / 4).1;
    // About four standard deviations of the noise. Where a symbol fills the image, a quarter of the
    // places often still have no corner of a module.
    let most = (5 * bend / 2).min(6 * corner);
    // Noise has a `corner` of 1.16 `bend`, and in a compressed photo, where it is weak, often half
    // as much. Strong steps with less than 0.75 are turned modules of a few pixels or a texture.
    if most > 30 && 4 * corner < 3 * bend {
        return 0;
    }
    u8::try_from(most).unwrap_or(u8::MAX)
}

/// Replace each pixel of an image `width` pixels wide by the mean of its neighbours, weighted
/// 1:2:1 along rows and columns. Those further than `most` levels away count as equal to it, so
/// that edges stay as sharp as they are.
fn smooth(pixels: &mut [u8], width: usize, most: u8) {
    // Means of two bytes are bytes, which leaves room for more pixels in a vector. Rounding
    // every other one up keeps the picture from getting darker.
    let up = |a: u8, b: u8| (a | b) - ((a ^ b) >> 1);
    let down = |a: u8, b: u8| a.midpoint(b);
    let inner = width - 2;
    let mut above = pixels[..width].to_vec();
    let mut row = above.clone();
    for y in 1..pixels.len() / width - 1 {
        let (upper, below) = pixels.split_at_mut((y + 1) * width);
        let out = &mut upper[y * width..];
        row.copy_from_slice(out);
        let [a, r, b] =
            [&above, &row, &below[..width]].map(|row| [0, 1, 2].map(|x| &row[x..][..inner]));
        for (x, out) in out[1..][..inner].iter_mut().enumerate() {
            let level = r[1][x];
            let near = |other: &[u8]| {
                if other[x].abs_diff(level) <= most {
                    other[x]
                } else {
                    level
                }
            };
            let corners = up(down(near(a[0]), near(b[2])), down(near(a[2]), near(b[0])));
            let sides = up(down(near(a[1]), near(b[1])), down(near(r[0]), near(r[2])));
            *out = up(down(corners, level), sides);
        }
        std::mem::swap(&mut above, &mut row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::{numeric::usize_u32, qr_detect::policy_tests::draw_tapirscan};
    use crate::{Format, Image};

    const SIZE: [usize; 2] = [900, 700];

    /// Add noise of up to `most` levels either way.
    fn add_noise(pixels: &mut [u8], most: u32) {
        let mut state = 1_u32;
        for pixel in pixels {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let level = u32::from(*pixel) + (state >> 16) % (2 * most + 1);
            *pixel = u8::try_from(level.saturating_sub(most).min(255)).unwrap();
        }
    }

    fn steps_of(pixels: &[u8]) -> u8 {
        steps(Gray::new(pixels, SIZE[0], SIZE[1]))
    }

    #[test]
    fn noise_is_told_from_bars_modules_and_clipped_paper() {
        let drawn = |level: fn(usize, usize) -> u8| -> Vec<u8> {
            let place = |i| (i % SIZE[0], i / SIZE[0]);
            let places = (0..SIZE[0] * SIZE[1]).map(place);
            places.map(|(x, y)| level(x, y)).collect()
        };
        let bars = drawn(|x, _| [60, 200][x / 8 % 2]);
        let modules = drawn(|x, y| [60, 200][(x / 3 * 7 + y / 3 * 5 + x / 3 * (y / 3)) % 11 % 2]);
        // Random modules of 2 pixels, turned by 30 degrees, each pixel the mean of four places.
        let turned = drawn(|x, y| {
            let level = |right: usize, down: usize| {
                let (x, y) = (2 * x + right, 2 * y + down);
                let column = (x * 26 + y * 15) / 120;
                let row = (y * 26 + 15 * (2 * SIZE[0] - x)) / 120;
                let hash = usize_u32(column * 512 + row).wrapping_mul(0x9e37_79b9);
                [60, 200][usize::from(hash >> 31 != 0)]
            };
            let sum: usize = level(0, 0) + level(0, 1) + level(1, 0) + level(1, 1);
            u8::try_from(sum / 4).unwrap()
        });
        let paper = drawn(|_, _| 255);
        // Lines that fill the image are thought of as print, however noisy.
        let lines = drawn(|x, _| [60, 200][x / 2 % 2]);
        for (name, mut pixels, noisy) in [
            ("bars", bars, true),
            ("modules", modules, true),
            ("lines", lines, false),
            ("turned modules", turned, false),
            ("paper", paper, false),
        ] {
            assert!(steps_of(&pixels) < LEAST[1], "{name}");
            add_noise(&mut pixels, 12);
            assert_eq!(steps_of(&pixels) >= LEAST[0], noisy, "{name}");
        }
        // The deviation of evenly spread noise of up to 12 levels is 7.2.
        let mut plain = vec![128; SIZE[0] * SIZE[1]];
        add_noise(&mut plain, 12);
        assert!((24..36).contains(&steps_of(&plain)), "{}", steps_of(&plain));
        assert_eq!(steps(Gray::new(&plain, 255, 255)), 0);
    }

    #[test]
    fn noise_goes_and_edges_stay() {
        let mut pixels: Vec<u8> = (0..SIZE[0] * SIZE[1])
            .map(|i| [60, 200][i % SIZE[0] / 9 % 2])
            .collect();
        let clean = pixels.clone();
        add_noise(&mut pixels, 12);
        let far = |pixels: &[u8]| {
            let off = pixels.iter().zip(&clean).map(|(a, b)| a.abs_diff(*b));
            off.filter(|&off| off > 8).count()
        };
        let mut buffer = Vec::new();
        let less = without_noise(Gray::new(&pixels, SIZE[0], SIZE[1]), false, &mut buffer);
        assert!(far(&pixels) > pixels.len() / 4);
        assert!(far(less.data) < pixels.len() / 50, "{}", far(less.data));
    }

    #[test]
    fn a_large_symbol_reads_through_noise() {
        let mut pixels = vec![160; SIZE[0] * SIZE[1]];
        draw_tapirscan(&mut pixels, SIZE[0], [100, 20], 22, [90, 160]);
        add_noise(&mut pixels, 40);
        let result = crate::scan(Image::gray(&pixels, SIZE[0], SIZE[1])).unwrap();
        let [read] = &result.barcodes[..] else {
            panic!("{} reads", result.barcodes.len());
        };
        assert_eq!((read.format, &*read.text), (Format::QrCode, "TAPIRSCAN"));
    }
}
