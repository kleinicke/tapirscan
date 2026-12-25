//! Code 11 (USD-8): digits and the dash, each five elements (bar, space, bar,
//! space, bar) with one or two of them wide, followed by a narrow gap. Start
//! and stop share one pattern.
//!
//! A symbol carries one check digit (C) or two (C and K), both modulo 11 with
//! the dash as ten. The reader accepts two valid check digits at any length and
//! a single one up to ten data characters, as the specification prints them.
//! The text is the printed characters with their check digits, as Zint shows
//! them.

use crate::Format;
use crate::multiformat::linear::{MIN_MODULE, Read, full_quiet_zones};
use crate::multiformat::numeric::usize_f32;

const ALPHABET: &[u8; 11] = b"0123456789-";

/// Wide elements per character as five bits, the first element highest.
pub(crate) const PATTERNS: [u8; 11] = [
    0b00001, 0b10001, 0b01001, 0b11000, 0b00101, 0b10100, 0b01100, 0b00011, 0b10010, 0b10000,
    0b00100,
];
pub(crate) const START_STOP: u8 = 0b00110;

fn value(pattern: u8) -> Option<usize> {
    PATTERNS.iter().position(|&p| p == pattern)
}

/// Check digit over `values` with weights 1 to `cycle` from the right.
fn check(values: &[usize], cycle: usize) -> usize {
    values
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &v)| (i % cycle + 1) * v)
        .sum::<usize>()
        % 11
}

/// Whether `values` are at least two data characters and two valid check digits.
pub(crate) fn checked_twice(values: &[usize]) -> bool {
    let n = values.len();
    n >= 4
        && check(&values[..n - 2], 10) == values[n - 2]
        && check(&values[..n - 1], 9) == values[n - 1]
}

/// Whether `values` are at least two data characters and their valid check
/// digits: one character checks itself.
fn checked(values: &[usize]) -> bool {
    let n = values.len();
    let once = (3..=11).contains(&n) && check(&values[..n - 1], 10) == values[n - 1];
    once || checked_twice(values)
}

/// The text of the characters `values`, if their check digits are valid.
pub(crate) fn text(values: &[usize]) -> Option<String> {
    let characters = values.iter().map(|&v| char::from(ALPHABET[v]));
    checked(values).then(|| characters.collect())
}

/// Whether the check digits that end `text` are two.
pub(crate) fn two_check_digits(text: &str) -> bool {
    let values = text.bytes().map(|b| ALPHABET.iter().position(|&a| a == b));
    values
        .collect::<Option<Vec<_>>>()
        .is_some_and(|values| checked_twice(&values))
}

/// Code 11 runs starting at bar `s`; `r[s - 1]` must be the left quiet zone.
pub(crate) fn decode(r: &[f32], s: usize, limited: &mut bool) -> Option<Read> {
    if s == 0 || s + 23 > r.len() {
        return None;
    }
    // Start: narrow bar, narrow space, wide bar, wide space, narrow bar, gap.
    let start = &r[s..s + 6];
    let narrow = (start[0] + start[1] + start[4] + start[5]) / 4.;
    let wide = f32::midpoint(start[2], start[3]);
    if narrow < MIN_MODULE || !(1.6..=3.6).contains(&(wide / narrow)) {
        return None;
    }
    if [0, 1, 4, 5].iter().any(|&i| start[i] > narrow * 1.5) {
        return None;
    }
    // Ink spread widens bars and narrows spaces by the same amount.
    let spread = (f32::midpoint(start[0], start[4]) - f32::midpoint(start[1], start[5])) / 2.;
    let threshold = f32::midpoint(narrow, wide);
    let pattern_at = |at: usize| -> u8 {
        (0..5).fold(0, |p, i| {
            let w = r[at + i] + if i % 2 == 0 { -spread } else { spread };
            p << 1 | u8::from(w > threshold)
        })
    };
    let mut values = Vec::new();
    let mut at = s + 6;
    while values.len() < 64 {
        if at + 6 > r.len() {
            *limited |= at + 5 <= r.len();
            return None;
        }
        let pattern = pattern_at(at);
        if pattern == START_STOP && values.len() >= 2 {
            return finish(r, s, at + 5, &values);
        }
        values.push(value(pattern)?);
        if r[at + 5] + spread > threshold {
            return None;
        }
        at += 6;
    }
    // The cap, with room left for the stop pattern.
    *limited |= at + 5 <= r.len();
    None
}

/// Check the elements of start, `values` and stop against one narrow/wide
/// model, the check digits and both quiet zones.
fn finish(r: &[f32], s: usize, end: usize, values: &[usize]) -> Option<Read> {
    let text = text(values)?;
    let wides = |pattern: u8| (0..5).map(move |i| pattern & (16 >> i) != 0);
    let mut classes = Vec::with_capacity(end - s);
    let characters = std::iter::once(START_STOP)
        .chain(values.iter().map(|&v| PATTERNS[v]))
        .chain(std::iter::once(START_STOP));
    for (k, pattern) in characters.enumerate() {
        classes.extend(wides(pattern));
        if k <= values.len() {
            classes.push(false);
        }
    }
    let elements = &r[s..end];
    let narrow_of = |bar: bool| {
        let (sum, count) = elements
            .iter()
            .zip(&classes)
            .enumerate()
            .filter(|(i, (_, wide))| !**wide && (i % 2 == 0) == bar)
            .fold((0f32, 0f32), |(s, c), (_, (w, _))| (s + w, c + 1.));
        sum / count
    };
    let spread = (narrow_of(true) - narrow_of(false)) / 2.;
    let adjusted = |i: usize| elements[i] + if i.is_multiple_of(2) { -spread } else { spread };
    let mean = |wide: bool| {
        let (sum, count) = classes
            .iter()
            .enumerate()
            .filter(|(_, c)| **c == wide)
            .fold((0f32, 0f32), |(s, c), (i, _)| (s + adjusted(i), c + 1.));
        sum / count
    };
    let narrow = mean(false);
    let wide = mean(true);
    if narrow < MIN_MODULE || !(1.6..=3.6).contains(&(wide / narrow)) {
        return None;
    }
    if !full_quiet_zones(r, s, end, narrow, 7.) {
        return None;
    }
    let delta = wide - narrow;
    let mut total = 0f32;
    for (i, &is_wide) in classes.iter().enumerate() {
        let deviation = (adjusted(i) - if is_wide { wide } else { narrow }).abs();
        if deviation > delta * 0.4 {
            return None;
        }
        total += deviation;
    }
    let error = total / (narrow * usize_f32(classes.len()));
    if error > 0.2 {
        return None;
    }
    Some(Read::new(Format::Code11, text, [s, end], error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::linear::{CODE11, decode as decode_runs};
    use crate::multiformat::numeric::f32_usize;
    use crate::multiformat::{formats, scan};

    /// Module widths of `text` (with its check digits), bars first, wide = 2.
    fn modules(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        let mut push = |pattern: u8, gap: bool| {
            out.extend((0..5).map(|i| if pattern & (16 >> i) != 0 { 2 } else { 1 }));
            if gap {
                out.push(1);
            }
        };
        push(START_STOP, true);
        for c in text.bytes() {
            let v = ALPHABET.iter().position(|&a| a == c).unwrap();
            push(PATTERNS[v], true);
        }
        push(START_STOP, false);
        out
    }

    fn runs(text: &str, module: f32, spread: f32) -> Vec<f32> {
        let mut out = vec![12. * module];
        for (i, &w) in modules(text).iter().enumerate() {
            let s = if i % 2 == 0 { spread } else { -spread };
            out.push(f32::from(w) * module + s);
        }
        out.push(12. * module);
        out
    }

    #[test]
    fn matches_zint_modules() {
        // zint -b 1 -d 123-45 --dump, as bits.
        let dump = "101100101101011010010110110010101011010101101101101101011011010100101101011001";
        let mut runs = Vec::new();
        let mut last = b'x';
        for c in dump.bytes() {
            if c == last {
                *runs.last_mut().unwrap() += 1;
            } else {
                runs.push(1u8);
                last = c;
            }
        }
        let text = "123-4552";
        assert_eq!(modules(text), runs, "{text}");
    }

    #[test]
    fn check_digits() {
        let values = |t: &str| -> Vec<usize> {
            t.bytes()
                .map(|c| ALPHABET.iter().position(|&a| a == c).unwrap())
                .collect()
        };
        assert!(checked(&values("123-4552")));
        assert!(checked(&values("123-455")));
        assert!(!checked(&values("123-4553")));
        assert!(!checked(&values("11")));
    }

    #[test]
    fn reads_runs_only_when_selected() {
        for (text, module, spread) in [
            ("123-4552", 2., 0.),
            ("0123456789-06", 2.5, 0.4),
            ("9843", 3., -0.4),
            ("984", 2., 0.2),
        ] {
            let symbol = runs(text, module, spread);
            let reads = decode_runs(&symbol, false, CODE11);
            assert_eq!(reads.len(), 1, "{text}");
            assert_eq!(
                (reads[0].format, reads[0].text.as_str()),
                (Format::Code11, text)
            );
            assert!(decode_runs(&symbol, false, !CODE11).is_empty());
            let mut cut = symbol.clone();
            cut[0] = 3.;
            assert!(decode_runs(&cut, false, CODE11).is_empty(), "cut {text}");
        }
    }

    #[test]
    fn the_length_cap_is_reported() {
        for (characters, capped) in [(63, false), (64, true), (80, true)] {
            let symbol = runs(&"1".repeat(characters), 2., 0.);
            let mut limited = false;
            let read = decode(&symbol, 1, &mut limited);
            // Ones with no check digits are no symbol at any length.
            assert!(read.is_none(), "{characters}");
            assert_eq!(limited, capped, "{characters}");
        }
    }

    #[test]
    fn rejects_noise() {
        let mut state = 0x11_u32;
        for _ in 0..20_000 {
            let mut runs = vec![40.];
            runs.extend((0..61).map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                2. + f32::from(state.to_be_bytes()[0]) * 6. / 255.
            }));
            runs.push(40.);
            let d = decode_runs(&runs, false, CODE11);
            assert!(d.is_empty(), "{d:?} {runs:?}");
        }
    }

    /// Gray image of `text` with quiet zones, `module` pixels per module,
    /// rotated by `degrees`, sampled at four points per pixel.
    pub(crate) fn render(text: &str, module: f32, degrees: f32) -> (Vec<u8>, usize, usize) {
        let mut ink = vec![false; 12];
        for (i, &w) in modules(text).iter().enumerate() {
            ink.extend(std::iter::repeat_n(i % 2 == 0, usize::from(w)));
        }
        ink.extend([false; 12]);
        let length = usize_f32(ink.len()) * module;
        let tall = 30. * module;
        let side = (length.hypot(tall) + 8.).ceil();
        let pixels = f32_usize(side);
        let (sin, cos) = degrees.to_radians().sin_cos();
        let mut gray = vec![255u8; pixels * pixels];
        for y in 0..pixels {
            for x in 0..pixels {
                let mut dark = 0;
                for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    let px = usize_f32(x) + dx - side / 2.;
                    let py = usize_f32(y) + dy - side / 2.;
                    let u = px * cos + py * sin + length / 2.;
                    let v = -px * sin + py * cos;
                    if u >= 0. && u < length && v.abs() < tall / 2. && ink[f32_usize(u / module)] {
                        dark += 1;
                    }
                }
                gray[y * pixels + x] = 240 - dark * 50;
            }
        }
        (gray, pixels, pixels)
    }

    #[test]
    fn reads_rendered_symbols() {
        for (text, module, degrees) in [
            ("123-4552", 2., 0.),
            ("0123456789-06", 2., 180.),
            ("9843", 2.5, 90.),
        ] {
            let (gray, width, height) = render(text, module, degrees);
            let read = scan(&gray, width, height, CODE11, 0);
            let texts: Vec<&str> = read.barcodes.iter().map(|d| d.text.as_str()).collect();
            assert_eq!(texts, [text], "{text} module {module} angle {degrees}");
            let others = scan(&gray, width, height, formats::LINEAR_MASK & !CODE11, 0);
            assert!(others.barcodes.is_empty(), "{text} read as another format");
        }
    }
}
