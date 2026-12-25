//! IATA, Matrix and Datalogic 2 of 5: the 2 of 5 digit patterns (five elements, two of
//! them wide) with their own start and stop. None has a mandatory check digit,
//! so the digits are returned as printed.
//!
//! - IATA 2 of 5 encodes digits in the bars only, like Industrial 2 of 5; all
//!   spaces are narrow. Start: two narrow bars; stop: a wide and a narrow bar.
//! - Matrix 2 of 5 (Zint calls it Standard 2 of 5) encodes digits in bar, space,
//!   bar, space, bar, each digit followed by a narrow space. Start: a four-module
//!   bar and five narrow elements; stop: a four-module bar and four narrow elements.
//! - Datalogic 2 of 5 (China Post) encodes digits as Matrix 2 of 5 does, between
//!   the IATA start and stop (those of Interleaved 2 of 5).
//!
//! As for Industrial 2 of 5, the whole symbol must fit one physical model and show
//! quiet zones of at least seven narrow modules on both sides, or the narrower margins
//! of a label trimmed close on a dark ground or of a frame (`linear::clear_margins`).

use crate::Format;
use crate::multiformat::linear::{
    ITF_DIGITS, MIN_MODULE, Read, after, clear_margins, level_cells, side_quiet, wide_bits,
};
use crate::multiformat::numeric::usize_f32;

/// Element classes of the physical model.
#[derive(Clone, Copy, PartialEq)]
enum Class {
    Narrow,
    Wide,
    /// The four-module start/stop bar of Matrix 2 of 5.
    Long,
}

/// The digit whose wide elements the bits of `pattern` are.
pub(crate) fn digit(pattern: u16) -> Option<u8> {
    ITF_DIGITS
        .iter()
        .position(|&x| u16::from(x) == pattern)
        .map(|d| d.to_le_bytes()[0])
}

/// Check `elements` (the runs from bar `s`, with their class) against one
/// narrow/wide model and both quiet zones, and build the read of `digits`. Ink
/// spread widens bars and narrows spaces by the same amount; it is measured on
/// the narrow elements and removed first.
fn finish(
    r: &[f32],
    s: usize,
    end: usize,
    elements: &[(f32, Class)],
    digits: &[u8],
    format: Format,
) -> Option<Read> {
    let narrow_of = |bar: bool| {
        let (sum, count) = elements
            .iter()
            .enumerate()
            .filter(|(i, e)| e.1 == Class::Narrow && (i % 2 == 0) == bar)
            .fold((0f32, 0f32), |(s, c), (_, e)| (s + e.0, c + 1.));
        sum / count
    };
    let spread = (narrow_of(true) - narrow_of(false)) / 2.;
    let elements: Vec<(f32, Class)> = elements
        .iter()
        .enumerate()
        .map(|(i, &(w, class))| (if i % 2 == 0 { w - spread } else { w + spread }, class))
        .collect();
    let elements = elements.as_slice();
    let mean = |class: Class| -> Option<f32> {
        let (sum, count) = elements
            .iter()
            .filter(|e| e.1 == class)
            .fold((0f32, 0f32), |(s, c), e| (s + e.0, c + 1.));
        (count > 0.).then(|| sum / count)
    };
    let narrow = mean(Class::Narrow)?;
    let wide = mean(Class::Wide)?;
    if narrow < MIN_MODULE || !(1.8..=4.).contains(&(wide / narrow)) {
        return None;
    }
    let long = mean(Class::Long);
    if long.is_some_and(|l| l < wide * 1.05 || l > narrow * 6.) {
        return None;
    }
    if !clear_margins(r, s, end, narrow, 7.) {
        return None;
    }
    // Every element within 0.4 of the wide-narrow difference of its class.
    let delta = wide - narrow;
    let mut total = 0f32;
    for &(w, class) in elements {
        let expected = match class {
            Class::Narrow => narrow,
            Class::Wide => wide,
            Class::Long => long.unwrap_or(wide),
        };
        let deviation = (w - expected).abs();
        if deviation > delta * 0.4 {
            return None;
        }
        total += deviation;
    }
    let error = total / (narrow * usize_f32(elements.len()));
    if error > 0.2 {
        return None;
    }
    let text = digits.iter().map(|&d| char::from(b'0' + d)).collect();
    Some(Read::new(format, text, [s, end], error))
}

/// How much wider the digit of `runs` runs from run `at` on is than the one before it: along
/// a curved label, or one seen at an angle, the scale changes.
fn growth(r: &[f32], at: usize, runs: usize) -> f32 {
    r[at..at + runs].iter().sum::<f32>() / r[at - runs..at].iter().sum::<f32>()
}

/// IATA 2 of 5 runs starting at bar `s`; `r[s - 1]` must be the left quiet zone.
pub(crate) fn iata(r: &[f32], s: usize, limited: &mut bool) -> Option<Read> {
    if s == 0 || s + 13 > r.len() {
        return None;
    }
    // Start: two narrow bars and their spaces, all of one width.
    let mut unit = r[s..s + 4].iter().sum::<f32>() / 4.;
    if r[s..s + 4].iter().any(|&w| (w - unit).abs() > unit * 0.5) {
        return None;
    }
    let mut digits = Vec::new();
    let mut at = s + 4;
    while digits.len() < 64 {
        // The stop (wide bar, narrow space, narrow bar) is followed by the right
        // quiet zone; inside the symbol the run after it is a narrow space.
        if !digits.is_empty() && side_quiet(after(r, at + 3), unit, 2.5) && r[at] > unit * 1.5 {
            let r = &level_cells(r, s + 4, 10, digits.len());
            let mut elements: Vec<(f32, Class)> =
                r[s..s + 4].iter().map(|&w| (w, Class::Narrow)).collect();
            for (k, &d) in digits.iter().enumerate() {
                for i in 0..5 {
                    let wide = ITF_DIGITS[usize::from(d)] & (16 >> i) != 0;
                    let bar = s + 4 + k * 10 + 2 * i;
                    elements.push((r[bar], if wide { Class::Wide } else { Class::Narrow }));
                    elements.push((r[bar + 1], Class::Narrow));
                }
            }
            elements.extend([
                (r[at], Class::Wide),
                (r[at + 1], Class::Narrow),
                (r[at + 2], Class::Narrow),
            ]);
            if let Some(read) = finish(r, s, at + 3, &elements, &digits, Format::Iata25) {
                return Some(read);
            }
        }
        if at + 10 > r.len() {
            return None;
        }
        let bars: [f32; 5] = std::array::from_fn(|i| r[at + 2 * i]);
        let (pattern, _) = wide_bits(&bars, 5, 2)?;
        if !digits.is_empty() {
            unit *= growth(r, at, 10);
        }
        digits.push(digit(pattern)?);
        at += 10;
    }
    *limited |= at + 3 <= r.len();
    None
}

/// Matrix 2 of 5 runs starting at bar `s`; `r[s - 1]` must be the left quiet zone.
pub(crate) fn matrix(r: &[f32], s: usize, limited: &mut bool) -> Option<Read> {
    if s == 0 || s + 18 > r.len() {
        return None;
    }
    // Start: a four-module bar, then five narrow elements.
    let mut unit = r[s + 1..s + 6].iter().sum::<f32>() / 5.;
    if r[s] < unit * 2.8
        || r[s + 1..s + 6]
            .iter()
            .any(|&w| (w - unit).abs() > unit * 0.5)
    {
        return None;
    }
    // Ink spread from the start's narrow bars and spaces, removed before the
    // digit elements (bars and spaces alike) are classified.
    let spread = (f32::midpoint(r[s + 2], r[s + 4]) - (r[s + 1] + r[s + 3] + r[s + 5]) / 3.) / 2.;
    let mut digits = Vec::new();
    let mut at = s + 6;
    while digits.len() < 64 {
        // The stop (long bar and four narrow elements) is followed by the quiet
        // zone; a digit's fifth element is followed by a narrow space.
        if !digits.is_empty() && side_quiet(after(r, at + 5), unit, 5.) && r[at] > unit * 2.8 {
            let r = &level_cells(r, s + 6, 6, digits.len());
            let mut elements: Vec<(f32, Class)> = vec![(r[s], Class::Long)];
            elements.extend(r[s + 1..s + 6].iter().map(|&w| (w, Class::Narrow)));
            for (k, &d) in digits.iter().enumerate() {
                matrix_digit(r, s + 6 + k * 6, d, &mut elements);
            }
            elements.push((r[at], Class::Long));
            elements.extend(r[at + 1..at + 5].iter().map(|&w| (w, Class::Narrow)));
            if let Some(read) = finish(r, s, at + 5, &elements, &digits, Format::Matrix25) {
                return Some(read);
            }
        }
        if at + 6 > r.len() {
            return None;
        }
        if !digits.is_empty() {
            unit *= growth(r, at, 6);
        }
        digits.push(read_matrix_digit(r, at, unit, spread)?);
        at += 6;
    }
    *limited |= at + 5 <= r.len();
    None
}

/// Datalogic 2 of 5 runs starting at bar `s`; `r[s - 1]` must be the left quiet zone.
/// Its guards and digits are the shortest of the family, so a read needs at least
/// [`DATALOGIC_DIGITS`] digits.
pub(crate) fn datalogic(r: &[f32], s: usize, limited: &mut bool) -> Option<Read> {
    if s == 0 || s + 4 + 6 * DATALOGIC_DIGITS + 3 > r.len() {
        return None;
    }
    // Start: two narrow bars and their spaces. Ink spread is measured on them.
    let mut unit = r[s..s + 4].iter().sum::<f32>() / 4.;
    let spread = (f32::midpoint(r[s], r[s + 2]) - f32::midpoint(r[s + 1], r[s + 3])) / 2.;
    let corrected = |i: usize| r[s + i] + if i.is_multiple_of(2) { -spread } else { spread };
    if spread.abs() > unit * 0.5 || (0..4).any(|i| (corrected(i) - unit).abs() > unit * 0.4) {
        return None;
    }
    let mut digits = Vec::new();
    let mut at = s + 4;
    while digits.len() < 64 {
        // The stop (wide bar, narrow space, narrow bar) is followed by the quiet zone.
        if digits.len() >= DATALOGIC_DIGITS
            && side_quiet(after(r, at + 3), unit, 2.5)
            && r[at] > unit * 1.5
        {
            let r = &level_cells(r, s + 4, 6, digits.len());
            let mut elements: Vec<(f32, Class)> =
                r[s..s + 4].iter().map(|&w| (w, Class::Narrow)).collect();
            for (k, &d) in digits.iter().enumerate() {
                matrix_digit(r, s + 4 + k * 6, d, &mut elements);
            }
            elements.extend([
                (r[at], Class::Wide),
                (r[at + 1], Class::Narrow),
                (r[at + 2], Class::Narrow),
            ]);
            if let Some(read) = finish(r, s, at + 3, &elements, &digits, Format::Datalogic25) {
                return Some(read);
            }
        }
        if at + 6 > r.len() {
            return None;
        }
        if !digits.is_empty() {
            unit *= growth(r, at, 6);
        }
        digits.push(read_matrix_digit(r, at, unit, spread)?);
        at += 6;
    }
    *limited |= at + 3 <= r.len();
    None
}

/// The fewest digits of a Datalogic 2 of 5 read.
const DATALOGIC_DIGITS: usize = 2;

/// The digit of the six runs from bar `at`: bar, space, bar, space, bar (two of
/// them wide) and a narrow space.
fn read_matrix_digit(r: &[f32], at: usize, unit: f32, spread: f32) -> Option<u8> {
    let elements: [f32; 5] =
        std::array::from_fn(|i| r[at + i] + if i % 2 == 0 { -spread } else { spread });
    let (pattern, _) = wide_bits(&elements, 5, 2)?;
    if r[at + 5] > unit * 1.8 {
        return None;
    }
    digit(pattern)
}

/// Append the model elements of digit `d`, whose six runs start at bar `first`.
fn matrix_digit(r: &[f32], first: usize, d: u8, elements: &mut Vec<(f32, Class)>) {
    for i in 0..5 {
        let wide = ITF_DIGITS[usize::from(d)] & (16 >> i) != 0;
        elements.push((r[first + i], if wide { Class::Wide } else { Class::Narrow }));
    }
    elements.push((r[first + 5], Class::Narrow));
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::Format;
    use crate::multiformat::linear::{
        DATALOGIC25, IATA25, INDUSTRIAL25, ITF, ITF_DIGITS, MATRIX25, decode,
    };

    const ALL: [Format; 3] = [Format::Iata25, Format::Matrix25, Format::Datalogic25];

    /// Module widths of a symbol, bars first, without quiet zones.
    fn modules(text: &str, mask: u64) -> Vec<u8> {
        let (matrix, long) = (mask != IATA25, mask == MATRIX25);
        let digits = text.bytes().map(|b| usize::from(b - b'0'));
        let element = |d: usize, i: usize| if ITF_DIGITS[d] & (16 >> i) != 0 { 3 } else { 1 };
        let mut out: Vec<u8> = if long {
            vec![4, 1, 1, 1, 1, 1]
        } else {
            vec![1, 1, 1, 1]
        };
        for d in digits {
            for i in 0..5 {
                out.push(element(d, i));
                if !matrix {
                    out.push(1);
                }
            }
            if matrix {
                out.push(1);
            }
        }
        out.extend::<&[u8]>(if long { &[4, 1, 1, 1, 1] } else { &[3, 1, 1] });
        out
    }

    pub(crate) fn runs(text: &str, mask: u64, module: f32, spread: f32) -> Vec<f32> {
        let mut out = vec![12. * module];
        for (i, &w) in modules(text, mask).iter().enumerate() {
            let s = if i % 2 == 0 { spread } else { -spread };
            out.push(f32::from(w) * module + s);
        }
        out.push(12. * module);
        out
    }

    #[test]
    fn reads_zint_runs() {
        // Zint 2.16 `-b 4 -d 4711`, `-b 2 -d 4711` and `-b 6 -d 12`.
        assert_eq!(
            modules("4711", IATA25),
            [
                1, 1, 1, 1, 1, 1, 1, 1, 3, 1, 1, 1, 3, 1, 1, 1, 1, 1, 1, 1, 3, 1, 3, 1, 3, 1, 1, 1,
                1, 1, 1, 1, 3, 1, 3, 1, 1, 1, 1, 1, 1, 1, 3, 1, 3, 1, 1
            ]
        );
        assert_eq!(
            modules("4711", MATRIX25),
            [
                4, 1, 1, 1, 1, 1, 1, 1, 3, 1, 3, 1, 1, 1, 1, 3, 3, 1, 3, 1, 1, 1, 3, 1, 3, 1, 1, 1,
                3, 1, 4, 1, 1, 1, 1
            ]
        );
        assert_eq!(
            modules("12", DATALOGIC25),
            [1, 1, 1, 1, 3, 1, 1, 1, 3, 1, 1, 3, 1, 1, 3, 1, 3, 1, 1]
        );
    }

    #[test]
    fn reads_each_variant_only_when_selected() {
        for (text, module, spread) in [
            ("12", 2., 0.),
            ("47110", 2.5, 0.4),
            ("0099887766554433", 1.6, -0.3),
        ] {
            for format in ALL {
                let mask = format as u64;
                let symbol = runs(text, mask, module, spread);
                let reads = decode(&symbol, false, mask);
                assert_eq!(reads.len(), 1, "{format} {text}");
                assert_eq!((reads[0].format, reads[0].text.as_str()), (format, text));
                let others = ALL.iter().fold(INDUSTRIAL25 | ITF, |m, &v| m | v as u64) & !mask;
                assert!(decode(&symbol, false, others).is_empty(), "{format} {text}");
                assert!(decode(&symbol, false, 511 & !ITF).is_empty());
                let mut cut = symbol.clone();
                cut[0] = 3.;
                assert!(decode(&cut, false, mask).is_empty(), "{format} cut {text}");
            }
        }
    }

    #[test]
    fn reads_labels_trimmed_close_on_a_dark_ground() {
        for format in [Format::Iata25, Format::Datalogic25] {
            let mask = format as u64;
            let symbol = runs("47110", mask, 2., 0.2);
            let inner = &symbol[1..symbol.len() - 1];
            // Three light modules, then the dark ground beyond the label.
            let mut label = vec![30., 20., 6.];
            label.extend_from_slice(inner);
            label.extend([6., 20., 30.]);
            let reads = decode(&label, false, mask);
            assert_eq!(reads.len(), 1, "{format}");
            assert_eq!(reads[0].text, "47110");
            // A bar beyond three light modules may be part of the symbol.
            label[1] = 6.;
            assert!(decode(&label, false, mask).is_empty(), "{format}");
        }
    }

    #[test]
    fn a_label_is_trimmed_evenly_and_a_cover_ends_at_any_space() {
        for format in [Format::Matrix25, Format::Datalogic25] {
            let mask = format as u64;
            let symbol = runs("47110815", mask, 2., 0.2);
            let inner = &symbol[1..symbol.len() - 1];
            // Light runs beside the symbol, before dark ground.
            let count = |left: f32, right: f32| {
                let label = [&[30., 20., left], inner, &[right, 20., 30.]].concat();
                decode(&label, false, mask).len()
            };
            assert_eq!(count(3., 4.), 1, "{format}");
            assert_eq!(count(2., 4.8), 0, "{format}");
        }
    }

    #[test]
    fn rejects_noise() {
        let mut state = 0x25_u32;
        for _ in 0..20_000 {
            let mut runs = vec![40.];
            runs.extend((0..61).map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                2. + f32::from(state.to_be_bytes()[0]) * 6. / 255.
            }));
            runs.push(40.);
            let d = decode(&runs, false, IATA25 | MATRIX25 | DATALOGIC25);
            assert!(d.is_empty(), "{d:?} {runs:?}");
        }
    }
}
