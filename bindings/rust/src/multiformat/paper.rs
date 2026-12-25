//! The light that falls on the paper of a row of bars.

use crate::multiformat::numeric::usize_f32;

/// The least lightness that counts as paper.
pub(crate) const DARKEST: f32 = 8.;
/// How much lighter the paper has to be in one place than in another to be lit unevenly.
pub(crate) const UNEVEN: f32 = 1.25;

/// How much lighter each place of a row has to become for its paper to be equally light all along.
/// The light is taken from blocks of `block` pixels of the row, with `places` places each. `None`
/// for a short row and for one lit evenly.
///
/// The paper is as light as the darkest among the lightest pixels of all stretches of eight blocks
/// around a place, which have to be longer than a bar.
pub(crate) fn gains<T>(row: &[T], block: usize, places: usize) -> Option<Vec<f32>>
where
    T: Copy + Default + PartialOrd + Into<f32>,
{
    /// The lightness that the paper gets.
    const LIGHT: f32 = 200.;
    const STRETCH: [usize; 3] = [1, 2, 4];
    let lightest = |block: &[T]| {
        let lighter = |a, &b| if a > b { a } else { b };
        block.iter().fold(T::default(), lighter).into()
    };
    let mut level: Vec<f32> = row.chunks(block).map(lightest).collect();
    if level.len() < 16 {
        return None;
    }
    // Stretches of doubled length, by the block where they start.
    for step in STRETCH {
        for i in 0..level.len() - step {
            level[i] = level[i].max(level[i + step]);
        }
        level.truncate(level.len() - step);
    }
    let low = level.iter().copied().fold(f32::INFINITY, f32::min);
    if level.iter().all(|&light| light <= UNEVEN * low) {
        return None;
    }
    // Those that hold a block start up to their length before it.
    let last = level.len() - 1;
    let gain = |i: usize| {
        let around = &level[i.saturating_sub(7).min(last)..=i.min(last)];
        LIGHT
            / around
                .iter()
                .copied()
                .fold(f32::INFINITY, f32::min)
                .max(DARKEST)
    };
    // From the middle of each block to that of the next one.
    let mut before = gain(0);
    let mut gains = vec![before; places / 2];
    for i in 1..=level.len() + 7 {
        let step = (gain(i) - before) / usize_f32(places);
        gains.extend((0..places).map(|at| before + step * (usize_f32(at) + 0.5)));
        before = gain(i);
    }
    Some(gains)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_gets_equally_light_around_bars() {
        // Bars of eight pixels every sixteen, and light that halves in the middle.
        let row = |light: [f32; 2]| -> Vec<f32> {
            let pixel =
                |x: usize| light[x / 160] * if (x / 8).is_multiple_of(2) { 0.1 } else { 1. };
            (0..320).map(pixel).collect()
        };
        assert!(gains(&row([200., 170.]), 8, 8).is_none());
        let found = gains(&row([200., 100.]), 8, 8).expect("uneven light");
        assert!(found.len() >= 320);
        assert!(found[..100].iter().all(|gain| (gain - 1.).abs() < 1e-3));
        assert!(found[164..].iter().all(|gain| (gain - 2.).abs() < 1e-3));
        assert!(gains(&row([200., 100.])[80..200], 8, 8).is_none());
    }
}
