use super::{Code, Found, Symbology, read, width};
use crate::blur::phi;
use crate::numeric::{f32_usize, usize_f32};

const ALL: [Symbology; 11] = [
    Symbology::Code128,
    Symbology::Code93,
    Symbology::Code39,
    Symbology::Itf,
    Symbology::Codabar,
    Symbology::Msi,
    Symbology::Industrial25,
    Symbology::Iata25,
    Symbology::Matrix25,
    Symbology::Datalogic25,
    Symbology::Pharmacode,
];

/// Widths in modules of the elements of `text`, whose wide ones are `ratio` modules wide
/// where a symbology has such. Its first check character, or without one its first
/// character, is `wrong` too high.
fn printed(symbology: Symbology, text: &str, ratio: f32, wrong: usize) -> Vec<f32> {
    let of = |alphabet: &[u8]| -> Vec<usize> {
        let place = |c| alphabet.iter().position(|&a| a == c).unwrap();
        text.bytes().map(place).collect()
    };
    let digits = || text.bytes().map(|d| usize::from(d - b'0'));
    let (values, stop) = match symbology {
        Symbology::Code128 => {
            // Code set A for control characters, B otherwise.
            let set_a = text.bytes().any(|c| c < 32);
            let value = |c| usize::from(if c < 32 { c + 64 } else { c - 32 });
            let start = if set_a { 103 } else { 104 };
            let mut values = vec![start];
            values.extend(text.bytes().map(value));
            let sum: usize = values.iter().enumerate().map(|(i, v)| i.max(1) * v).sum();
            values.push((sum + wrong) % 103);
            (values, 0)
        }
        Symbology::Code93 => {
            let mut values = of(b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%");
            for (cap, offset) in [(20, wrong), (15, 0)] {
                let weighted = values.iter().rev().enumerate();
                let sum: usize = weighted.map(|(i, v)| v * (i % cap + 1)).sum();
                values.push((sum + offset) % 47);
            }
            values.insert(0, 47);
            (values, 0)
        }
        Symbology::Code39 => {
            let mut values = of(crate::linear::C39_ALPHABET);
            values.insert(0, 43);
            (values, 0)
        }
        Symbology::Codabar => {
            let mut values = of(crate::linear::CODA_ALPHABET);
            values.insert(0, 16);
            (values, 1)
        }
        Symbology::Itf => {
            let digits: Vec<usize> = digits().collect();
            let mut values: Vec<usize> = digits.chunks(2).map(|d| d[0] * 10 + d[1]).collect();
            values[0] += 100;
            (values, 0)
        }
        Symbology::Msi | Symbology::Iata25 | Symbology::Matrix25 | Symbology::Datalogic25 => {
            let mut values: Vec<usize> = digits().collect();
            values[0] += 10;
            (values, 0)
        }
        Symbology::Industrial25 => ([10].into_iter().chain(digits()).collect(), 0),
        Symbology::Pharmacode => {
            let bars = crate::pharmacode::bars(text.parse().unwrap());
            let bars: Vec<usize> = bars.into_iter().map(usize::from).collect();
            let (first, rest) = bars.split_at(3);
            let start = 2 + first.iter().fold(0, |v, bar| v * 2 + bar);
            let (&stop, rest) = rest.split_last().unwrap();
            ([start].iter().chain(rest).copied().collect(), stop)
        }
    };
    let code = Code::of(symbology);
    values
        .iter()
        .map(|&v| &code.patterns[v])
        .chain([&code.stops[stop]])
        .flatten()
        .map(|&element| width(&[element], ratio))
        .collect()
}

/// Gray levels of bars and spaces of `widths` modules, which are `pitch` samples wide and
/// blurred by `blur` modules, with a little ripple; and box ends just outside the symbol.
fn row(widths: &[f32], pitch: f32, blur: f32) -> (Vec<f32>, [f32; 2]) {
    let quiet = 12. * pitch;
    let mut edges = vec![quiet];
    for w in widths {
        edges.push(edges[edges.len() - 1] + w * pitch);
    }
    let end = edges[edges.len() - 1];
    let level = |i| {
        let x = usize_f32(i) + 0.5;
        let share = |edge: f32| phi((x - edge) / (blur * pitch));
        let (bars, _) = edges.as_chunks();
        let dark: f32 = bars.iter().map(|&[a, b]| share(a) - share(b)).sum();
        220. - 170. * dark + 6. * (usize_f32(i) * 2.3).sin()
    };
    let gray = (0..f32_usize((end + quiet).ceil())).map(level).collect();
    (gray, [quiet - 3., end + 3.])
}

/// Read `gray` and check the text, and the ends to a module.
fn check(symbology: Symbology, gray: &[f32], ends: [f32; 2], pitch: f32, text: &str) {
    let Found { read, ends: found } = read([symbology], gray, ends, 1.).expect(text);
    assert_eq!(read.text, text);
    for (found, end) in found.iter().zip(ends) {
        assert!(((found - end).abs() - 3.).abs() < pitch, "{found} {end}");
    }
}

#[test]
fn modules_near_one_pixel_and_wide_ones_read_in_both_directions() {
    for (symbology, text) in [
        (Symbology::Code128, "small 1px code"),
        (Symbology::Code128, "x7"),
        (Symbology::Code128, "\x04TAPIR\t128\x1f"),
        (Symbology::Code93, "CODE 93 1PX"),
        // Full ASCII text of 30 characters may take 60 symbol characters.
        (
            Symbology::Code93,
            "TAPIRSCAN-93 0123456789 READS LONG CODE 93 SYMBOLS/$+%.",
        ),
        (Symbology::Code39, "CODE 39 1PX"),
        (Symbology::Itf, "00987654321098"),
        (Symbology::Codabar, "40156:$/.+-9"),
        (Symbology::Msi, "0115203479866"),
        (Symbology::Industrial25, "4711082"),
        (Symbology::Iata25, "0471108223"),
        (Symbology::Matrix25, "47110822"),
        (Symbology::Datalogic25, "47110822"),
    ] {
        // The four narrow elements that IATA starts with leave the width of a module open
        // where they are blurred most.
        let skipped = usize::from(symbology == Symbology::Iata25);
        for (pitch, blur) in [(1., 0.8), (1.15, 0.7), (7.5, 0.9)]
            .into_iter()
            .skip(skipped)
        {
            let (mut gray, ends) = row(&printed(symbology, text, 2., 0), pitch, blur);
            check(symbology, &gray, ends, pitch, text);
            gray.reverse();
            // The end of the text comes first.
            let last = usize_f32(gray.len() - 1);
            let ends = ends.map(|end| last - end);
            let found = read([symbology], &gray, [ends[1], ends[0]], 1.).expect(text);
            assert_eq!(found.read.text, text);
            assert!((found.ends[0] - ends[0]).abs() < 3. + pitch);
        }
    }
}

#[test]
fn wide_elements_of_two_to_three_modules_read() {
    for (symbology, text) in [
        (Symbology::Code39, "TAPIR-39"),
        (Symbology::Itf, "12345678"),
        // Its last pair begins like the stop pattern.
        (Symbology::Itf, "12291190272282"),
        (Symbology::Codabar, "31117013206375"),
    ] {
        for ratio in [2., 2.25, 2.5, 2.75, 3.] {
            for (pitch, blur) in [(1., 0.8), (2.6, 1.)] {
                let (gray, ends) = row(&printed(symbology, text, ratio, 0), pitch, blur);
                check(symbology, &gray, ends, pitch, text);
            }
        }
    }
}

#[test]
fn characters_blurred_into_their_neighbours_read_as_a_whole() {
    for (symbology, text, blur) in [
        (Symbology::Code128, "small 1px code", 1.2),
        (Symbology::Code93, "TAPIR-93", 0.9),
    ] {
        let (gray, ends) = row(&printed(symbology, text, 0., 0), 2.2, blur);
        check(symbology, &gray, ends, 2.2, text);
    }
}

#[test]
fn margins_in_the_box_and_a_growing_module_do_not_matter() {
    let (gray, ends) = row(&printed(Symbology::Codabar, "52601815", 2., 0), 2.6, 1.);
    let found = read(
        [Symbology::Codabar],
        &gray,
        [ends[0] - 20., ends[1] + 20.],
        0.5,
    );
    assert_eq!(found.expect("margins").read.text, "52601815");
    // From 2.4 to 3.6 samples, as on a surface that turns away.
    let (gray, ends) = row(&printed(Symbology::Code128, "Tapir-128", 0., 0), 3., 0.6);
    let last = usize_f32(gray.len() - 1);
    let turned = |x: f32| x * (1.2 - 0.2 * x / last);
    let gray: Vec<f32> = (0..gray.len())
        .map(|i| crate::blur::interpolate(&gray, turned(usize_f32(i))))
        .collect();
    let back = |x: f32| last * (3. - (9. - 5. * x / last).sqrt());
    let found = read([Symbology::Code128], &gray, ends.map(back), 1.);
    assert_eq!(found.expect("growing").read.text, "Tapir-128");
}

#[test]
fn symbols_under_glare_or_shading_read() {
    // Glare lightens the bars near one end above the paper elsewhere, and shading
    // darkens the spaces near the other end below the bars elsewhere.
    for (symbology, text) in [
        (Symbology::Code128, "Tapir-128"),
        (Symbology::Code39, "TAPIR-39"),
        (Symbology::Itf, "12345678"),
        (Symbology::Codabar, "31117013206375"),
    ] {
        let (gray, ends) = row(&printed(symbology, text, 2., 0), 2.4, 0.6);
        let last = usize_f32(gray.len() - 1);
        let lit = |light: &dyn Fn(f32, f32) -> f32| -> Vec<f32> {
            let shares = (0..gray.len()).map(|i| usize_f32(i) / last);
            gray.iter()
                .zip(shares)
                .map(|(&v, x)| light(v, x).min(255.))
                .collect()
        };
        let glare = lit(&|v, x| v + 80. * (-((x - 0.8) / 0.18).powi(2)).exp());
        let shade = lit(&|v, x| v * (1. - 0.6 * x));
        check(symbology, &glare, ends, 2.4, text);
        check(symbology, &shade, ends, 2.4, text);
    }
}

#[test]
fn a_wrong_check_another_symbology_or_a_blank_reads_nothing() {
    for blur in [0.7, 1.1] {
        for symbology in [Symbology::Code128, Symbology::Code93] {
            let (gray, ends) = row(&printed(symbology, "TAPIR", 0., 1), 1.15, blur);
            assert!(read([symbology], &gray, ends, 1.).is_none());
        }
        for (written, text) in ALL
            .into_iter()
            .zip(["TAPIR", "TAPIR", "TAPIR", "13572468", "123-456", "4071529"])
        {
            let (gray, ends) = row(&printed(written, text, 2., 0), 1.15, blur);
            for other in ALL.into_iter().filter(|&s| s != written) {
                let found = read([other], &gray, ends, 1.);
                assert!(found.is_none(), "{written:?} as {other:?}");
            }
            assert!(read(ALL, &vec![200.; gray.len()], ends, 1.).is_none());
        }
    }
}

#[test]
fn short_symbols_without_a_check_must_be_clear() {
    for (symbology, text) in [
        (Symbology::Code39, "TAP"),
        (Symbology::Itf, "1234"),
        (Symbology::Codabar, "123"),
        (Symbology::Msi, "123"),
    ] {
        let widths = printed(symbology, text, 2., 0);
        let (mut gray, ends) = row(&widths, 2.5, 0.5);
        check(symbology, &gray, ends, 2.5, text);
        // A gray band in a quiet zone, as other print next to a part of a symbol leaves.
        let band = f32_usize(ends[1])..f32_usize(ends[1] + 5.);
        gray[band].iter_mut().for_each(|v| *v -= 90.);
        assert!(read([symbology], &gray, ends, 1.).is_none(), "{text}");
        let (gray, ends) = row(&widths, 2.5, 1.3);
        assert!(read([symbology], &gray, ends, 1.).is_none(), "{text}");
    }
}

#[test]
fn pharmacode_reads_when_small_or_near_other_print() {
    let bars = |text: &str| crate::pharmacode::bars(text.parse().unwrap());
    let read = |gray: &[f32], ends| {
        let found = read([Symbology::Pharmacode], gray, ends, 1.)?;
        let mut bars = bars(&found.read.text);
        if found.ends[0] > found.ends[1] {
            bars.reverse();
        }
        Some(bars)
    };
    for (text, pitch, blur) in [("76767", 1.1, 0.6), ("5039", 2.4, 0.8), ("112", 3., 0.4)] {
        let widths = printed(Symbology::Pharmacode, text, 0., 0);
        let (mut gray, ends) = row(&widths, pitch, blur);
        assert_eq!(read(&gray, ends), Some(bars(text)));
        // A dark surface that begins four modules after the last bar.
        gray[f32_usize(ends[1] - 3. + 4. * pitch)..].fill(60.);
        assert_eq!(read(&gray, ends).is_some(), bars(text).len() > 7, "{text}");
    }
    // Bars of one width, and too few of them.
    for text in ["127", "254", "9"] {
        let bars = bars(text).into_iter();
        let widths: Vec<f32> = bars
            .flat_map(|wide| [if wide { 3. } else { 1. }, 2.])
            .collect();
        let (gray, ends) = row(&widths[..widths.len() - 1], 3., 0.4);
        assert_eq!(read(&gray, ends), None);
    }
}
