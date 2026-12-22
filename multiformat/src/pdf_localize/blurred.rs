//! Start guards whose one-module bars blur into a gray band.
use crate::blur::{dot, phi};
use crate::numeric::usize_f32;
use std::sync::OnceLock;

/// Fewest pixels of the guard's wide bar.
const LEAST_BAR: usize = 8;
/// Least difference of the gray levels of the wide bar and of the paper before it.
const LEAST_CONTRAST: f32 = 40.;

/// Largest share of a line's contrast that a clear guard leaves unexplained, and a guard
/// in noise or beside other clear ones. Clear guards make the image be searched at their
/// angle: twice the share costs a third more on photos without a symbol.
pub(super) const CLEAR: f32 = 0.05;
pub(crate) const NOISY: f32 = 0.3;
/// Darkness of the modules of the start guard and, on average, of a codeword.
const START_CODEWORD: [f32; 34] = [
    1., 1., 1., 1., 1., 1., 1., 1., 0., 1., 0., 1., 0., 1., 0., 0., 0., 1., 0.57, 0.49, 0.5, 0.51,
    0.51, 0.51, 0.5, 0.51, 0.51, 0.52, 0.51, 0.5, 0.51, 0.51, 0.39, 0.,
];
/// Places of a profile across the guard, two per module from two modules before it to its
/// end or to the end of the first codeword.
pub(super) const GUARD_END: usize = 38;
pub(super) const CODEWORD_END: usize = 72;

/// The distance of a place from the guard's outer edge in modules.
fn place(i: usize) -> f32 {
    usize_f32(i) / 2. - 1.75
}

/// Moves `values` around their mean and gives their length.
fn center(values: &mut [f32]) -> f32 {
    let mean = values.iter().sum::<f32>() / usize_f32(values.len());
    for value in &mut *values {
        *value -= mean;
    }
    dot(values, values).sqrt()
}

/// The darkness of [`START_CODEWORD`] at the first `places`, around its mean and of length
/// one, if the guard's outer edge lies `shift` modules before its supposed place, the modules
/// are narrower by the factor `scale`, and every edge is blurred by `blur` modules.
fn profile(places: usize, [shift, scale, blur]: [f32; 3]) -> [f32; CODEWORD_END] {
    let mut profile = [0.; CODEWORD_END];
    for (i, value) in profile[..places].iter_mut().enumerate() {
        let left_of = |edge: usize| phi((place(i) * scale + shift - usize_f32(edge)) / blur);
        let modules = START_CODEWORD.iter().enumerate();
        *value = modules
            .map(|(m, darkness)| darkness * (left_of(m) - left_of(m + 1)))
            .sum();
    }
    let length = center(&mut profile[..places]);
    profile.map(|v| v / length)
}

/// Profiles under several blurs, for slightly wrong edges and module widths.
fn profiles(places: usize) -> Vec<[f32; CODEWORD_END]> {
    let mut profiles = Vec::new();
    for blur in [0.45, 0.6, 0.75, 0.9, 1.1] {
        for shift in [-0.5, -0.25, 0., 0.25, 0.5] {
            for scale in [0.97, 1., 1.03] {
                profiles.push(profile(places, [shift, scale, blur]));
            }
        }
    }
    profiles
}

/// How far a start guard's outer edge lies behind its supposed place and how wide its modules
/// are, both in supposed modules, and its blur in its own modules, from the gray `level`s at
/// places given by their distance from the supposed edge.
pub(crate) fn fit(level: impl Fn(f32) -> f32) -> [f32; 3] {
    let darkness: [f32; GUARD_END] = std::array::from_fn(|i| -level(place(i)));
    let steps = |n: i8, step: f32| (-n..=n).map(move |i| f32::from(i) * step);
    let tried = [
        steps(4, 0.125).collect(),
        steps(3, 0.01).map(|v| 1. + v).collect(),
        vec![0.3, 0.45, 0.6, 0.75, 0.9, 1.1],
    ];
    let mut guard = [0., 1., 0.3];
    // Each value in turn, the blur first.
    for part in [2, 0, 1, 2, 0, 1] {
        let explained = tried[part].iter().map(|&value| {
            let mut guard = guard;
            guard[part] = value;
            (
                dot(&profile(GUARD_END, guard)[..GUARD_END], &darkness),
                value,
            )
        });
        let best = explained.max_by(|a, b| a.0.total_cmp(&b.0));
        guard[part] = best.map_or(guard[part], |b| b.1);
    }
    let [shift, scale, blur] = guard;
    [-shift / scale, 1. / scale, blur]
}

/// The share of their contrast that a blurred start guard, with the codeword after it if
/// `PLACES` reaches so far, leaves unexplained in the gray `level`s at places given by their
/// distance from the guard's outer edge in modules.
pub(super) fn unexplained<const PLACES: usize>(level: impl Fn(f32) -> f32) -> f32 {
    static GUARD: OnceLock<Vec<[f32; CODEWORD_END]>> = OnceLock::new();
    static CODEWORD: OnceLock<Vec<[f32; CODEWORD_END]>> = OnceLock::new();
    let table = if PLACES == GUARD_END {
        &GUARD
    } else {
        &CODEWORD
    };
    let mut darkness: [f32; PLACES] = std::array::from_fn(|i| -level(place(i)));
    let contrast = center(&mut darkness);
    let explained = table
        .get_or_init(|| profiles(PLACES))
        .iter()
        .map(|profile| dot(&profile[..PLACES], &darkness))
        .fold(0., f32::max);
    1. - (explained / contrast.max(1.)).powi(2)
}

/// The outer edge and the module width of the start guard on a line of gray levels `at`,
/// whose wide bar is the dark run `s` of those that begin at `offsets`.
///
/// The six bars and spaces after the wide bar are half as dark as it, so the line falls
/// to three quarters of its darkness at the end of the eighth module and to a quarter at the
/// end of the fourteenth, whatever the blur. At most the share `unclear` of the line's
/// contrast may remain unexplained by the guard.
pub(crate) fn start(
    at: &impl Fn(usize) -> Option<u8>,
    offsets: &[usize],
    s: usize,
    unclear: f32,
) -> Option<(f32, f32)> {
    let bar = offsets[s]..offsets[s + 1];
    let quiet = bar.start - offsets[s.checked_sub(1)?];
    let wide = bar.len();
    if wide < LEAST_BAR || quiet * 8 < wide {
        return None;
    }
    let before = bar.start - quiet.min(wide / 3);
    let level = |i: usize| at(i).map(f32::from);
    // The run spans the wide bar, or all fourteen modules if the threshold is lighter than
    // the band. Most dark runs have no gray band in either place.
    let (paper, ink) = (level(before)?, level(bar.start + wide / 4)?);
    let gray =
        |i: usize| level(i).is_some_and(|v| (0.2..0.8).contains(&((paper - v) / (paper - ink))));
    if paper - ink < LEAST_CONTRAST / 2.
        || !(gray(bar.end + wide * 3 / 8) || gray(bar.start + wide * 11 / 14))
    {
        return None;
    }
    let light = (before..bar.start).filter_map(level).fold(0., f32::max);
    let dark = bar.clone().filter_map(level).fold(255., f32::min);
    let contrast = light - dark;
    if contrast < LEAST_CONTRAST {
        return None;
    }
    let darkness = |i: usize| Some((light - level(i)?) / contrast);
    // From the pixel `from` on, the first pixel on the other side of `share` and the
    // place between the pixels where the line crosses it.
    let cross = |from: usize, share: f32| {
        let mut last = darkness(from)?;
        let above = last >= share;
        for i in from + 1..from + 2 * wide {
            let next = darkness(i)?;
            if (next >= share) != above {
                return Some((i, usize_f32(i) - 0.5 + (last - share) / (last - next)));
            }
            last = next;
        }
        None
    };
    let (_, edge) = cross(before, 0.5)?;
    let (inside, _) = cross(before, 0.85)?;
    let (band, bar_end) = cross(inside, 0.75)?;
    let (_, band_end) = cross(band, 0.25)?;
    let module = (band_end - edge) / 14.;
    let light = |module_at: f32| {
        let i = crate::numeric::f32_usize((edge + module_at * module).max(0.));
        darkness(i).is_none_or(|v| v < 0.35)
    };
    let level = |along: f32| {
        let i = crate::numeric::f32_usize((edge + along * module).max(0.));
        f32::from(at(i).unwrap_or(u8::MAX))
    };
    (module >= 1.
        && ((bar_end - edge) / module - 8.).abs() < 1.
        && [-1.2, 15., 16.].into_iter().all(light)
        && unexplained::<GUARD_END>(level) <= unclear)
        .then_some((edge, module))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gray levels of bars and spaces `modules` wide, three pixels per module, blurred.
    fn row(modules: &[u8], blur: f32) -> Vec<u8> {
        let mut edges = vec![0.];
        for &width in modules {
            edges.push(edges[edges.len() - 1] + f32::from(width));
        }
        let end = crate::numeric::f32_usize(edges[edges.len() - 1] * 3.);
        let darkness = |x: usize| -> f32 {
            let left_of = |edge: f32| phi(((usize_f32(x) + 0.5) / 3. - edge) / blur);
            let (bars, _) = edges[1..].as_chunks();
            bars.iter()
                .map(|&[from, to]| left_of(from) - left_of(to))
                .sum()
        };
        (0..end)
            .map(|x| crate::numeric::f32_u8(230. - 200. * darkness(x)))
            .collect()
    }

    #[test]
    fn a_guard_is_found_by_its_gray_band_and_tells_its_blur() {
        let line = row(&[6, 8, 1, 1, 1, 1, 1, 1, 3, 2, 3, 2, 4], 0.9);
        let at = |i: usize| line.get(i).copied();
        // At a middle threshold the wide bar is the only dark run of the guard.
        let (edge, module) = start(&at, &[0, 18, 42], 1, CLEAR).expect("a start guard");
        assert!((edge - 18.).abs() < 1. && (module - 3.).abs() < 0.15);
        let level = |along: f32| f32::from(line[crate::numeric::f32_usize(18. + along * 3.)]);
        let [shift, scale, blur] = fit(level);
        assert!(shift.abs() < 0.2 && (scale - 1.).abs() < 0.02 && (blur - 0.9).abs() < 0.01);
    }

    #[test]
    fn a_wide_bar_beside_paper_or_clear_bars_is_no_guard() {
        for (modules, blur) in [
            ([6, 8, 9, 1, 2, 1, 2, 1, 3, 2, 3, 2, 4], 0.9),
            ([6, 8, 2, 2, 2, 2, 2, 2, 3, 2, 3, 2, 4], 0.4),
        ] {
            let line = row(&modules, blur);
            let at = |i: usize| line.get(i).copied();
            assert_eq!(start(&at, &[0, 18, 42], 1, NOISY), None);
        }
    }
}
