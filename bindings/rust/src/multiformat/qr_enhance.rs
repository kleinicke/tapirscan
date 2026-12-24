//! Bounded contrast restoration before independent QR recovery.
/// Separable binomial smoothing, then a bounded unsharp mask. Border samples
/// replicate the nearest source pixel; all arithmetic is integer-exact.
///
/// # Panics
///
/// Panics if `gray` is shorter than `width * height`.
pub fn sharpen(gray: &[u8], width: usize, height: usize) -> Vec<u8> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let gray = &gray[..width * height];
    let mut padded = vec![0; width + 4];
    // The rows smoothed along x that the current one needs, row `y` at `y % 5`.
    let mut smoothed = [const { Vec::new() }; 5];
    let mut smooth = |smoothed: &mut [Vec<u16>; 5], y: usize| {
        let row = &gray[y * width..][..width];
        padded[..2].fill(row[0]);
        padded[2..width + 2].copy_from_slice(row);
        padded[width + 2..].fill(row[width - 1]);
        let columns = [0, 1, 2, 3, 4].map(|at| &padded[at..][..width]);
        smoothed[y % 5].clear();
        smoothed[y % 5].extend(weighted(columns));
    };
    smooth(&mut smoothed, 0);
    if height > 1 {
        smooth(&mut smoothed, 1);
    }
    let mut output = vec![0; width * height];
    let rows = output.chunks_exact_mut(width).zip(gray.chunks_exact(width));
    for (y, (output, row)) in rows.enumerate() {
        if y + 2 < height {
            smooth(&mut smoothed, y + 2);
        }
        let near = [y.saturating_sub(2), y.saturating_sub(1), y, y + 1, y + 2]
            .map(|y| &smoothed[y.min(height - 1) % 5][..width]);
        for ((output, &center), sum) in output.iter_mut().zip(row).zip(weighted(near)) {
            let blur = (sum + 128) >> 8;
            let sharp = 3 * i16::from(center) - 2 * blur.cast_signed();
            *output = sharp.clamp(0, 255).to_le_bytes()[0];
        }
    }
    output
}

/// The sums of five rows with the weights 1, 4, 6, 4 and 1. They add up to 16, so the sums of
/// such sums of bytes fit 16 bits, too.
fn weighted<T: Copy + Into<u16>>(rows: [&[T]; 5]) -> impl Iterator<Item = u16> {
    let [first, second, third, fourth, fifth] = rows;
    let levels = first.iter().zip(second).zip(third).zip(fourth).zip(fifth);
    levels.map(|((((&first, &second), &third), &fourth), &fifth)| {
        let [first, second, third, fourth, fifth] =
            [first, second, third, fourth, fifth].map(Into::into);
        first + fifth + 4 * (second + fourth) + 6 * third
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each pixel by itself.
    fn plain(gray: &[u8], width: usize, height: usize) -> Vec<u8> {
        const WEIGHTS: [i32; 5] = [1, 4, 6, 4, 1];
        let near = |at: usize, by: usize, size: usize| (at + by).saturating_sub(2).min(size - 1);
        let pixel = |i: usize| {
            let (x, y) = (i % width, i / width);
            let mut sum = 128;
            for (down, vertical) in WEIGHTS.iter().enumerate() {
                for (right, horizontal) in WEIGHTS.iter().enumerate() {
                    let level = gray[near(y, down, height) * width + near(x, right, width)];
                    sum += vertical * horizontal * i32::from(level);
                }
            }
            let sharp = 3 * i32::from(gray[i]) - 2 * (sum / 256);
            u8::try_from(sharp.clamp(0, 255)).unwrap()
        };
        (0..width * height).map(pixel).collect()
    }

    #[test]
    fn sharpened_images_have_the_exact_levels() {
        let mut seed = 91_u32;
        for (width, height) in [(1, 1), (1, 7), (7, 1), (2, 3), (5, 5), (3, 4), (61, 47)] {
            for (low, high) in [(0, 255), (0, 0), (255, 255), (90, 120)] {
                let noise = |_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let [.., level] = seed.to_le_bytes();
                    low + u8::try_from(u16::from(level) * u16::from(high - low) / 255).unwrap()
                };
                let gray: Vec<u8> = (0..width * height).map(noise).collect();
                assert_eq!(
                    sharpen(&gray, width, height),
                    plain(&gray, width, height),
                    "{width} x {height}, {low} to {high}"
                );
            }
        }
        assert_eq!(sharpen(&[], 0, 3), [0_u8; 0]);
    }
}
