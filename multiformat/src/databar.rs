//! Independent GS1 `DataBar` Omnidirectional width/rank decoder.
//! Standard group/finder tables are referenced from Zint's BSD-licensed encoder;
//! composition enumeration and decoding here are project-owned.

use crate::databar_tables::{OMNI_FINDERS as FINDERS, OMNI_WEIGHTS as WEIGHTS};
use crate::linear::{Read, pattern_error};
use std::sync::OnceLock;
const GROUPS: [(usize, usize, usize, usize, usize); 9] = [
    (0, 1, 12, 4, 8),
    (161, 10, 10, 6, 6),
    (961, 34, 8, 8, 4),
    (2015, 70, 6, 10, 3),
    (2715, 126, 4, 12, 1),
    (0, 4, 5, 10, 2),
    (336, 20, 7, 8, 4),
    (1036, 48, 9, 6, 6),
    (1516, 81, 11, 4, 8),
];
#[derive(Clone)]
pub(crate) struct Pattern {
    pub key: u32,
    pub value: usize,
    pub widths: [u8; 8],
}
pub(crate) fn compositions(sum: usize, max: usize, one_required: bool) -> Vec<[u8; 4]> {
    let mut out = Vec::new();
    for a in 1..=max {
        for b in 1..=max {
            for c in 1..=max {
                if a + b + c >= sum {
                    continue;
                }
                let d = sum - a - b - c;
                if d <= max && (!one_required || [a, b, c, d].contains(&1)) {
                    out.push([
                        (a).to_le_bytes()[0],
                        (b).to_le_bytes()[0],
                        (c).to_le_bytes()[0],
                        (d).to_le_bytes()[0],
                    ]);
                }
            }
        }
    }
    out
}
pub(crate) fn key(widths: [u8; 8]) -> u32 {
    widths.iter().fold(0, |v, &n| (v << 4) | u32::from(n))
}
/// The characters outside of the finders and those inside of them.
pub(crate) fn tables() -> &'static [Vec<Pattern>; 2] {
    static TABLES: OnceLock<[Vec<Pattern>; 2]> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut out = [Vec::new(), Vec::new()];
        for (i, &(base, multiplier, odd_sum, even_sum, odd_max)) in GROUPS.iter().enumerate() {
            let inside = i >= 5;
            let odd = compositions(odd_sum, odd_max, inside);
            let even = compositions(even_sum, 9 - odd_max, !inside);
            for (a, o) in odd.iter().enumerate() {
                for (b, e) in even.iter().enumerate() {
                    let value = base
                        + if inside {
                            b * multiplier + a
                        } else {
                            a * multiplier + b
                        };
                    let end = if i == 4 {
                        2841
                    } else if i == 8 {
                        1597
                    } else {
                        GROUPS[i + 1].0
                    };
                    if (inside && a >= multiplier) || (!inside && b >= multiplier) || value >= end {
                        continue;
                    }
                    let widths =
                        std::array::from_fn(|j| if j % 2 == 0 { o[j / 2] } else { e[j / 2] });
                    out[usize::from(inside)].push(Pattern {
                        key: key(widths),
                        value,
                        widths,
                    });
                }
            }
        }
        for table in &mut out {
            table.sort_by_key(|p| p.key);
        }
        out
    })
}
pub(crate) fn lookup_character(
    r: &[f32],
    units: usize,
    table: &[Pattern],
) -> Option<(usize, [u8; 8], f32)> {
    if r.len() < 8 {
        return None;
    }
    let module = r[..8].iter().sum::<f32>() / crate::numeric::usize_f32(units);
    if module < crate::linear::MIN_MODULE {
        return None;
    }
    let mut widths: [u8; 8] =
        std::array::from_fn(|i| crate::numeric::f32_u8((r[i] / module).round().clamp(1., 8.)));
    let sum = widths.iter().map(|&v| v as usize).sum::<usize>();
    if sum.abs_diff(units) > 2 {
        return None;
    }
    while widths.iter().map(|&v| v as usize).sum::<usize>() != units {
        let add = widths.iter().map(|&v| v as usize).sum::<usize>() < units;
        let i = (0..8)
            .filter(|&i| if add { widths[i] < 8 } else { widths[i] > 1 })
            .max_by(|&a, &b| {
                let e = |i: usize| {
                    if add {
                        r[i] / module - f32::from(widths[i])
                    } else {
                        f32::from(widths[i]) - r[i] / module
                    }
                };
                e(a).total_cmp(&e(b))
            })?;
        if add {
            widths[i] += 1;
        } else {
            widths[i] -= 1;
        }
    }
    let index = table.binary_search_by_key(&key(widths), |p| p.key).ok()?;
    let p = &table[index];
    let error = pattern_error(r, &p.widths);
    (error < 0.22).then_some((p.value, p.widths, error))
}
fn character(r: &[f32], inside: bool) -> Option<(usize, [u8; 8], f32)> {
    lookup_character(
        r,
        if inside { 15 } else { 16 },
        &tables()[usize::from(inside)],
    )
}
/// Accepted module width of a half's two characters relative to its finder's.
/// A wider `DataBar` Expanded character (17 modules) read as one of 16 or 15
/// modules gives about 1.1, while a perspective gradient cancels out because
/// the characters lie on opposite sides of the finder.
const HALF_PITCH: std::ops::Range<f32> = 0.9..1.08;
/// Largest difference between the logarithms of the module gradients of two
/// stacked halves, which lie in one perspective, when one of them was seen on
/// no more than [`WEAK_SUPPORT`] rows.
const HALF_SLOPE_DIFFERENCE: f32 = 0.1;
const WEAK_SUPPORT: usize = 2;
/// The module widths of a half's outer and inner character relative to its
/// five-element finder, or `None` when the characters are not at its pitch.
fn pitches(outer: &[f32], inner: &[f32], finder: &[f32]) -> Option<(f32, f32)> {
    let sum = |r: &[f32]| r.iter().sum::<f32>();
    let module = sum(&finder[..5]) / 15.;
    let (outer, inner) = (sum(&outer[..8]), sum(&inner[..8]));
    HALF_PITCH
        .contains(&((outer + inner) / (31. * module)))
        .then(|| (outer / (16. * module), inner / (15. * module)))
}
/// Shared-scale evaluation for the `DataBar` families' fifteen-module finders.
/// Every supplied pattern has five widths and a pair of unit widths at an end.
/// The error accumulation order matches `pattern_error`, including reverse scans.
pub(crate) fn match_finder(r: &[f32], patterns: &[[u8; 5]], reverse: bool) -> Option<(usize, f32)> {
    if r.len() < 5 {
        return None;
    }
    let sum = r[..5].iter().sum::<f32>();
    let module = sum / 15.;
    if module < crate::linear::MIN_MODULE {
        return None;
    }
    let unit = |i: usize| (r[i] - module).abs() <= module;
    let left_unit = unit(0) && unit(1);
    let right_unit = unit(3) && unit(4);
    if !(left_unit || right_unit) {
        return None;
    }
    let mut best = (0, 10_f32);
    for (i, p) in patterns.iter().enumerate() {
        let first = if reverse { [p[4], p[3]] } else { [p[0], p[1]] };
        let last = if reverse { [p[1], p[0]] } else { [p[3], p[4]] };
        // A candidate whose required unit pair is on a side that failed the
        // existing necessary gate cannot satisfy all five d <= module tests.
        // Patterns without a unit pair retain the generic path's behavior.
        if (first == [1, 1] && !left_unit) || (last == [1, 1] && !right_unit) {
            continue;
        }
        let mut e = 0.;
        let mut valid = true;
        for j in 0..5 {
            let d = (r[j] - f32::from(p[if reverse { 4 - j } else { j }]) * module).abs();
            if d > module {
                valid = false;
                break;
            }
            e += d;
        }
        if valid {
            e /= sum;
        } else {
            e = 10.;
        }
        if e < best.1 {
            best = (i, e);
        }
    }
    (best.1 < 10.).then_some(best)
}

#[cfg(test)]
mod finder_gate_tests {
    use super::*;

    fn reference(r: &[f32], patterns: &[[u8; 5]], reverse: bool) -> Option<(usize, f32)> {
        if r.len() < 5 {
            return None;
        }
        let sum = r[..5].iter().sum::<f32>();
        let module = sum / 15.;
        if module < crate::linear::MIN_MODULE {
            return None;
        }
        let unit = |i: usize| (r[i] - module).abs() <= module;
        if !(unit(0) && unit(1) || unit(3) && unit(4)) {
            return None;
        }
        let mut best = (0, 10_f32);
        for (i, p) in patterns.iter().enumerate() {
            let mut e = 0.;
            let mut valid = true;
            for j in 0..5 {
                let d = (r[j] - f32::from(p[if reverse { 4 - j } else { j }]) * module).abs();
                if d > module {
                    valid = false;
                    break;
                }
                e += d;
            }
            if valid {
                e /= sum;
            } else {
                e = 10.;
            }
            if e < best.1 {
                best = (i, e);
            }
        }
        (best.1 < 10.).then_some(best)
    }

    #[test]
    fn gate_rejects_only_impossible_unit_sides() {
        let patterns = [[3, 8, 2, 1, 1], [1, 3, 9, 1, 1]];
        let right = [6., 16., 4., 2., 2.];
        assert!(match_finder(&right, &patterns, false).is_some());
        let left = [2., 2., 4., 16., 6.];
        assert!(match_finder(&left, &patterns, true).is_some());
        let neither = [6., 16., 4., 6., 16.];
        assert!(match_finder(&neither, &patterns, false).is_none());
    }

    #[test]
    fn gate_matches_original_on_databar_expanded_and_generic_patterns() {
        let expanded: [[u8; 5]; 12] = [
            [1, 8, 4, 1, 1],
            [1, 1, 4, 8, 1],
            [3, 6, 4, 1, 1],
            [1, 1, 4, 6, 3],
            [3, 4, 6, 1, 1],
            [1, 1, 6, 4, 3],
            [3, 2, 8, 1, 1],
            [1, 1, 8, 2, 3],
            [2, 6, 5, 1, 1],
            [1, 1, 5, 6, 2],
            [2, 2, 9, 1, 1],
            [1, 1, 9, 2, 2],
        ];
        let patterns: Vec<_> = FINDERS.into_iter().chain(expanded).collect();
        let generic = [[2, 3, 4, 5, 6], [4, 2, 3, 5, 6]];
        let mut seed = 193_u32;
        for _ in 0..10000 {
            let row: [f32; 5] = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                f32::from(u16::try_from(seed % 5000).unwrap()) / 100.
            });
            for reverse in [false, true] {
                for table in [patterns.as_slice(), generic.as_slice()] {
                    assert_eq!(
                        match_finder(&row, table, reverse),
                        reference(&row, table, reverse)
                    );
                }
            }
        }
        let perturbations = [-1.001_f32, -1., -0.999, -0.25, 0., 0.25, 0.999, 1., 1.001];
        for module in [0.65_f32, 0.7, 1., 3., 20.] {
            for delta in perturbations {
                let row = [
                    3. * module + delta * module,
                    8. * module - delta * module,
                    2. * module + delta * module * 0.5,
                    module + delta * module,
                    module - delta * module,
                ];
                for reverse in [false, true] {
                    assert_eq!(
                        match_finder(&row, &patterns, reverse),
                        reference(&row, &patterns, reverse)
                    );
                    assert_eq!(
                        match_finder(&row, &generic, reverse),
                        reference(&row, &generic, reverse)
                    );
                }
            }
        }
    }
}
/// GTIN check digit of 13 ASCII digits (weights 3 and 1 from the right).
pub(crate) fn gtin_check(digits: &str) -> usize {
    (10 - digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, d)| usize::from(d - b'0') * if i % 2 == 0 { 3 } else { 1 })
        .sum::<usize>()
        % 10)
        % 10
}
fn finder(r: &[f32], reverse: bool) -> Option<(usize, f32)> {
    let best = match_finder(r, &FINDERS, reverse)?;
    (best.1 < 0.15).then_some(best)
}
#[must_use]
pub fn decode(runs: &[f32], s: usize) -> Option<Read> {
    if s + 45 > runs.len() {
        return None;
    }
    // The guard and end runs are checked before the costlier finder matches.
    let module = runs[s + 9..s + 14].iter().sum::<f32>() / 15.;
    if (runs[s] - module).abs() > module
        || (runs[s + 43] - module).abs() > module
        || (runs[s + 44] - module).abs() > module
    {
        return None;
    }
    pitches(&runs[s + 1..], &runs[s + 14..], &runs[s + 9..])?;
    pitches(&runs[s + 35..], &runs[s + 22..], &runs[s + 30..])?;
    let (left_finder, le) = finder(&runs[s + 9..], false)?;
    let (right_finder, re) = finder(&runs[s + 30..], true)?;
    let mut inside_left = runs[s + 14..s + 22].to_vec();
    inside_left.reverse();
    let mut outside_right = runs[s + 35..s + 43].to_vec();
    outside_right.reverse();
    let outside_left = character(&runs[s + 1..], false)?;
    let b = character(&inside_left, true)?;
    let c = character(&outside_right, false)?;
    let d = character(&runs[s + 22..], true)?;
    let chars = [outside_left, b, c, d];
    let mut checksum = chars
        .iter()
        .enumerate()
        .map(|(i, c)| {
            c.1.iter()
                .enumerate()
                .map(|(j, &w)| w as usize * WEIGHTS[i][j])
                .sum::<usize>()
        })
        .sum::<usize>()
        % 79;
    if checksum >= 8 {
        checksum += 1;
    }
    if checksum >= 72 {
        checksum += 1;
    }
    if checksum != left_finder * 9 + right_finder {
        return None;
    }
    let value = (chars[0].0 as u64 * 1597 + chars[1].0 as u64) * 4_537_077
        + chars[2].0 as u64 * 1597
        + chars[3].0 as u64;
    if value >= 20_000_000_000_000 {
        return None;
    }
    let digits = format!("{:013}", value % 10_000_000_000_000);
    let check = gtin_check(&digits);
    Some(Read {
        decoded: true,
        addon: None,
        codabar_start_stop: None,
        format: "DataBar",
        text: format!("01{digits}{check}"),
        start: s,
        end: s + 45,
        error: (le + re + chars.iter().map(|c| c.2).sum::<f32>()) / 6.,
        gs1: true,
        reader_initialization: false,
        linked: value >= 10_000_000_000_000,
    })
}
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    /// The 23 runs of a left half at four pixels per module, with its outer and
    /// inner character stretched by the given factors.
    fn left_half(outer: f32, inner: f32) -> Vec<f32> {
        let tables = tables();
        let widths = |w: &[u8], scale: f32| -> Vec<f32> {
            w.iter().map(|&w| f32::from(w) * 4. * scale).collect()
        };
        let mut runs = vec![4.];
        runs.extend(widths(&tables[0][100].widths, outer));
        runs.extend(widths(&FINDERS[2], 1.));
        runs.extend(widths(&tables[1][100].widths, inner).into_iter().rev());
        runs.push(4.);
        runs
    }
    #[test]
    fn stacked_halves_require_characters_at_the_finder_pitch() {
        let accepted = |outer, inner| halves(&left_half(outer, inner), true).len();
        assert_eq!(accepted(1., 1.), 1);
        // Perspective narrows one side of the finder and widens the other.
        assert_eq!(accepted(0.88, 1.12), 1);
        // Two 17-module DataBar Expanded characters around a similar finder.
        assert_eq!(accepted(17. / 16., 17. / 15.), 0);
        assert_eq!(accepted(0.82, 0.82), 0);
    }
    /// The finders of a symbol of these patterns of the outer and inner characters.
    fn check(characters: [usize; 4]) -> usize {
        let tables = tables();
        let mut check = (0..4)
            .zip(WEIGHTS)
            .flat_map(|(i, weights)| tables[i % 2][characters[i]].widths.into_iter().zip(weights))
            .map(|(width, weight)| usize::from(width) * weight)
            .sum::<usize>()
            % 79;
        check += usize::from(check >= 8);
        check + usize::from(check >= 72)
    }
    /// The elements in modules of the left and the right half of a symbol, each between
    /// its guards and from a bar on.
    pub(crate) fn widths(characters: [usize; 4]) -> [Vec<u8>; 2] {
        let tables = tables();
        let check = check(characters);
        let [a, b, c, d] = [0, 1, 2, 3].map(|i| tables[i % 2][characters[i]].widths);
        let mut left = vec![1];
        left.extend(a);
        left.extend(FINDERS[check / 9]);
        left.extend(b.iter().rev());
        left.push(1);
        let mut right = vec![1, 1];
        right.extend(d);
        right.extend(FINDERS[check % 9].iter().rev());
        right.extend(c.iter().rev());
        right.extend([1, 1]);
        [left, right]
    }
    /// The runs of a single-row symbol at four pixels per module, with its outer
    /// and inner characters stretched by the given factors.
    fn row(outer: f32, inner: f32) -> Vec<f32> {
        let [left, right] = widths([100, 200, 300, 400]);
        let scales = [
            (1, 1.),
            (8, outer),
            (5, 1.),
            (16, inner),
            (5, 1.),
            (8, outer),
            (2, 1.),
        ];
        let scales = scales
            .into_iter()
            .flat_map(|(n, scale)| std::iter::repeat_n(scale, n));
        let elements = left[..22].iter().chain(&right[2..]);
        elements
            .zip(scales)
            .map(|(&width, scale)| f32::from(width) * 4. * scale)
            .collect()
    }
    #[test]
    fn rows_require_characters_at_the_finder_pitch() {
        assert!(decode(&row(1., 1.), 0).is_some());
        assert!(decode(&row(17. / 16., 17. / 15.), 0).is_none());
    }
    #[test]
    fn weakly_seen_stacked_halves_must_share_one_gradient() {
        let half = |side: usize, finder: usize, slope: f32| Half {
            side,
            value: 100,
            checksum: finder,
            finder,
            start: 0,
            end: 0,
            error: 0.,
            slope,
        };
        let reads = |rows, slope| {
            let group = |half, top| HalfGroup {
                half,
                lo: 0.,
                hi: 100.,
                first: [0., 100.],
                last: [0., 100.],
                top,
                bottom: top + 4.,
                angle: 0.,
                support: rows,
                line: 0,
                reverse: false,
            };
            // Finder indices 0 and 1 with a right checksum of 1 pass mod 79.
            let stacked = Stacked {
                groups: vec![group(half(0, 0, 1.), 0.), group(half(1, 1, slope), 10.)],
            };
            stacked.finish(1.).0.len()
        };
        assert_eq!(reads(WEAK_SUPPORT, 1.), 1);
        assert_eq!(reads(WEAK_SUPPORT, 1.2), 0);
        assert_eq!(reads(WEAK_SUPPORT + 1, 1.2), 1);
    }
    #[test]
    fn stacked_halves_far_apart_belong_to_two_symbols() {
        let reads = |gap: f32| {
            let half = |side: usize, top| HalfGroup {
                half: Half {
                    side,
                    value: 100,
                    checksum: side,
                    finder: side,
                    start: 0,
                    end: 0,
                    error: 0.,
                    slope: 1.,
                },
                lo: 0.,
                hi: 100.,
                first: [0., 100.],
                last: [0., 100.],
                top,
                bottom: top + 60.,
                angle: 0.,
                support: 9,
                line: 0,
                reverse: false,
            };
            let groups = vec![half(0, 0.), half(1, 60. + gap)];
            Stacked { groups }.finish(1.).0.len()
        };
        assert_eq!(reads(6.), 1);
        assert_eq!(reads(70.), 0);
    }
    #[test]
    fn stacked_halves_pair_mirrored_only_without_upright_pairs() {
        let group = |side: usize, top: f32, reverse| HalfGroup {
            half: Half {
                side,
                value: 100,
                checksum: side,
                finder: side,
                start: 0,
                end: 0,
                error: 0.,
                slope: 1.,
            },
            lo: 0.,
            hi: 100.,
            first: [0., 100.],
            last: [0., 100.],
            top,
            bottom: top + 4.,
            angle: 0.,
            support: 3,
            line: 0,
            reverse,
        };
        // The tops of the reads' outlines.
        let reads = |left: f32, rights: &[f32], reverse| {
            let mut groups = vec![group(0, left, reverse)];
            groups.extend(rights.iter().map(|&right| group(1, right, reverse)));
            Stacked { groups }
                .finish(1.)
                .0
                .iter()
                .map(|d| d.polygon[0][1])
                .collect::<Vec<_>>()
        };
        // Upright, upside down, and mirrored either way when alone.
        assert_eq!(reads(0., &[10.], false), [-0.5]);
        assert_eq!(reads(10., &[0.], true), [-0.5]);
        assert_eq!(reads(10., &[0.], false), [-0.5]);
        assert_eq!(reads(0., &[10.], true), [-0.5]);
        // A left half between the right half of its own symbol and that of the
        // symbol above pairs only with its own.
        assert_eq!(reads(10., &[0., 20.], false), [9.5]);
        assert_eq!(reads(10., &[0., 20.], true), [-0.5]);
        // Nor does a mirrored pair elsewhere read beside an upright one.
        let groups = vec![
            group(0, 0., false),
            group(1, 10., false),
            group(0, 1010., false),
            group(1, 1000., false),
        ];
        let tops = Stacked { groups }.finish(1.).0;
        assert_eq!(
            tops.iter().map(|d| d.polygon[0][1]).collect::<Vec<_>>(),
            [-0.5]
        );
    }
    #[test]
    fn slanted_halves_pair_and_outline_along_the_bars() {
        // Rows tilted by twenty-five degrees against the lines: each line meets
        // them further along the lower it lies.
        let slant = 25_f32.to_radians().tan();
        let group = |side: usize, top: f32| {
            let at = |y: f32| [y * slant, 100. + y * slant];
            HalfGroup {
                half: Half {
                    side,
                    value: 100,
                    checksum: side,
                    finder: side,
                    start: 0,
                    end: 0,
                    error: 0.,
                    slope: 1.,
                },
                lo: at(top)[0],
                hi: at(top + 40.)[1],
                first: at(top),
                last: at(top + 40.),
                top,
                bottom: top + 40.,
                angle: 0.,
                support: 9,
                line: 0,
                reverse: false,
            }
        };
        // Unshifted, the rows overlap along the lines by less than three quarters.
        let groups = vec![group(0, 0.), group(1, 85.)];
        assert!(groups[0].hi - groups[1].lo < 0.75 * (groups[0].hi - groups[0].lo));
        let reads = Stacked { groups }.finish(2.).0;
        assert_eq!(reads.len(), 1);
        let p = reads[0].polygon;
        for i in 0..4 {
            let [x, y] = [p[(i + 1) % 4][0] - p[i][0], p[(i + 1) % 4][1] - p[i][1]];
            // Each edge runs along the bars or across them, within the half
            // degree that the slant is shrunk toward upright.
            assert!(
                (x - y * slant).abs() < 1e-2 * x.hypot(y)
                    || (x * slant + y).abs() < 1e-2 * x.hypot(y)
            );
        }
    }
    #[test]
    fn standard_character_domains_are_complete_and_unique() {
        let tables = tables();
        assert_eq!(tables[0].len(), 2841);
        assert_eq!(tables[1].len(), 1597);
        for table in tables {
            let mut values: Vec<_> = table.iter().map(|p| p.value).collect();
            values.sort_unstable();
            assert_eq!(values, (0..table.len()).collect::<Vec<_>>());
        }
    }
}

struct Half {
    side: usize,
    finder: usize,
    value: u64,
    checksum: usize,
    start: usize,
    end: usize,
    error: f32,
    /// Module width of the character right of the finder over the one left of it.
    slope: f32,
}
fn halves(r: &[f32], first_black: bool) -> Vec<Half> {
    let mut out = Vec::new();
    for s in (usize::from(!first_black)..r.len().saturating_sub(22)).step_by(2) {
        for side in 0..2 {
            let end = s + if side == 0 { 23 } else { 25 };
            if end > r.len() {
                continue;
            }
            let at = s + if side == 0 { 9 } else { 10 };
            // The guard bars are checked before the costlier finder match.
            let module = r[at..at + 5].iter().sum::<f32>() / 15.;
            let guard = |v: f32| (v - module).abs() <= module * 0.65;
            if !guard(r[s]) || !guard(r[end - 1]) || (side == 1 && !guard(r[s + 1])) {
                continue;
            }
            let (outer, inner) = if side == 0 {
                (s + 1, s + 14)
            } else {
                (s + 15, s + 2)
            };
            let Some((outer, inner)) = pitches(&r[outer..], &r[inner..], &r[at..]) else {
                continue;
            };
            let Some((f, fe)) = finder(&r[at..], side == 1) else {
                continue;
            };
            let (outside, inside) = if side == 0 {
                (
                    character(&r[s + 1..], false),
                    character(&std::array::from_fn::<_, 8, _>(|i| r[s + 21 - i]), true),
                )
            } else {
                (
                    character(&std::array::from_fn::<_, 8, _>(|i| r[s + 22 - i]), false),
                    character(&r[s + 2..], true),
                )
            };
            let (Some(a), Some(b)) = (outside, inside) else {
                continue;
            };
            let checksum = [a.1, b.1]
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    p.iter()
                        .enumerate()
                        .map(|(j, &v)| v as usize * WEIGHTS[side * 2 + i][j])
                        .sum::<usize>()
                })
                .sum::<usize>();
            out.push(Half {
                side,
                finder: f,
                value: a.0 as u64 * 1597 + b.0 as u64,
                checksum,
                start: s,
                end,
                error: (fe + a.2 + b.2) / 3.,
                slope: if side == 0 {
                    inner / outer
                } else {
                    outer / inner
                },
            });
        }
    }
    out
}
struct HalfGroup {
    half: Half,
    lo: f32,
    hi: f32,
    /// Its ends along the first and the last line that read it.
    first: [f32; 2],
    last: [f32; 2],
    top: f32,
    bottom: f32,
    angle: f32,
    support: usize,
    line: usize,
    /// Read right to left: the symbol lies upside down along the scan angle.
    reverse: bool,
}
impl HalfGroup {
    fn slant(&self) -> f32 {
        slant(self.first, self.last, self.top, self.bottom)
    }
}
/// How far the ends of a piece read on several lines move along the lines per
/// pixel across: zero upright, the tangent of its tilt against the lines.
/// `first` and `last` are its ends on the lines at `top` and `bottom`.
pub(crate) fn slant(first: [f32; 2], last: [f32; 2], top: f32, bottom: f32) -> f32 {
    if bottom > top {
        (last[0] - first[0] + last[1] - first[1]) / 2. / (bottom - top)
    } else {
        0.
    }
}
/// A piece of a symbol read on several lines: its ends `first` and `last`
/// along the first and the last line, at `top` and `bottom` across them.
pub(crate) type Piece = ([f32; 2], [f32; 2], f32, f32);
/// The common [`slant`] of `pieces`.
pub(crate) fn pooled_slant(pieces: &[Piece]) -> f32 {
    let (shift, span) = pieces.iter().fold((0., 0.), |(shift, span), p| {
        (
            shift + (p.1[0] - p.0[0] + p.1[1] - p.0[1]) / 2.,
            span + p.3 - p.2,
        )
    });
    // The ends sit on whole pixels, so a shift of a pixel or two over a short
    // span, as on the low rows of truncated stacked symbols, is mostly noise:
    // shrink it toward upright.
    let noise = 4. * crate::numeric::usize_f32(pieces.len());
    if span > 0. {
        shift / span * (shift * shift / (shift * shift + noise))
    } else {
        0.
    }
}
/// The bounds of `piece` across the bars (`u`) and along them (`v`), for
/// bars at `slant` to the lines, as `[u0, u1, v0, v1]`.
pub(crate) fn bar_bounds(piece: &Piece, slant: f32) -> [f32; 4] {
    let norm = slant.hypot(1.);
    let &(first, last, top, bottom) = piece;
    [
        [first[0], top],
        [first[1], top],
        [last[0], bottom],
        [last[1], bottom],
    ]
    .iter()
    .fold(
        [
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ],
        |b, &[x, y]| {
            let u = (x - slant * y) / norm;
            let v = (slant * x + y) / norm;
            [b[0].min(u), b[1].max(u), b[2].min(v), b[3].max(v)]
        },
    )
}
/// The outline in line coordinates (along, across) of the smallest box along
/// the bars that holds every piece, padded by half a line `step` across.
/// Lines at a slant to the bars see an upright box tilted by the pieces'
/// common slant.
pub(crate) fn slanted_outline(pieces: &[Piece], step: f32) -> [[f32; 2]; 4] {
    let slant = pooled_slant(pieces);
    let norm = slant.hypot(1.);
    let bounds = pieces.iter().fold(
        [
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ],
        |b, piece| {
            let p = bar_bounds(piece, slant);
            [
                b[0].min(p[0]),
                b[1].max(p[1]),
                b[2].min(p[2]),
                b[3].max(p[3]),
            ]
        },
    );
    let [left, right, top, bottom] = [
        bounds[0],
        bounds[1],
        bounds[2] - step / 2.,
        bounds[3] + step / 2.,
    ];
    [[left, top], [right, top], [right, bottom], [left, bottom]]
        .map(|[u, v]| [(u + slant * v) / norm, (v - slant * u) / norm])
}
#[derive(Default)]
pub struct Stacked {
    groups: Vec<HalfGroup>,
}
#[derive(Clone, Copy)]
pub struct ScanLine<'a> {
    pub runs: &'a [f32],
    pub offsets: &'a [usize],
    pub first_black: bool,
    pub reverse: bool,
    pub length: usize,
    pub start: f32,
    pub cross: f32,
    pub angle: f32,
    pub line: usize,
    pub step: f32,
}
impl Stacked {
    pub fn observe(&mut self, line: ScanLine<'_>) {
        for h in halves(line.runs, line.first_black) {
            let (lo, hi) = if line.reverse {
                (
                    line.length - line.offsets[h.end],
                    line.length - line.offsets[h.start],
                )
            } else {
                (line.offsets[h.start], line.offsets[h.end])
            };
            let (lo, hi) = (
                crate::numeric::usize_f32(lo) + line.start,
                crate::numeric::usize_f32(hi) + line.start,
            );
            if let Some(g) = self.groups.iter_mut().find(|g| {
                g.half.side == h.side
                    && g.half.value == h.value
                    && g.half.finder == h.finder
                    && (g.angle - line.angle).abs() < 0.01
                    && g.reverse == line.reverse
                    && (g.lo - lo).abs() < (hi - lo) * 0.2
                    && (g.hi - hi).abs() < (hi - lo) * 0.2
                    && line.cross - g.bottom <= line.step * 3.
            }) {
                if g.line != line.line {
                    g.support += 1;
                    g.line = line.line;
                    g.bottom = line.cross;
                    g.lo = g.lo.min(lo);
                    g.hi = g.hi.max(hi);
                    g.last = [lo, hi];
                }
            } else if self.groups.len() < 4096 {
                self.groups.push(HalfGroup {
                    half: h,
                    lo,
                    hi,
                    first: [lo, hi],
                    last: [lo, hi],
                    top: line.cross,
                    bottom: line.cross,
                    angle: line.angle,
                    support: 1,
                    line: line.line,
                    reverse: line.reverse,
                });
            }
        }
    }
    /// Whether halves `a` (left) and `b` (right) form one symbol, and if so
    /// whether mirrored: its left half's row lies above the right half's, below
    /// when read in reverse (upside down), and the other way round mirrored.
    fn pairing(a: &HalfGroup, b: &HalfGroup, step: f32) -> Option<bool> {
        let width = (a.hi - a.lo).min(b.hi - b.lo);
        // Lines at a slant to the rows meet the lower row further along.
        let slant = if a.bottom - a.top >= b.bottom - b.top {
            a.slant()
        } else {
            b.slant()
        };
        let shift = (a.top + a.bottom - b.top - b.bottom) / 2. * slant;
        let overlap = a.hi.min(b.hi + shift) - a.lo.max(b.lo + shift);
        let gap = (a.top.max(b.top) - a.bottom.min(b.bottom)).max(0.);
        if (a.angle - b.angle).abs() > 0.01
            || a.reverse != b.reverse
            || overlap < width * 0.75
            || ((a.hi - a.lo) / (b.hi - b.lo) - 1.).abs() > 0.25
            || gap > width / 2. + 2. * step
            || a.top.max(b.top) < a.bottom.min(b.bottom) - step
            || (a.support.min(b.support) <= WEAK_SUPPORT
                && (a.half.slope / b.half.slope).ln().abs() > HALF_SLOPE_DIFFERENCE)
        {
            return None;
        }
        let mut check = (a.half.checksum + b.half.checksum) % 79;
        if check >= 8 {
            check += 1;
        }
        if check >= 72 {
            check += 1;
        }
        if check != a.half.finder * 9 + b.half.finder
            || a.half.value * 4_537_077 + b.half.value >= 20_000_000_000_000
        {
            return None;
        }
        let below = (b.top + b.bottom) - (a.top + a.bottom) > 0.;
        Some(below == a.reverse)
    }
    #[must_use]
    pub fn finish(self, step: f32) -> (Vec<crate::Detection>, bool) {
        let mut out: Vec<crate::Detection> = Vec::new();
        let limited = self.groups.len() >= 4096;
        let paired = |side: usize| {
            self.groups
                .iter()
                .filter(move |g| g.half.side == side && g.support >= 2)
        };
        // Mirrored pairs are taken only when no pair reads upright: a mirrored
        // image mirrors every symbol in it, while in a dense field of upright
        // symbols the left half of one can match the right half of the symbol
        // above it by checksum alone.
        let upright =
            paired(0).any(|a| paired(1).any(|b| Self::pairing(a, b, step) == Some(false)));
        for a in paired(0) {
            for b in paired(1) {
                match Self::pairing(a, b, step) {
                    None => continue,
                    Some(true) if upright => continue,
                    Some(_) => {}
                }
                let value = a.half.value * 4_537_077 + b.half.value;
                let digits = format!("{:013}", value % 10_000_000_000_000);
                let check = gtin_check(&digits);
                let text = format!("01{digits}{check}");
                let c = a.angle.cos();
                let s = a.angle.sin();
                let polygon = slanted_outline(
                    &[
                        (a.first, a.last, a.top, a.bottom),
                        (b.first, b.last, b.top, b.bottom),
                    ],
                    step,
                )
                .map(|[x, y]| [x * c - y * s, x * s + y * c]);
                let center = polygon
                    .iter()
                    .fold([0., 0.], |m, p| [m[0] + p[0] / 4., m[1] + p[1] / 4.]);
                if out.iter().any(|d| {
                    d.text == text
                        && center[0] >= d.polygon.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min)
                        && center[0]
                            <= d.polygon
                                .iter()
                                .map(|p| p[0])
                                .fold(f32::NEG_INFINITY, f32::max)
                        && center[1] >= d.polygon.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min)
                        && center[1]
                            <= d.polygon
                                .iter()
                                .map(|p| p[1])
                                .fold(f32::NEG_INFINITY, f32::max)
                }) {
                    continue;
                }
                out.push(crate::Detection {
                    assembled_rows: true,
                    bytes: None,
                    structured_append: None,
                    reader_initialization: false,
                    linked: value >= 10_000_000_000_000,
                    addon: None,
                    codabar_start_stop: None,
                    format: "DataBar".into(),
                    text,
                    polygon,
                    support: a.support + b.support,
                    error: f32::midpoint(a.half.error, b.half.error),
                    gs1: true,
                });
            }
        }
        (out, limited)
    }
}
