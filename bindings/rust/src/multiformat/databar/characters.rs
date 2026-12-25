//! What the readers of all `DataBar` symbols share: characters, finders, check sums and the
//! GTIN.

use crate::multiformat::linear::{MIN_MODULE, pattern_error};
use crate::multiformat::module_widths;
use std::array::from_fn;

/// All widths of `n` elements of `sum` modules, each at most `widest` and, if `narrow`, one of
/// them a single module: four bits an element, in order.
fn compositions(n: u8, sum: u8, widest: u8, narrow: bool) -> Vec<u32> {
    let mut all = vec![(0, sum)];
    for others in (0..n).rev() {
        let longer = all.into_iter().flat_map(|(widths, left): (u32, u8)| {
            (1..=widest).filter_map(move |width| {
                let left = left.checked_sub(width)?;
                let fits = (others..=others * widest).contains(&left);
                fits.then_some((widths << 4 | u32::from(width), left))
            })
        });
        all = longer.collect();
    }
    let has_narrow = |widths: u32| (0..n).any(|i| widths >> (4 * i) & 15 == 1);
    let all = all.into_iter().map(|(widths, _)| widths);
    all.filter(|&widths| !narrow || has_narrow(widths))
        .collect()
}

/// A data character as read: its value, the widths of its elements and how far off they are.
#[derive(Clone, Copy)]
pub(crate) struct Character<const N: usize> {
    pub value: usize,
    pub widths: [u8; N],
    pub error: f32,
}

/// The module sum and the widest of the odd elements of a group of characters, and how many
/// widths of the odd and of the even elements are in use.
pub(crate) type GroupSize = (u8, u8, [usize; 2]);

/// Characters whose odd elements are `sum` modules wide.
struct Group {
    sum: u8,
    /// The value of the first one.
    first: usize,
    /// The widths of the odd and of the even elements.
    parts: [Vec<u32>; 2],
}

/// All data characters of one kind. A value counts through the widths of the odd and of the
/// even elements, group by group.
pub(crate) struct Characters {
    pub(crate) units: u8,
    /// Which elements change with every value: 0 for the odd ones, 1 for the even ones.
    minor: usize,
    groups: Vec<Group>,
}

impl Characters {
    /// Characters of `elements` elements and `units` modules. The widest odd and the widest even
    /// element of a group add up to nine modules. The odd elements (`narrow` 0) or the even ones
    /// (1) include one of a single module.
    pub(crate) fn new(
        [elements, units]: [u8; 2],
        groups: &[GroupSize],
        narrow: usize,
        minor: usize,
    ) -> Self {
        let mut next = 0;
        let group = |&(sum, widest, counts): &GroupSize| {
            let n = elements / 2;
            let mut parts = [
                compositions(n, sum, widest, narrow == 0),
                compositions(n, units - sum, 9 - widest, narrow == 1),
            ];
            for (part, count) in parts.iter_mut().zip(counts) {
                part.truncate(count);
            }
            let first = next;
            next += counts[0] * counts[1];
            Group { sum, first, parts }
        };
        Self {
            groups: groups.iter().map(group).collect(),
            units,
            minor,
        }
    }

    /// The character in the runs `r`.
    pub(crate) fn read<const N: usize>(&self, r: &[f32]) -> Option<Character<N>> {
        let widths: [u8; N] = module_widths(r, self.units, 8)?;
        let [odd, even] = [0, 1].map(|from| widths.iter().skip(from).step_by(2));
        let sum = odd.clone().sum::<u8>();
        let group = self.groups.iter().find(|group| group.sum == sum)?;
        let mut places = [0; 2];
        for ((place, part), widths) in places.iter_mut().zip(&group.parts).zip([odd, even]) {
            let widths = widths.fold(0, |all, &width| all << 4 | u32::from(width));
            *place = part.binary_search(&widths).ok()?;
        }
        let minor = self.minor;
        let value = group.first + places[1 - minor] * group.parts[minor].len() + places[minor];
        let error = pattern_error(r, &widths);
        (error < 0.22).then_some(Character {
            value,
            widths,
            error,
        })
    }

    /// The widths of all characters of `N` elements in the order of their values.
    pub(crate) fn all<const N: usize>(&self) -> impl Iterator<Item = [u8; N]> {
        let minor = self.minor;
        let widths = move |major: u32, small: u32| {
            from_fn(|i| {
                let part = if i % 2 == minor { small } else { major };
                (part >> (4 * (N / 2 - 1 - i / 2)) & 15).to_le_bytes()[0]
            })
        };
        self.groups.iter().flat_map(move |group| {
            let [major, minor] = [&group.parts[1 - minor], &group.parts[minor]];
            let row = move |&major: &u32| minor.iter().map(move |&minor| widths(major, minor));
            major.iter().flat_map(row)
        })
    }
}

/// Which of the finders `patterns` the first five of the runs `r` are, right to left if
/// `reverse`, and the share of their width that is off. No run may be off by more than its
/// module, a fifteenth of the finder.
pub(crate) fn match_finder(r: &[f32], patterns: &[[u8; 5]], reverse: bool) -> Option<(usize, f32)> {
    let r: &[f32; 5] = r.first_chunk()?;
    let sum = r.iter().sum::<f32>();
    let module = sum / 15.;
    if module < MIN_MODULE {
        return None;
    }
    // Every pattern has two single modules at one of its ends.
    let single = |i: usize| (r[i] - module).abs() <= module;
    let mut singles = [single(0) && single(1), single(3) && single(4)];
    if singles == [false; 2] {
        return None;
    }
    if reverse {
        singles.reverse();
    }
    let mut best: Option<(usize, f32)> = None;
    for (i, pattern) in patterns.iter().enumerate() {
        if !singles[usize::from(pattern[..2] != [1, 1])] {
            continue;
        }
        let error = r.iter().enumerate().try_fold(0., |error, (j, run)| {
            let width = pattern[if reverse { 4 - j } else { j }];
            let off = (run - f32::from(width) * module).abs();
            (off <= module).then_some(error + off)
        });
        if let Some(error) = error
            && best.is_none_or(|best| error < best.1)
        {
            best = Some((i, error));
        }
    }
    best.map(|(i, error)| (i, error / sum))
}

/// The powers of three by which the widths of elements count in a check sum.
pub(crate) const fn weights<const N: usize>(modulus: usize) -> [usize; N] {
    let mut weights = [1; N];
    let mut i = 1;
    while i < N {
        weights[i] = weights[i - 1] * 3 % modulus;
        i += 1;
    }
    weights
}
pub(crate) fn check_sum(widths: &[u8], weights: &[usize]) -> usize {
    let products = widths.iter().zip(weights).map(|(&w, k)| usize::from(w) * k);
    products.sum()
}

/// GTIN check digit of 13 ASCII digits (weights 3 and 1 from the right).
pub(crate) fn gtin_check(digits: &str) -> usize {
    let digits = digits.bytes().rev().enumerate();
    let sum: usize = digits
        .map(|(i, d)| usize::from(d - b'0') * if i % 2 == 0 { 3 } else { 1 })
        .sum();
    (10 - sum % 10) % 10
}
/// The element string of the GTIN with the number `value` before its check digit.
pub(crate) fn gtin(value: u64) -> String {
    let digits = format!("{value:013}");
    format!("01{digits}{}", gtin_check(&digits))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finders_have_their_single_modules_at_one_end() {
        let patterns = [[3, 8, 2, 1, 1], [1, 3, 9, 1, 1]];
        let read =
            |runs: [f32; 5], reverse| match_finder(&runs, &patterns, reverse).map(|(i, _)| i);
        assert_eq!(read([6., 16., 4., 2., 2.], false), Some(0));
        assert_eq!(read([2., 2., 4., 16., 6.], true), Some(0));
        assert_eq!(read([6., 16., 4., 6., 16.], false), None);
    }

    #[test]
    fn characters_read_as_their_values() {
        let groups = [(5, 2, [4, 84]), (7, 4, [20, 35]), (9, 6, [48, 10])];
        let characters = Characters::new([8, 15], &groups, 0, 0);
        assert_eq!(characters.all::<8>().count(), 1516);
        for (value, widths) in characters.all::<8>().enumerate() {
            let read = characters.read::<8>(&widths.map(|w| f32::from(w) * 2.));
            assert_eq!(
                read.map(|read| (read.value, read.widths)),
                Some((value, widths))
            );
        }
    }
}
