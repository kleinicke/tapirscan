//! Korea Post: six digits and a modulo-10 check digit, 28 one-module bars in
//! all. Each digit is four bars on a four-module pitch whose gaps (1, 2 or 3
//! pitches) give the value; the digits are printed right to left, then the
//! check digit, as Zint draws them.
//!
//! Every digit read backwards is another digit, so a symbol could read in
//! both directions. The gap before each digit depends on the digit (it starts
//! after a lead-in of 0, 4 or 7 modules), which rules out most backward reads;
//! when a backward read still passes, the symbol is ambiguous and not read.
//!
//! The text is the six digits in their natural order and the check digit.

use crate::linear::{MIN_MODULE, Read};

/// Gaps between a digit's four bars, in four-module pitches.
const GAPS: [[u8; 3]; 10] = [
    [1, 1, 3],
    [1, 1, 1],
    [2, 1, 1],
    [3, 1, 1],
    [1, 2, 1],
    [2, 2, 1],
    [1, 3, 1],
    [1, 1, 2],
    [2, 1, 2],
    [1, 2, 2],
];

/// Modules before a digit's first bar.
const LEAD: [u8; 10] = [0, 7, 4, 0, 4, 0, 0, 4, 0, 0];

/// Runs of a symbol: 28 bars and the 27 spaces between them.
const RUNS: usize = 55;

/// The seven digits of the bar centers `centers` (in reading order), or
/// `None` unless they form a symbol with a valid check digit.
fn digits(centers: &[f32; 28], pitch: f32) -> Option<[u8; 7]> {
    let units = |a: usize| (centers[a + 1] - centers[a]) / pitch;
    let mut out = [0u8; 7];
    for (k, digit) in out.iter_mut().enumerate() {
        let gaps: [f32; 3] = std::array::from_fn(|i| units(4 * k + i));
        let value = GAPS.iter().position(|g| {
            g.iter()
                .zip(&gaps)
                .all(|(&g, &x)| (x - f32::from(g)).abs() < 0.25)
        })?;
        *digit = u8::try_from(value).ok()?;
        if k > 0 {
            // From the previous digit's last bar to this digit's first.
            let expected = 1. + f32::from(LEAD[value]) / 4.;
            if (units(4 * k - 1) - expected).abs() > 0.2 {
                return None;
            }
        }
    }
    let sum: u32 = out[..6].iter().map(|&d| u32::from(d)).sum();
    (u32::from(out[6]) == (10 - sum % 10) % 10).then_some(out)
}

/// Korea Post runs starting at bar `s`; `r[s - 1]` must be the left quiet zone.
pub(crate) fn decode(r: &[f32], s: usize) -> Option<Read> {
    let end = s + RUNS;
    if s == 0 || end >= r.len() {
        return None;
    }
    let runs = &r[s..end];
    let bar = runs.iter().step_by(2).sum::<f32>() / 28.;
    if bar < MIN_MODULE || runs.iter().step_by(2).any(|&b| (b - bar).abs() > bar * 0.6) {
        return None;
    }
    let mut position = 0f32;
    let centers: [f32; 28] = std::array::from_fn(|i| {
        if i > 0 {
            position += f32::midpoint(runs[2 * i - 2], runs[2 * i]) + runs[2 * i - 1];
        }
        position
    });
    // The smallest gap inside a digit is one pitch; refine on all of them.
    let inner = (0..7).flat_map(|k| (0..3).map(move |i| 4 * k + i));
    let first = inner
        .clone()
        .map(|a| centers[a + 1] - centers[a])
        .fold(f32::MAX, f32::min);
    let (sum, count) = inner.fold((0f32, 0f32), |(sum, count), a| {
        let gap = centers[a + 1] - centers[a];
        (sum + gap, count + (gap / first).round())
    });
    let pitch = sum / count;
    if pitch < bar * 2.5 || pitch > bar * 6. {
        return None;
    }
    if r[s - 1] < pitch * 3. || r[end] < pitch * 3. {
        return None;
    }
    let forward = digits(&centers, pitch)?;
    let last = centers[27];
    let backward: [f32; 28] = std::array::from_fn(|i| last - centers[27 - i]);
    if digits(&backward, pitch).is_some() {
        return None;
    }
    let text: String = forward[..6]
        .iter()
        .rev()
        .chain(&forward[6..])
        .map(|&d| char::from(b'0' + d))
        .collect();
    Some(Read {
        decoded: true,
        addon: None,
        format: "KoreaPost",
        text,
        start: s,
        end,
        error: 0.,
        codabar_start_stop: None,
        gs1: false,
        reader_initialization: false,
        linked: false,
    })
}

#[cfg(test)]
mod tests {
    use crate::linear::{KOREA_POST, decode as decode_runs};

    /// Bar/space widths per digit after Zint's `KoreaTable`, bar first.
    const WIDTHS: [&[u8]; 10] = [
        &[1, 3, 1, 3, 1, 5, 0, 6, 1, 3],
        &[0, 7, 1, 3, 1, 3, 1, 3, 1, 3],
        &[0, 4, 1, 7, 1, 3, 1, 3, 1, 3],
        &[1, 5, 0, 6, 1, 3, 1, 3, 1, 3],
        &[0, 4, 1, 3, 1, 7, 1, 3, 1, 3],
        &[1, 7, 1, 7, 1, 3, 1, 3],
        &[1, 3, 1, 5, 0, 6, 1, 3, 1, 3],
        &[0, 4, 1, 3, 1, 3, 1, 7, 1, 3],
        &[1, 7, 1, 3, 1, 7, 1, 3],
        &[1, 3, 1, 7, 1, 7, 1, 3],
    ];

    /// Modules of the symbol for six digits, as Zint draws them.
    pub(crate) fn modules(data: &str) -> Vec<bool> {
        let digits: Vec<u8> = data.bytes().map(|b| b - b'0').collect();
        let sum: u32 = digits.iter().map(|&d| u32::from(d)).sum();
        let check = u8::try_from((10 - sum % 10) % 10).unwrap();
        let mut out = Vec::new();
        for &d in digits.iter().rev().chain([check].iter()) {
            for (i, &w) in WIDTHS[usize::from(d)].iter().enumerate() {
                out.extend(std::iter::repeat_n(i % 2 == 0, usize::from(w)));
            }
        }
        out
    }

    fn runs(data: &str, module: f32, spread: f32) -> Vec<f32> {
        let modules = modules(data);
        let mut out = vec![16. * module];
        let mut last = false;
        for &m in &modules {
            if m == last {
                *out.last_mut().unwrap() += module;
            } else {
                out.push(module);
                last = m;
            }
        }
        *out.last_mut().unwrap() += 16. * module;
        for (i, w) in out.iter_mut().enumerate() {
            *w += if i % 2 == 1 { spread } else { -spread };
        }
        out
    }

    fn hex(bits: &[bool]) -> String {
        bits.chunks(8)
            .map(|c| {
                let byte = c
                    .iter()
                    .enumerate()
                    .fold(0u8, |b, (i, &x)| b | u8::from(x) << (7 - i));
                format!("{byte:02X}")
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn matches_zint_modules() {
        // zint -b 77 -d 123456 --dump
        assert_eq!(
            hex(&modules("123456")),
            "88 00 88 80 80 88 08 80 88 80 08 88 08 08 88 01 11 11 10 10 10"
        );
        // zint -b 77 -d 000000 --dump
        assert_eq!(
            hex(&modules("000000")),
            "88 80 08 88 80 08 88 80 08 88 80 08 88 80 08 88 80 08 88 80 08"
        );
    }

    #[test]
    fn reads_runs_only_when_selected() {
        for (data, text, module, spread) in [
            ("123456", "1234569", 2., 0.),
            ("000123", "0001234", 1.5, 0.3),
            ("987654", "9876541", 3., -0.4),
        ] {
            let symbol = runs(data, module, spread);
            let reads = decode_runs(&symbol, false, KOREA_POST);
            assert_eq!(reads.len(), 1, "{data}");
            assert_eq!(
                (reads[0].format, reads[0].text.as_str()),
                ("KoreaPost", text)
            );
            assert!(decode_runs(&symbol, false, !KOREA_POST).is_empty());
            let reversed: Vec<f32> = symbol.iter().rev().copied().collect();
            assert!(
                decode_runs(&reversed, false, KOREA_POST).is_empty(),
                "{data} reversed"
            );
        }
    }

    #[test]
    fn ambiguous_symbols_do_not_read() {
        // Digits with the same lead-in read backwards too; one of every ten
        // such symbols then also passes the check backwards.
        let mut forward = 0;
        for n in 0..1000 {
            let data = format!("{:06}", n * 997 % 1_000_000);
            let symbol = runs(&data, 2., 0.);
            let reads = decode_runs(&symbol, false, KOREA_POST);
            let reversed: Vec<f32> = symbol.iter().rev().copied().collect();
            let back = decode_runs(&reversed, false, KOREA_POST);
            assert!(back.is_empty() || reads.is_empty(), "{data}");
            forward += reads.len();
        }
        assert!(forward > 990, "{forward}");
    }

    #[test]
    fn rejects_noise() {
        let mut state = 0x77_u32;
        for _ in 0..20_000 {
            let mut runs = vec![40.];
            runs.extend((0..61).map(|i| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let x = f32::from(state.to_be_bytes()[0]);
                if i % 2 == 0 {
                    2. + x / 255.
                } else {
                    4. + x * 20. / 255.
                }
            }));
            runs.push(40.);
            let d = decode_runs(&runs, false, KOREA_POST);
            assert!(d.is_empty(), "{d:?}");
        }
    }
}
