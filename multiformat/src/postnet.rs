//! POSTNET and PLANET: USPS two-state codes of tall and short bars, the short
//! ones aligned with the tall ones at the bottom. A tall frame bar starts and
//! ends the symbol; between them each digit is five bars, two of them tall in
//! POSTNET and two short in PLANET, and a check digit makes the digit sum a
//! multiple of ten.
//!
//! POSTNET reads 5, 9 or 11 digits and PLANET 11 or 13, the lengths USPS
//! prints. Both read 11 digits, but a POSTNET digit has two tall bars and a
//! PLANET digit three, so the bar pattern tells them apart. The short bars give
//! the reading direction, so a symbol reads one way only.
//!
//! The text is the digits and the check digit.
use crate::formats::{PLANET, POSTNET};
use crate::four_state::{Bar, Comb, Row};
use crate::numeric::{f64_f32, f64_usize, usize_f64};

/// Tall bars per digit, the first bar highest (POSTNET; PLANET inverts them).
const TALL: [u8; 10] = [
    0b11000, 0b00011, 0b00101, 0b00110, 0b01001, 0b01010, 0b01100, 0b10001, 0b10010, 0b10100,
];

/// POSTNET text of `bars` in reading order, or `None`.
#[must_use]
pub fn decode_postnet(bars: &[Bar]) -> Option<String> {
    decode(bars, false, &[5, 9, 11])
}

/// PLANET text of `bars` in reading order, or `None`.
#[must_use]
pub fn decode_planet(bars: &[Bar]) -> Option<String> {
    decode(bars, true, &[11, 13])
}

fn decode(bars: &[Bar], planet: bool, lengths: &[usize]) -> Option<String> {
    let n = bars.len().checked_sub(2)?;
    if n % 5 != 0
        || !(n / 5)
            .checked_sub(1)
            .is_some_and(|digits| lengths.contains(&digits))
    {
        return None;
    }
    let tall = |bar: Bar| match bar {
        Bar::Full => Some(true),
        Bar::Descender => Some(false),
        _ => None,
    };
    if !tall(bars[0])? || !tall(bars[bars.len() - 1])? {
        return None;
    }
    let mut text = String::with_capacity(n / 5);
    let mut sum = 0;
    for group in bars[1..=n].as_chunks::<5>().0 {
        let mut pattern = 0u8;
        for &bar in group {
            pattern = pattern << 1 | u8::from(tall(bar)? != planet);
        }
        let digit = TALL.iter().position(|&p| p == pattern)?;
        sum += digit;
        text.push(char::from(b'0' + u8::try_from(digit).ok()?));
    }
    (sum % 10 == 0).then_some(text)
}

/// Least gap between the lightest tall bar and the darkest short bar in the band
/// that only tall bars cross, as a fraction of the ink contrast, for a
/// [`comb_row`]. Symbols read at a quarter or more; other long components that
/// happened to check stayed below a sixth.
const COMB_SEPARATION: f64 = 0.2;
/// Least ratio of ink on the short bars' side of a comb to ink on the other.
/// The short bars' side carries every bar and the other only the tall ones;
/// symbols show 1.6 or more, while most long components are near 1.
const COMB_DENSITY: f64 = 1.4;
/// Symbol lengths a comb may have in tall bar heights. Zint draws bars a sixth
/// of the height apart and USPS about a third, so symbols run 5 to 27 heights,
/// less when blur adds to the height.
const COMB_ELONGATION: std::ops::RangeInclusive<f64> = 4.5..=32.;
/// Sample spacing along a comb, in pixels.
const STEP: f64 = 0.5;

/// Darkness of `gray` at image point `p`, bilinear between pixel centres and
/// clamped to the frame.
fn darkness(gray: &[u8], [width, height]: [usize; 2], p: [f64; 2]) -> f64 {
    let x = (p[0] - 0.5).clamp(0., usize_f64(width - 1));
    let y = (p[1] - 0.5).clamp(0., usize_f64(height - 1));
    let (left, top) = (f64_usize(x), f64_usize(y));
    let (right, bottom) = ((left + 1).min(width - 1), (top + 1).min(height - 1));
    let (fx, fy) = (x - usize_f64(left), y - usize_f64(top));
    let value = |column: usize, row: usize| f64::from(gray[row * width + column]);
    let upper = value(left, top) * (1. - fx) + value(right, top) * fx;
    let lower = value(left, bottom) * (1. - fx) + value(right, bottom) * fx;
    255. - (upper * (1. - fy) + lower * fy)
}

/// `from`, `from + step`, ... up to `to`.
fn steps(from: f64, to: f64, step: f64) -> impl Iterator<Item = f64> + Clone {
    (0..)
        .map(move |i| from + step * f64::from(i))
        .take_while(move |&x| x <= to)
}

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = values.fold((0., 0.), |(sum, n), x| (sum + x, n + 1.));
    sum / f64::max(n, 1.)
}

/// The index range around `start` where `values` stay above `threshold`.
fn span(values: &[f64], start: usize, threshold: f64) -> (usize, usize) {
    let (mut lo, mut hi) = (start, start);
    while lo > 0 && values[lo - 1] > threshold {
        lo -= 1;
    }
    while hi + 1 < values.len() && values[hi + 1] > threshold {
        hi += 1;
    }
    (lo, hi)
}

/// The image around a comb in its own frame: `u` along the axis, `v` up from it.
struct Frame<'a> {
    gray: &'a [u8],
    size: [usize; 2],
    comb: &'a Comb,
}

impl Frame<'_> {
    fn point(&self, u: f64, v: f64) -> [f64; 2] {
        let ([cx, cy], [ax, ay]) = (self.comb.centre, self.comb.axis);
        [cx + u * ax + v * ay, cy + u * ay - v * ax]
    }
    fn at(&self, u: f64, v: f64) -> f64 {
        darkness(self.gray, self.size, self.point(u, v))
    }

    /// The symbol's extent across the axis and whether the short bars lie
    /// up, or `None` if the comb does not look like a two-state symbol. The
    /// symbol is the dark span around the middle of the profile across the
    /// comb, bounded where it falls most of the way to the paper.
    fn across(&self) -> Option<(f64, f64, bool)> {
        let (half, width) = (self.comb.length / 2., self.comb.width);
        let vs: Vec<f64> = steps(-1.2 * width, 1.2 * width, (width / 16.).max(STEP)).collect();
        let profile: Vec<f64> = vs
            .iter()
            .map(|&v| {
                mean(steps(-0.8 * half, 0.8 * half, (half / 20.).max(1.)).map(|u| self.at(u, v)))
            })
            .collect();
        let paper = profile.iter().copied().fold(f64::MAX, f64::min);
        let middle = (0..vs.len())
            .filter(|&i| vs[i].abs() <= width / 2.)
            .max_by(|&i, &j| profile[i].total_cmp(&profile[j]))?;
        let (lo, hi) = span(&profile, middle, paper + 0.3 * (profile[middle] - paper));
        let (v0, v1) = (vs[lo], vs[hi]);
        let tall = v1 - v0;
        if tall < 4. || !COMB_ELONGATION.contains(&(self.comb.length / tall)) {
            return None;
        }
        let quarter = |from: f64, to: f64| {
            mean(
                (lo..=hi)
                    .filter(|&i| (from..=to).contains(&vs[i]))
                    .map(|i| profile[i]),
            ) - paper
        };
        let (upper, lower) = (quarter(v1 - tall / 4., v1), quarter(v0, v0 + tall / 4.));
        (upper.max(lower) >= COMB_DENSITY * upper.min(lower).max(1.)).then_some((
            v0,
            v1,
            upper > lower,
        ))
    }
}

/// Darkness along a comb in reading order, every [`STEP`] from `start`, in the
/// band that only tall bars cross and in the band that every bar crosses.
struct Bands {
    start: f64,
    top: Vec<f64>,
    low: Vec<f64>,
}

impl Bands {
    /// Linear interpolation of `profile` at `r`, scaled from `light` to `ink`.
    fn sample(&self, profile: &[f64], r: f64, [light, ink]: [f64; 2]) -> f64 {
        let x = ((r - self.start) / STEP).clamp(0., usize_f64(profile.len() - 1));
        let i = f64_usize(x).min(profile.len() - 2);
        let f = x - usize_f64(i);
        (profile[i] * (1. - f) + profile[i + 1] * f - light) / (ink - light)
    }

    fn position(&self, i: usize) -> f64 {
        self.start + STEP * usize_f64(i)
    }

    /// Candidate positions of the outer edges of the end bars of a comb `half` its
    /// length long, and the paper and ink levels. The band every bar crosses is dark between them: smoothed over
    /// about a pitch (four tenths of a tall bar) when the bars stand apart, and
    /// as it is when blur joins them, since smoothing can join them to ink beyond.
    fn ends(&self, tall: f64, half: f64) -> Option<(Vec<[f64; 2]>, [f64; 2])> {
        let low = &self.low;
        let radius = f64_usize(0.2 * tall / STEP).max(1);
        let smooth: Vec<f64> = (0..low.len())
            .map(|i| {
                mean(
                    low[i.saturating_sub(radius)..(i + radius + 1).min(low.len())]
                        .iter()
                        .copied(),
                )
            })
            .collect();
        let centre = (0..low.len()).find(|&i| self.position(i) >= 0.)?;
        let mut inner: Vec<f64> = (0..low.len())
            .filter(|&i| self.position(i).abs() <= 0.8 * half)
            .map(|i| smooth[i])
            .collect();
        if inner.is_empty() {
            return None;
        }
        let middle = inner.len() / 2;
        let level = *inner.select_nth_unstable_by(middle, f64::total_cmp).1;
        let floor = smooth.iter().copied().fold(f64::MAX, f64::min);
        let (first, last) = span(&smooth, centre, floor + 0.5 * (level - floor));
        let mut dark = low[first..=last].to_vec();
        dark.sort_by(f64::total_cmp);
        let ink = dark[dark.len() * 9 / 10];
        let mut tops = self.top[first..=last].to_vec();
        tops.sort_by(f64::total_cmp);
        let light = tops[tops.len() / 20];
        if ink - light < 10. {
            return None;
        }
        let edge = floor + 0.5 * (ink - floor);
        let mut ends = Vec::new();
        if let (Some(start), Some(end)) = (
            (first.saturating_sub(radius)..=first + radius).find(|&i| low[i] > edge),
            (last.saturating_sub(radius)..=(last + radius).min(low.len() - 1))
                .rev()
                .find(|&i| low[i] > edge),
        ) {
            ends.push([self.position(start), self.position(end)]);
        }
        let floor = low.iter().copied().fold(f64::MAX, f64::min);
        let (start, end) = span(low, centre, floor + 0.5 * (level - floor));
        let joined = [self.position(start), self.position(end)];
        if start < end && !ends.contains(&joined) {
            ends.push(joined);
        }
        Some((ends, [light, ink]))
    }
}

/// Which of the bars with darkness `values` in the tall-only band are tall: the
/// end bars and the `per_digit` darkest of each digit's five. Also the gap from
/// the lightest tall bar down to the darkest short one.
fn rank(values: &[f64], per_digit: usize) -> (Vec<bool>, f64) {
    let mut tall = vec![true; values.len()];
    for (k, group) in values[1..values.len() - 1].chunks(5).enumerate() {
        let mut order = [0, 1, 2, 3, 4];
        order.sort_by(|&i, &j| group[j].total_cmp(&group[i]));
        for &i in &order[per_digit..] {
            tall[1 + 5 * k + i] = false;
        }
    }
    let (mut lightest_tall, mut darkest_short) = (f64::MAX, f64::MIN);
    for (&value, &is_tall) in values.iter().zip(&tall) {
        if is_tall {
            lightest_tall = lightest_tall.min(value);
        } else {
            darkest_short = darkest_short.max(value);
        }
    }
    (tall, lightest_tall - darkest_short)
}

/// The POSTNET or PLANET row of `comb` read from gray levels, or `None`. Where
/// bars a module or so wide merge in every threshold image, the band that only
/// tall bars cross still darkens and lightens with them. For each symbol length
/// in `mask` and a few placements of the end bars, the darkness there at each bar
/// ranks the bars; the tall ones of each digit, two in POSTNET and three in
/// PLANET, must stand [`COMB_SEPARATION`] above every short one and the digits
/// must check.
#[must_use]
pub fn comb_row(gray: &[u8], size: [usize; 2], comb: &Comb, mask: u64) -> Option<Row> {
    let frame = Frame { gray, size, comb };
    let (v0, v1, short_up) = frame.across()?;
    let tall = v1 - v0;
    // Read along `-axis` when the short bars lie up, so that they hang down.
    let sign = if short_up { -1. } else { 1. };
    let below_top = |f: f64| {
        if short_up {
            v0 + f * tall
        } else {
            v1 - f * tall
        }
    };
    let band = |from: f64, to: f64, r: f64| {
        mean(steps(from, to, (to - from) / 2.).map(|f| frame.at(sign * r, below_top(f))))
    };
    let reach = 1.2 * comb.length / 2. + 3.;
    let rs: Vec<f64> = steps(-reach, reach, STEP).collect();
    let bands = Bands {
        start: rs[0],
        top: rs.iter().map(|&r| band(0.1, 0.4, r)).collect(),
        low: rs.iter().map(|&r| band(0.65, 0.95, r)).collect(),
    };
    let (ends, levels) = bands.ends(tall, comb.length / 2.)?;
    let mut best: Option<(f64, Vec<Bar>, [f64; 2])> = None;
    for (bars, planet) in [
        (32, false),
        (52, false),
        (62, false),
        (62, true),
        (72, true),
    ] {
        if mask & if planet { PLANET } else { POSTNET } == 0 {
            continue;
        }
        for [r0, r1] in &ends {
            for (d0, d1) in [-0.5, 0., 0.5]
                .into_iter()
                .flat_map(|d0| [-0.5, 0., 0.5].map(|d1| (d0, d1)))
            {
                let (e0, e1) = (r0 + d0, r1 + d1);
                let pitch = (e1 - e0) / (f64::from(bars) - 0.5);
                if pitch < 1.6 {
                    continue;
                }
                let centres = (0..bars).map(|i| e0 + pitch * (0.25 + f64::from(i)));
                if centres
                    .clone()
                    .any(|r| bands.sample(&bands.low, r, levels) < 0.4)
                {
                    continue;
                }
                let values: Vec<f64> = centres
                    .map(|r| bands.sample(&bands.top, r, levels))
                    .collect();
                let (is_tall, separation) = rank(&values, if planet { 3 } else { 2 });
                if separation < COMB_SEPARATION || best.as_ref().is_some_and(|b| b.0 >= separation)
                {
                    continue;
                }
                let row: Vec<Bar> = is_tall
                    .iter()
                    .map(|&t| if t { Bar::Full } else { Bar::Descender })
                    .collect();
                let decode = if planet {
                    decode_planet
                } else {
                    decode_postnet
                };
                if decode(&row).is_some() {
                    best = Some((separation, row, [e0, e1]));
                }
            }
        }
    }
    let (_, bars, [e0, e1]) = best?;
    let corner = |r: f64, f: f64| frame.point(sign * r, below_top(f)).map(f64_f32);
    Some(Row {
        bars,
        polygon: [
            corner(e0, 0.),
            corner(e1, 0.),
            corner(e1, 1.),
            corner(e0, 1.),
        ],
        open: false,
        two_state: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::{PLANET, POSTNET};
    use crate::four_state::testing::render;

    /// Bars of a Zint 2.16 `--dump` of POSTNET or PLANET: tall row, then all bars.
    fn zint_bars(dump: [&str; 2]) -> Vec<Bar> {
        let bits = dump.map(|row| {
            row.chars()
                .filter_map(|c| c.to_digit(16))
                .flat_map(|v| (0..4).rev().map(move |b| v >> b & 1 == 1))
                .collect::<Vec<_>>()
        });
        (0..bits[1].len())
            .step_by(2)
            .filter(|&i| bits[1][i])
            .map(|i| Bar::new(bits[0][i], true))
            .collect()
    }

    // zint --barcode=POSTNET -d 123456789 --dump
    const ZIP9: [&str; 2] = [
        "80 A0 88 28 20 88 82 82 02 82 22 02 22",
        "AA AA AA AA AA AA AA AA AA AA AA AA AA",
    ];
    // zint --barcode=POSTNET -d 12345678901 --dump
    const ZIP11: [&str; 2] = [
        "80 A0 88 28 20 88 82 82 02 82 22 0A 00 0A 20 A",
        "AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA A",
    ];
    // zint --barcode=PLANET -d 12345678901 --dump
    const PLANET11: [&str; 2] = [
        "AA 0A 22 82 8A 22 28 28 A8 28 88 A0 AA A0 8A 2",
        "AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA A",
    ];
    // zint --barcode=PLANET -d 1234567890123 --dump
    const PLANET13: [&str; 2] = [
        "AA 0A 22 82 8A 22 28 28 A8 28 88 A0 AA A0 A2 28 22 2A",
        "AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA",
    ];
    // zint --barcode=POSTNET -d 12345 --dump
    const ZIP5: [&str; 2] = ["80 A0 88 28 20 88 82 22", "AA AA AA AA AA AA AA AA"];

    #[test]
    fn decodes_zint_symbols() {
        for (dump, postnet, planet) in [
            (ZIP5, Some("123455"), None),
            (ZIP9, Some("1234567895"), None),
            (ZIP11, Some("123456789014"), None),
            (PLANET11, None, Some("123456789014")),
            (PLANET13, None, Some("12345678901239")),
        ] {
            let bars = zint_bars(dump);
            assert_eq!(decode_postnet(&bars).as_deref(), postnet);
            assert_eq!(decode_planet(&bars).as_deref(), planet);
            // Upside down, short bars hang from the top.
            let flipped: Vec<Bar> = bars.iter().rev().map(|b| b.flipped()).collect();
            assert!(decode_postnet(&flipped).is_none() && decode_planet(&flipped).is_none());
        }
    }

    #[test]
    fn rejects_a_wrong_check_digit() {
        let mut bars = zint_bars(ZIP9);
        // Swap the check digit's first two bars: 5 (01010) becomes 8 (10010).
        bars.swap(46, 47);
        assert!(decode_postnet(&bars).is_none());
    }

    #[test]
    fn reads_merged_bars_from_gray_levels() {
        // Bars a module or so wide, blurred or turned, merge in every threshold image.
        for (dump, bit, text) in [
            (ZIP9, POSTNET, "1234567895"),
            (PLANET13, PLANET, "12345678901239"),
        ] {
            let bars = zint_bars(dump);
            for (module, degrees, blur) in
                [(1., 10., 1), (1.25, 35., 2), (1.5, 0., 2), (1.25, 10., 0)]
            {
                // Leave paper around the symbol, as on a mail piece.
                let (symbol, side, _) = render(&bars, module, degrees, blur);
                let frame = 2 * side;
                let mut gray = vec![230; frame * frame];
                for y in 0..side {
                    gray[(y + side / 2) * frame + side / 2..][..side]
                        .copy_from_slice(&symbol[y * side..][..side]);
                }
                let scan = |mask| crate::postal::scan(&gray, frame, frame, 1, mask);
                let label = format!("{text} module {module} angle {degrees} blur {blur}");
                assert_eq!(scan(bit), [text], "{label}");
                assert!(scan(crate::postal::MASK & !bit).is_empty(), "{label}");
            }
        }
    }

    #[test]
    fn reads_rendered_symbols_only_when_selected() {
        for (dump, bit, text) in [
            (ZIP9, POSTNET, "1234567895"),
            (ZIP11, POSTNET, "123456789014"),
            (PLANET13, PLANET, "12345678901239"),
        ] {
            let bars = zint_bars(dump);
            for (module, degrees, blur, effort) in [
                (3., 0., 0, 0),
                (3., 15., 0, 0),
                (3., 90., 0, 0),
                (3., 180., 0, 0),
                (2., 0., 0, 1),
                (4., 20., 1, 1),
            ] {
                let (gray, width, height) = render(&bars, module, degrees, blur);
                let scan = |mask| crate::postal::scan(&gray, width, height, effort, mask);
                let label = format!("{text} module {module} angle {degrees} blur {blur}");
                assert_eq!(scan(bit), [text], "{label}");
                assert_eq!(scan(crate::postal::MASK), [text], "{label}");
                assert!(scan(crate::postal::MASK & !bit).is_empty(), "{label}");
            }
        }
    }
}
