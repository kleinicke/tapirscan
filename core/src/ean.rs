//! EAN-13 structure from GS1 General Specifications 5.2.1 (reference in README), and its decoder
//! for run widths.
#![forbid(unsafe_code)]
const L: [&[u8; 7]; 10] = [
    b"0001101", b"0011001", b"0010011", b"0111101", b"0100011", b"0110001", b"0101111", b"0111011",
    b"0110111", b"0001011",
];
const PARITY: [&[u8; 6]; 10] = [
    b"LLLLLL", b"LLGLGG", b"LLGGLG", b"LLGGGL", b"LGLLGG", b"LGGLLG", b"LGGGLL", b"LGLGLG",
    b"LGLGGL", b"LGGLGL",
];
const fn bit(d: usize, side: u8, i: usize) -> f32 {
    let b = if side == b'G' {
        L[d][6 - i] - b'0'
    } else {
        L[d][i] - b'0'
    };
    if side == b'L' {
        b as f32
    } else {
        (1 - b) as f32
    }
}
#[expect(
    clippy::float_cmp,
    reason = "Encoded samples are binary and equal decoder costs are exact ambiguity ties; epsilon matching would change accepted identities."
)]
const fn digit_runs(d: usize, side: u8) -> [u8; 4] {
    let mut runs = [0; 4];
    let mut at = 0;
    let mut previous = bit(d, side, 0);
    let mut i = 0;
    while i < 7 {
        let b = bit(d, side, i);
        if b != previous {
            at += 1;
            previous = b;
        }
        runs[at] += 1;
        i += 1;
    }
    runs
}
fn checksum(d: &[u8; 13]) -> bool {
    d.iter()
        .enumerate()
        .map(|(i, v)| *v as usize * if i % 2 == 0 { 1 } else { 3 })
        .sum::<usize>()
        % 10
        == 0
}
/// The modules of the symbol, 1 for a dark one.
#[cfg(test)]
pub(crate) fn encode(d: &[u8; 13]) -> [f32; 95] {
    let mut p = [0.; 95];
    for i in [0, 2, 46, 48, 92, 94] {
        p[i] = 1.;
    }
    for j in 0..12 {
        let start = if j < 6 { 3 + j * 7 } else { 50 + (j - 6) * 7 };
        let side = if j < 6 {
            PARITY[d[0] as usize][j]
        } else {
            b'R'
        };
        for i in 0..7 {
            p[start + i] = bit(d[j + 1] as usize, side, i);
        }
    }
    p
}
#[derive(Clone, Copy)]
struct Digit {
    value: u8,
    cost: f32,
    gap: f32,
}

const fn pattern_table(side: u8) -> [[u8; 4]; 10] {
    let mut table = [[0; 4]; 10];
    let mut d = 0;
    while d < 10 {
        table[d] = digit_runs(d, side);
        d += 1;
    }
    table
}
const PATTERNS: [[[u8; 4]; 10]; 3] = [
    pattern_table(b'L'),
    pattern_table(b'G'),
    pattern_table(b'R'),
];
fn digit_errors(widths: &[f32]) -> [[f32; 4]; 4] {
    let sum = widths.iter().sum::<f32>();
    let normalized: [f32; 4] = std::array::from_fn(|i| 7. * widths[i] / sum);
    std::array::from_fn(|i| {
        std::array::from_fn(|w| (normalized[i] - crate::numeric::usize_f32(w + 1)).powi(2))
    })
}
fn digit(widths: &[f32], side: u8) -> Digit {
    digit_from_errors(&digit_errors(widths), side)
}

fn digit_from_errors(errors: &[[f32; 4]; 4], side: u8) -> Digit {
    let mut best = (f32::INFINITY, 0);
    let mut second = f32::INFINITY;
    let patterns = &PATTERNS[match side {
        b'L' => 0,
        b'G' => 1,
        _ => 2,
    }];
    for (d, patterns_entry) in patterns.iter().enumerate().take(10) {
        let pattern = *patterns_entry;
        let cost = (errors[0][pattern[0] as usize - 1]
            + errors[1][pattern[1] as usize - 1]
            + errors[2][pattern[2] as usize - 1]
            + errors[3][pattern[3] as usize - 1])
            / 4.;
        if cost < best.0 {
            second = best.0;
            best = (cost, (d).to_le_bytes()[0]);
        } else {
            second = second.min(cost);
        }
    }
    Digit {
        value: best.1,
        cost: best.0,
        gap: second - best.0,
    }
}

fn digit_pair(widths: &[f32]) -> [Digit; 2] {
    let errors = digit_errors(widths);
    [
        digit_from_errors(&errors, b'L'),
        digit_from_errors(&errors, b'G'),
    ]
}

/// Read the 59 alternating widths from the first bar to the last one, whose quiet zones the
/// caller has checked. The best fit of all digits decides the parity before the checksum is
/// looked at, which can only reject it.
#[expect(
    clippy::float_cmp,
    reason = "Encoded samples are binary and equal decoder costs are exact ambiguity ties; epsilon matching would change accepted identities."
)]
#[must_use]
pub fn decode(widths: &[f32]) -> Option<[u8; 13]> {
    /// Share of the cost of the best digit in odd parity (L) below which one in even parity (G)
    /// fits clearly better: noise alone often makes a digit look slightly more like G, and the
    /// patterns of 5 and of 9 in G are close enough to L to pass the limits below.
    const EVEN: f32 = 0.5;
    if widths.len() != 59 || widths.iter().any(|x| !x.is_finite() || *x <= 0.) {
        return None;
    }
    let module = widths.iter().sum::<f32>() / 95.;
    if !module.is_finite() || module < 0.8 {
        return None;
    }
    for i in [0, 1, 2, 27, 28, 29, 30, 31, 56, 57, 58] {
        if (widths[i] / module - 1.).abs() > 0.65 {
            return None;
        }
    }
    let empty = Digit {
        value: 0,
        cost: 0.,
        gap: 0.,
    };
    let mut left = [[empty; 2]; 6];
    let mut right = [empty; 6];
    for j in 0..12 {
        let start = if j < 6 { 3 + j * 4 } else { 32 + (j - 6) * 4 };
        let w = &widths[start..start + 4];
        let scale = w.iter().sum::<f32>() / 7.;
        if !(0.55 * module..=1.8 * module).contains(&scale)
            || w.iter().any(|v| !(0.4..=4.6).contains(&(v / scale)))
        {
            return None;
        }
        if j < 6 {
            left[j] = digit_pair(w);
        } else {
            right[j - 6] = digit(w, b'R');
        }
    }
    // Every leading digit prints the first left digit in L parity.
    if left[0][1].cost < EVEN * left[0][0].cost {
        return None;
    }
    let mut best = None;
    let mut best_cost = f32::INFINITY;
    let mut tied = false;
    for first in 0usize..10 {
        let mut value = [0u8; 13];
        value[0] = (first).to_le_bytes()[0];
        let (mut cost, mut max, mut gap) = (0f32, 0f32, f32::INFINITY);
        for j in 0..12 {
            let d = if j < 6 {
                left[j][usize::from(PARITY[first][j] == b'G')]
            } else {
                right[j - 6]
            };
            value[j + 1] = d.value;
            cost += d.cost;
            max = max.max(d.cost);
            gap = gap.min(d.gap);
        }
        cost /= 12.;
        if cost < best_cost {
            best_cost = cost;
            best = Some((value, max, gap));
            tied = false;
        } else if cost == best_cost {
            tied = true;
        }
    }
    let (value, max, gap) = best?;
    let clear = !tied && best_cost <= 0.12 && max <= 0.35 && gap >= 0.05;
    (clear && checksum(&value)).then_some(value)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[expect(
        clippy::float_cmp,
        reason = "Encoded samples are binary and equal decoder costs are exact ambiguity ties; epsilon matching would change accepted identities."
    )]
    fn runs(d: &[u8; 13]) -> Vec<f32> {
        let p = encode(d);
        let mut out = Vec::new();
        let mut color = p[0];
        let mut n = 0.;
        for b in p {
            if b != color {
                out.push(n);
                n = 0.;
                color = b;
            }
            n += 3.;
        }
        out.push(n);
        out
    }
    #[test]
    fn exact_patterns_and_checksum_rejection() {
        for first in 0u8..10 {
            let mut d = [first, 9, 0, 1, 2, 3, 4, 1, 2, 3, 4, 5, 0];
            for c in 0..10 {
                d[12] = c;
                if checksum(&d) {
                    break;
                }
            }
            assert_eq!(decode(&runs(&d)), Some(d));
            d[12] = (d[12] + 1) % 10;
            assert_eq!(decode(&runs(&d)), None);
        }
    }
    #[test]
    fn validates_and_keeps_soft_width_evidence() {
        let d = [5, 9, 0, 1, 2, 3, 4, 1, 2, 3, 4, 5, 7];
        let mut r = runs(&d);
        r[3] += 0.9;
        r[4] -= 0.9;
        assert_eq!(decode(&r), Some(d));
        assert!(decode(&r[..58]).is_none());
        r[0] = f32::NAN;
        assert!(decode(&r).is_none());
        assert!(decode(&[1.; 59]).is_none());
    }
}
