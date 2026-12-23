use crate::multiformat::{gray_sample::bilinear, qr_detect};
pub(super) fn score(gray: &[u8], w: usize, h: usize, t: &[f32; 8], mode: usize) -> f32 {
    let mut black = 0.;
    let mut white = 0.;
    for y in -4_i16..=4 {
        for x in -4_i16..=4 {
            let Some(value) = bilinear(gray, w, h, t, f32::from(x), f32::from(y)) else {
                return f32::INFINITY;
            };
            if x.abs().max(y.abs()) % 2 == 0 {
                black += value;
            } else {
                white += value;
            }
        }
    }
    let v = black / 49. - white / 32.;
    if matches!(mode, 2 | 3 | 5 | 7) { -v } else { v }
}
pub(super) fn refine(
    gray: &[u8],
    w: usize,
    h: usize,
    t: [f32; 8],
    module: f32,
    mode: usize,
    budget: &mut usize,
) -> Option<[f32; 8]> {
    let source = [[-4.5, -4.5], [4.5, -4.5], [4.5, 4.5], [-4.5, 4.5]];
    let mut q = source.map(|[x, y]| qr_detect::map(&t, x, y));
    let mut best = t;
    let mut error = score(gray, w, h, &best, mode);
    for scale in [0.3, 0.15, 0.075] {
        for _ in 0..2 {
            let mut changed = false;
            for corner in 0..4 {
                for axis in 0..2 {
                    for sign in [-1., 1.] {
                        if *budget < 81 {
                            return None;
                        }
                        *budget -= 81;
                        let mut trial = q;
                        trial[corner][axis] += module * scale * sign;
                        let Some(t) = qr_detect::homography(source, trial) else {
                            continue;
                        };
                        let value = score(gray, w, h, &t, mode);
                        if value + 0.001 < error {
                            error = value;
                            best = t;
                            q = trial;
                            changed = true;
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }
    Some(best)
}
