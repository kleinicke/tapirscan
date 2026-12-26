use super::{Code, Follower, Found, Path, Row, Side, Symbology, surest, whole::Whole, width};
use crate::multiformat::blur::phi;
use crate::multiformat::numeric::{f32_usize, usize_f32};
use std::cell::OnceCell;

const ALL: [Symbology; 13] = [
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
    Symbology::Code11,
    Symbology::Telepen,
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
            let alphabet = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";
            let place = |c| alphabet.iter().position(|&a| a == c).unwrap();
            // Control characters are a shift character and a letter.
            let characters = |c: u8| match c {
                ..32 => vec![43, usize::from(c) + 9],
                _ => vec![place(c)],
            };
            let mut values: Vec<usize> = text.bytes().flat_map(characters).collect();
            for (cap, offset) in [(20, wrong), (15, 0)] {
                let weighted = values.iter().rev().enumerate();
                let sum: usize = weighted.map(|(i, v)| v * (i % cap + 1)).sum();
                values.push((sum + offset) % 47);
            }
            values.insert(0, 47);
            (values, 0)
        }
        Symbology::Code39 => {
            let mut values = of(crate::multiformat::linear::C39_ALPHABET);
            values.insert(0, 43);
            (values, 0)
        }
        Symbology::Codabar => {
            let mut values = of(crate::multiformat::linear::CODA_ALPHABET);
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
            let bars = crate::multiformat::pharmacode::bars(text.parse().unwrap());
            let bars: Vec<usize> = bars.into_iter().map(usize::from).collect();
            let (first, rest) = bars.split_at(3);
            let start = 2 + first.iter().fold(0, |v, bar| v * 2 + bar);
            let (&stop, rest) = rest.split_last().unwrap();
            ([start].iter().chain(rest).copied().collect(), stop)
        }
        Symbology::Code11 => {
            let mut values = of(b"0123456789-");
            values.insert(0, 11);
            (values, 0)
        }
        Symbology::Telepen => {
            let mut values: Vec<usize> = text.bytes().map(usize::from).collect();
            let sum = values.iter().sum::<usize>() + wrong;
            values.push((127 - sum % 127) % 127);
            values.insert(0, 128);
            (values, 0)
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

/// A row of darkness with its box ends.
fn side(dark: Vec<f32>, ends: [f32; 2]) -> Side {
    Side {
        row: Row::new(dark.clone()),
        ground: Row::new(dark),
        inner: ends,
        widths: [2., 6.],
        reversed: false,
        narrow: OnceCell::new(),
    }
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

/// Read `gray` with modules of any width.
fn read<const N: usize>(
    symbologies: [Symbology; N],
    gray: &[f32],
    ends: [f32; 2],
    px_per_sample: f32,
) -> Option<Found> {
    super::read(symbologies, gray, ends, px_per_sample, [0., f32::INFINITY])
}

/// Read `gray` and check the text, and the ends to a module.
fn check(symbology: Symbology, gray: &[f32], ends: [f32; 2], pitch: f32, text: &str) {
    let found = read([symbology], gray, ends, 1.).expect(text);
    let (read, found) = (found.read, found.ends);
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
        (Symbology::Code93, "TAPIR\t93\x1a"),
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
        // With one check digit and with two.
        (Symbology::Code11, "123-455"),
        (Symbology::Code11, "9-2160-44-7805-1234595"),
        (Symbology::Telepen, "Tapir 1px"),
    ] {
        for (pitch, blur) in [(1., 0.8), (1.15, 0.7), (7.5, 0.9)] {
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
        (Symbology::Msi, "4071529"),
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
        (Symbology::Code93, "TAPIR-93", 1.2),
        (Symbology::Codabar, "31117013206375", 1.2),
        (Symbology::Msi, "5025837237", 1.1),
    ] {
        let (gray, ends) = row(&printed(symbology, text, 2., 0), 2.2, blur);
        check(symbology, &gray, ends, 2.2, text);
    }
}

#[test]
fn sharp_symbols_read() {
    for (symbology, text) in [
        (Symbology::Code128, "Tapir-128"),
        (Symbology::Code93, "TAPIR-93"),
        (Symbology::Code39, "X9FIWQ6E4"),
        (Symbology::Itf, "143980490277"),
        (Symbology::Codabar, "31117013206375"),
        (Symbology::Msi, "5025837237"),
        (Symbology::Industrial25, "4711082"),
        (Symbology::Iata25, "0471108223"),
    ] {
        for ratio in [2., 3.] {
            for pitch in [3., 6.] {
                let (gray, ends) = row(&printed(symbology, text, ratio, 0), pitch, 0.2);
                check(symbology, &gray, ends, pitch, text);
            }
        }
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
        .map(|i| crate::multiformat::blur::interpolate(&gray, turned(usize_f32(i))))
        .collect();
    let back = |x: f32| last * (3. - (9. - 5. * x / last).sqrt());
    let found = read([Symbology::Code128], &gray, ends.map(back), 1.);
    assert_eq!(found.expect("growing").read.text, "Tapir-128");
}

#[test]
fn a_symbol_reads_only_with_the_module_widths_asked_for() {
    for (symbology, text) in [
        (Symbology::Code128, "Tapir-128"),
        (Symbology::Iata25, "6402913"),
        (Symbology::Pharmacode, "76767"),
    ] {
        let (gray, ends) = row(&printed(symbology, text, 2.5, 0), 3., 0.6);
        let read = |widths| super::read([symbology], &gray, ends, 1., widths);
        assert_eq!(read([2., 6.]).expect(text).read.text, text);
        assert!(read([4.5, 12.]).is_none(), "{text}");
        assert!(read([0.5, 2.]).is_none(), "{text}");
    }
}

#[test]
fn bars_that_only_resemble_characters_are_not_followed() {
    let symbol = printed(Symbology::Code128, "Tapir-128", 0., 0);
    let followed = |change: f32| {
        // Between the start and the stop the bars are too wide and too narrow in turn.
        let mut widths = symbol.clone();
        let last = widths.len() - 7;
        for (i, pair) in widths[6..last]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .enumerate()
        {
            let change = if i % 2 == 0 { change } else { -change };
            pair[0] += change;
            pair[1] -= change;
        }
        let (gray, ends) = row(&widths, 3., 0.6);
        let dark: Vec<f32> = gray.iter().map(|v| 255. - v).collect();
        let side = side(dark, ends);
        let mut follower = Follower {
            code: Code::of(Symbology::Code128),
            row: &side.row,
            faint: 64.,
            level: 0,
            seen: Vec::new(),
            shared: Vec::new(),
        };
        let mut found = Vec::new();
        for start in follower.starts(&side) {
            follower.follow(start, &mut found);
        }
        !found.is_empty()
    };
    assert!(followed(0.2));
    assert!(!followed(0.4));
}

#[test]
fn a_symbol_after_other_print_in_the_box_reads() {
    for (symbology, text) in [
        (Symbology::Code128, "Tapir-128"),
        (Symbology::Code93, "TAPIR-93"),
        (Symbology::Itf, "12345678"),
        (Symbology::Codabar, "31117013206375"),
        (Symbology::Msi, "4071529"),
    ] {
        // Before it in the box is a symbol that is not asked for.
        let (mut gray, before) = row(&printed(Symbology::Code39, "39", 2., 0), 2.6, 0.7);
        let (after, ends) = row(&printed(symbology, text, 2., 0), 2.6, 0.7);
        let ends = ends.map(|end| end + usize_f32(gray.len()));
        gray.extend(after);
        let found = read([symbology], &gray, [before[0], ends[1]], 1.).expect(text);
        assert_eq!(found.read.text, text);
        assert!((found.ends[0] - ends[0]).abs() < 6.);
    }
}

#[test]
fn a_start_further_on_in_the_box_needs_a_light_gap_before_it() {
    let (print, before) = row(&printed(Symbology::Code39, "39", 2., 0), 2.6, 0.5);
    let (symbol, ends) = row(&printed(Symbology::Code128, "Tapir-128", 0., 0), 2.6, 0.5);
    for (light, reads) in [(7., true), (4., false)] {
        // The rows without the quiet zones between them but for `light` modules.
        let cut = f32_usize((12. - light / 2.) * 2.6);
        let gray = [&print[..print.len() - cut], &symbol[cut..]].concat();
        let end = ends[1] + usize_f32(print.len()) - 2. * usize_f32(cut);
        let found = read([Symbology::Code128], &gray, [before[0], end], 1.);
        let text = found.map(|found| found.read.text);
        assert_eq!(text, reads.then(|| "Tapir-128".into()), "{light} modules");
    }
}

#[test]
fn a_box_over_a_part_of_a_symbol_reads_nothing() {
    for (symbology, text, ratio, pitch, blur, part) in [
        // Fits with much wider or narrower bars than drawn.
        (
            Symbology::Industrial25,
            "584250627",
            3.,
            1.6,
            0.8,
            [0.05, 0.65],
        ),
        (Symbology::Iata25, "4130401865", 3., 2.4, 0.8, [0.05, 0.7]),
        // Fits but for the bars beside it.
        (
            Symbology::Industrial25,
            "1132816155",
            2.5,
            2.4,
            0.8,
            [0., 0.75],
        ),
        (
            Symbology::Datalogic25,
            "447885638",
            3.,
            1.6,
            0.8,
            [0.2, 0.95],
        ),
        (Symbology::Msi, "997403613", 2., 1.2, 0.7, [0.3, 1.]),
        // Fits but for a character in place of the start.
        (Symbology::Codabar, "5673056900", 3., 1.2, 0.7, [0.2, 1.]),
        (
            Symbology::Datalogic25,
            "2147130589",
            2.5,
            1.2,
            0.7,
            [0.2, 1.],
        ),
        (Symbology::Itf, "476147", 3., 2.4, 0.8, [0.1, 0.9]),
    ] {
        let (gray, ends) = row(&printed(symbology, text, ratio, 0), pitch, blur);
        check(symbology, &gray, ends, pitch, text);
        let [from, to] = part.map(|share| ends[0] + share * (ends[1] - ends[0]));
        // The row goes on a little beyond the box.
        let margin = 0.15 * (to - from);
        let first = f32_usize((from - margin).max(0.));
        let last = f32_usize(to + margin).min(gray.len());
        let ends = [from, to].map(|end| end - usize_f32(first));
        let found = read([symbology], &gray[first..last], ends, 1.);
        let text = found.map(|found| found.read.text);
        assert_eq!(text, None, "{symbology:?}");
    }
}

#[test]
fn some_digits_of_an_msi_symbol_read_nothing() {
    let text = "997403613";
    for (ratio, pitch, blur) in [(2., 1.2, 0.8), (2.5, 2.4, 1.), (3., 2.4, 0.6)] {
        let widths = printed(Symbology::Msi, text, ratio, 0);
        let (gray, ends) = row(&widths, pitch, blur);
        // From the last bit of the first or second digit on, which looks like a start. The row
        // shows other digits before it, or ends there.
        for from in [8, 16] {
            let from = ends[0] + pitch * widths[..from].iter().sum::<f32>();
            for beyond in [1.25, 2., 9.] {
                let first = f32_usize(from - beyond * pitch);
                let part = [from, ends[1]].map(|end| end - usize_f32(first));
                let found = read([Symbology::Msi], &gray[first..], part, 1.);
                let text = found.map(|found| found.read.text);
                assert_eq!(text, None, "{ratio} {beyond}");
            }
        }
    }
}

#[test]
fn a_faint_bar_beside_some_digits_of_an_msi_symbol_shows_the_rest() {
    let widths = printed(Symbology::Msi, "997403613", 2., 0);
    let (mut gray, ends) = row(&widths, 2.4, 0.6);
    // Glare leaves half of the bars before the last bit of the first digit.
    let from = ends[0] + 2.4 * widths[..8].iter().sum::<f32>();
    for level in &mut gray[..f32_usize(from)] {
        *level += 0.5 * (220. - *level);
    }
    let found = read([Symbology::Msi], &gray, [from, ends[1]], 1.);
    assert_eq!(found.map(|found| found.read.text), None);
}

#[test]
fn even_stripes_must_be_clear_to_read_as_msi() {
    for (text, blur, reads) in [
        ("55555555", 0.6, true),
        ("55555555", 1.1, false),
        ("55525555", 1.1, true),
    ] {
        let (gray, ends) = row(&printed(Symbology::Msi, text, 2., 0), 2.4, blur);
        let found = read([Symbology::Msi], &gray, ends, 1.).map(|found| found.read.text);
        assert_eq!(found.as_deref(), reads.then_some(text), "{blur}");
    }
}

#[test]
fn an_uneven_itf_symbol_with_thin_bars_reads_with_a_check_digit() {
    for (text, reads) in [("00062639369651", true), ("00062639369655", false)] {
        let mut widths = printed(Symbology::Itf, text, 2.7, 0);
        for (i, width) in widths.iter_mut().enumerate() {
            *width += if i % 2 == 0 { -0.34 } else { 0.34 };
        }
        let (mut gray, ends) = row(&widths, 1.6, 0.6);
        for (i, level) in gray.iter_mut().enumerate() {
            *level += 20. * (usize_f32(i) * 1.7).sin();
        }
        let found = read([Symbology::Itf], &gray, ends, 1.).map(|found| found.read.text);
        assert_eq!(found.as_deref(), reads.then_some(text));
    }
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
fn an_edge_of_glare_within_a_symbol_with_a_check_does_not_matter() {
    for (symbology, text) in [
        (Symbology::Code128, "Tapir-128"),
        (Symbology::Code93, "TAPIR-93"),
        (Symbology::Telepen, "Tapir"),
    ] {
        let (mut gray, ends) = row(&printed(symbology, text, 0., 0), 2.4, 0.6);
        let last = usize_f32(gray.len() - 1);
        for (i, level) in gray.iter_mut().enumerate() {
            let edge = |at: f32| phi((usize_f32(i) / last - at) / 0.01);
            *level = (*level + 80. * (edge(0.25) - edge(0.5))).min(255.);
        }
        check(symbology, &gray, ends, 2.4, text);
    }
}

#[test]
fn a_blurred_bar_beside_some_digits_shows_the_rest() {
    for (symbology, text, ratio, pitch, blur, from) in [
        (Symbology::Itf, "33181421715916156316", 2., 2., 1., 0.25),
        (Symbology::Itf, "73617689107583044886", 2., 1.6, 1., 0.25),
        (
            Symbology::Datalogic25,
            "90308225878924780626",
            3.,
            1.6,
            1.,
            0.45,
        ),
        (
            Symbology::Datalogic25,
            "33551628254992299193",
            3.,
            2.,
            1.,
            0.1,
        ),
    ] {
        let (mut gray, ends) = row(&printed(symbology, text, ratio, 0), pitch, blur);
        // Glare takes a third of the contrast before the part in the box.
        let from = ends[0] + from * (ends[1] - ends[0]);
        for level in &mut gray[..f32_usize(from)] {
            *level += 0.3 * (220. - *level);
        }
        let found = read([symbology], &gray, [from, ends[1]], 1.).map(|found| found.read.text);
        assert!(
            found.is_none() || found.as_deref() == Some(text),
            "{found:?}"
        );
    }
}

#[test]
fn darker_paper_beside_a_blurred_symbol_is_no_bar() {
    let (text, pitch) = ("33181421715916156316", 2.);
    let (mut gray, ends) = row(&printed(Symbology::Itf, text, 3., 0), pitch, 1.2);
    // The paper darkens within a module, two modules from the bars.
    for (i, level) in gray.iter_mut().enumerate() {
        let i = usize_f32(i);
        let outside = (ends[0] + 3. - i).max(i - ends[1] + 3.) / pitch;
        *level -= 30. * (outside - 1.).clamp(0., 1.);
    }
    check(Symbology::Itf, &gray, ends, pitch, text);
}

#[test]
fn a_scratch_that_makes_another_character_reads_nothing() {
    for (symbology, text, ratio, scratch, lighter) in [
        (Symbology::Code39, "TAPIR-39", 2.5, 297..313, 140.),
        (Symbology::Codabar, "31117013206375", 2.5, 138..144, 150.),
        (Symbology::Codabar, "31117013206375", 2.5, 214..225, 80.),
        (Symbology::Msi, "40715293", 2., 141..153, 60.),
    ] {
        let (mut gray, ends) = row(&printed(symbology, text, ratio, 0), 2.4, 0.7);
        check(symbology, &gray, ends, 2.4, text);
        for level in &mut gray[scratch] {
            *level = (*level + lighter).min(255.);
        }
        let found = read([symbology], &gray, ends, 1.).map(|found| found.read.text);
        assert_eq!(found, None);
    }
}

/// Scratches after which another character fits a little better than the printed one.
#[test]
fn the_check_character_corrects_one_character() {
    let (gray, ends) = row(&printed(Symbology::Code128, "TAPIRSCAN", 0., 0), 2.4, 0.6);
    let scratched = |samples: &[usize]| {
        let mut gray = gray.clone();
        for &at in samples {
            gray[at] = 50.;
        }
        read([Symbology::Code128], &gray, ends, 1.).map(|found| found.read.text)
    };
    assert_eq!(scratched(&[175, 176]).as_deref(), Some("TAPIRSCAN"));
    assert_eq!(scratched(&[190, 191, 192]).as_deref(), Some("TAPIRSCAN"));
    assert_eq!(scratched(&[175, 176, 190, 191, 192]), None);
}

#[test]
fn a_covered_character_follows_from_the_check() {
    for (symbology, modules) in [
        (Symbology::Code128, 11.),
        (Symbology::Code93, 9.),
        (Symbology::Telepen, 16.),
    ] {
        let repaired = symbology != Symbology::Telepen;
        let (text, pitch) = ("TAPIRSCAN", 2.4);
        let (gray, ends) = row(&printed(symbology, text, 3., 0), pitch, 0.6);
        for level in [50., 220.] {
            let covered = |characters: &[f32], left| {
                let mut gray = gray.clone();
                for character in characters {
                    let at = |module| f32_usize((12. + character * modules + module) * pitch);
                    gray[at(1.)..at(modules - left)].fill(level);
                }
                read([symbology], &gray, ends, 1.)
            };
            for character in [3., 6., 10.] {
                let found = covered(&[character], 5.).map(|found| found.read.text);
                assert_eq!(found.as_deref(), repaired.then_some(text));
            }
            assert!(covered(&[2., 6.], 5.).is_none(), "{symbology:?}");
            // Where nothing of it shows, only the second check of Code 93 tells it.
            let read = covered(&[6.], 0.).is_some();
            assert_eq!(read, symbology == Symbology::Code93);
        }
    }
}

#[test]
fn a_read_without_a_repaired_character_comes_first() {
    let found = |text, repaired| {
        let (gray, ends) = row(&printed(Symbology::Code128, text, 0., 0), 3., 0.6);
        let found = read([Symbology::Code128], &gray, ends, 1.).expect(text);
        Found { repaired, ..found }
    };
    let text = |reads| surest(reads).map(|found: Found| found.read.text);
    let [first, second] = ["FIRST", "SECOND"].map(|text| found(text, true));
    assert_eq!(text(vec![first, second]).as_deref(), Some("FIRST"));
    let reads = vec![found("FIRST", true), found("SECOND", false)];
    assert_eq!(text(reads).as_deref(), Some("SECOND"));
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
fn code_11_without_a_check_digit_reads_nothing() {
    // With another character over the blank paper, or cut up otherwise, these pass a check.
    for text in [
        "41780",
        "74598",
        "84639",
        "2686",
        "188570",
        "072043",
        "9632459",
        "62004631",
        "1838668",
        "22126",
        "2304047",
        "557222347",
    ] {
        for (ratio, pitch, blur) in [(2.2, 1.8, 0.7), (2.5, 3.2, 0.5), (3., 2.6, 0.9)] {
            let widths = printed(Symbology::Code11, text, ratio, 0);
            let (gray, ends) = row(&widths, pitch, blur);
            let found = read([Symbology::Code11], &gray, ends, 1.);
            assert!(found.is_none(), "{text} {ratio} {:?}", found.unwrap().read);
        }
    }
}

#[test]
fn the_outer_bars_show_on_print_alone() {
    let code = Code::of(Symbology::Code11);
    let (ratio, pitch, blur) = (2.8, 3.4, 0.8);
    let (gray, ends) = row(&printed(Symbology::Code11, "072043", ratio, 0), pitch, blur);
    let mut dark: Vec<f32> = gray.iter().map(|v| 255. - v).collect();
    dark.resize(dark.len() + f32_usize(20. * pitch), 35.);
    let side = side(dark, ends);
    // The stop pattern taken for a dash, and two characters that pass the checks with it but
    // lie on blank paper.
    for (values, shows) in [
        (vec![11, 0, 7, 2, 0, 4, 3], true),
        (vec![11, 0, 7, 2, 0, 4, 3, 10, 3], false),
    ] {
        let mut places = vec![ends[0] + 3.];
        let patterns = values.iter().map(|&v: &usize| &code.patterns[v]);
        for pattern in patterns.chain([&code.stops[0]]) {
            places.push(places[places.len() - 1] + width(pattern, ratio) * pitch);
        }
        let path = Path {
            cost: 0.,
            values,
            stop: 0,
            places,
            ratio,
            sigma: blur,
            gap: 0.,
        };
        let contrast = Whole::new(code, &side, &path).unwrap().ends().contrast;
        assert!(if shows {
            contrast > 0.8
        } else {
            contrast < 0.1
        });
    }
}

#[test]
fn code_11_with_a_covered_stop_reads_nothing() {
    // The last check digit is a dash, which the stop pattern starts like.
    for text in [
        "38422-",
        "856486-",
        "10773-",
        "82650-",
        "503249-",
        "27658596-",
    ] {
        for (ratio, pitch, blur) in [(2.1, 1.6, 0.8), (2.5, 2., 0.7), (3., 1.4, 0.6)] {
            let widths = printed(Symbology::Code11, text, ratio, 0);
            let (gray, ends) = row(&widths, pitch, blur);
            check(Symbology::Code11, &gray, ends, pitch, text);
            let dash = widths.len() - 11;
            for shown in [3, 4] {
                // Something gray from the end of a bar or a space of the dash on.
                let modules: f32 = widths[..dash + shown].iter().sum();
                let cover = f32_usize(ends[0] + 3. + modules * pitch);
                for level in [120., 150., 180.] {
                    let mut gray = gray.clone();
                    gray[cover..].fill(level);
                    let found = read([Symbology::Code11], &gray, ends, 1.);
                    assert!(found.is_none(), "{text} {ratio} {shown} {level}");
                }
            }
        }
    }
}

#[test]
fn symbols_that_fade_or_are_covered_are_not_read_short() {
    /// The gray level of the paper, and that of a cover.
    const PAPER: f32 = 220.;
    const COVER: f32 = 150.;
    for (symbology, text, ratio, pitch, blur, shown, modules, level) in [
        // The print fades within twelve modules.
        (Symbology::Itf, "643717", 2.5, 1.8, 0.5, 0.65, 12., PAPER),
        (Symbology::Msi, "3555351943", 3., 2.6, 0.9, 0.6, 12., PAPER),
        (Symbology::Codabar, "457030", 2.5, 3.4, 0.9, 0.7, 12., PAPER),
        (
            Symbology::Iata25,
            "20158617",
            2.5,
            1.8,
            0.7,
            0.55,
            12.,
            PAPER,
        ),
        (Symbology::Matrix25, "0954", 2.5, 2.6, 0.7, 0.7, 12., PAPER),
        // Something gray lies on the rest.
        (Symbology::Iata25, "968711", 3., 1.8, 0.7, 0.7, 0.5, COVER),
        (Symbology::Itf, "4343597668", 3., 2.6, 0.9, 0.45, 0.5, COVER),
    ] {
        let widths = printed(symbology, text, ratio, 0);
        let (mut gray, ends) = row(&widths, pitch, blur);
        check(symbology, &gray, ends, pitch, text);
        let shown = ends[0] + 3. + shown * pitch * widths.iter().sum::<f32>();
        for (i, v) in gray.iter_mut().enumerate() {
            let share = (usize_f32(i) - shown) / (modules * pitch) + 0.5;
            *v += share.clamp(0., 1.) * (level - *v);
        }
        let found = read([symbology], &gray, ends, 1.);
        let found = found.map(|found| found.read.text);
        assert_eq!(found, None, "{symbology:?} {text}");
    }
}

#[test]
fn labels_cut_close_on_dark_ground_read() {
    /// Modules of paper beside the bars.
    const MARGIN: f32 = 2.5;
    /// Samples per module.
    const PITCH: f32 = 2.6;
    for (symbology, text) in [
        (Symbology::Code128, "TAPIR 128"),
        (Symbology::Code93, "TAPIR 93"),
        (Symbology::Code39, "TAPIR 39"),
        (Symbology::Matrix25, "47110822"),
        (Symbology::Telepen, "Tapir"),
    ] {
        let (mut gray, ends) = row(&printed(symbology, text, 2.5, 0), PITCH, 0.6);
        // The box ends lie three samples outside the bars.
        let paper = MARGIN * PITCH - 3.;
        gray[..f32_usize(ends[0] - paper)].fill(35.);
        gray[f32_usize(ends[1] + paper)..].fill(35.);
        let found = read([symbology], &gray, ends, 1.).map(|found| found.read.text);
        assert_eq!(found.as_deref(), Some(text), "{symbology:?}");
    }
}

#[test]
fn parts_of_symbols_beside_something_black_do_not_read() {
    for (symbology, text) in [
        (Symbology::Msi, "58757200017"),
        (Symbology::Codabar, "457030"),
        (Symbology::Industrial25, "4711082"),
        (Symbology::Pharmacode, "76767"),
        (Symbology::Pharmacode, "5039"),
    ] {
        // Seen from the front, and at an angle, where the modules get wider.
        for slope in [0., 0.4] {
            let mut widths = printed(symbology, text, 2.5, 0);
            let modules: f32 = widths.iter().sum();
            let mut place = 0.;
            for width in &mut widths {
                place += *width;
                *width *= 1. + slope * (place / modules - 0.5);
            }
            let (gray, ends) = row(&widths, 3., 0.5);
            assert!(read([symbology], &gray, ends, 1.).is_some());
            for cover in f32_usize(ends[0]) + 9..f32_usize(ends[1]) - 9 {
                let mut gray = gray.clone();
                gray[cover..].fill(35.);
                let found = read([symbology], &gray, ends, 1.).map(|found| found.read.text);
                assert_eq!(found, None, "{symbology:?} {text} {slope} {cover}");
            }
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
        (Symbology::Matrix25, "12"),
    ] {
        let widths = printed(symbology, text, 2., 0);
        let (mut gray, ends) = row(&widths, 2.5, 0.5);
        check(symbology, &gray, ends, 2.5, text);
        // A gray band in a quiet zone, as other print next to a part of a symbol leaves.
        let band = f32_usize(ends[1])..f32_usize(ends[1] + 5.);
        gray[band].iter_mut().for_each(|v| *v -= 90.);
        assert!(read([symbology], &gray, ends, 1.).is_none(), "{text}");
        // The dark ground around a label.
        let (mut gray, ends) = row(&widths, 2.5, 0.5);
        gray[f32_usize(ends[1] + 5.)..].fill(60.);
        check(symbology, &gray, ends, 2.5, text);
        let (gray, ends) = row(&widths, 2.5, 1.3);
        assert!(read([symbology], &gray, ends, 1.).is_none(), "{text}");
    }
}

#[test]
fn pharmacode_reads_when_small_or_near_other_print() {
    let bars = |text: &str| crate::multiformat::pharmacode::bars(text.parse().unwrap());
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

#[test]
fn samples_are_those_at_single_places() {
    let dark = (0..200).map(|i| usize_f32(i * 37 % 101)).collect();
    let row = Row::new(dark);
    // Also before the start and beyond the end of the row, and in whole and part blocks.
    for (level, from, step, n) in [(0, -4.3, 0.7, 40), (1, 90.2, 3.1, 39), (2, 150., 2.3, 41)] {
        let mut seen = vec![7.];
        row.sample(level, from, step, n, &mut seen);
        let at = |i| row.at(level, from + (usize_f32(i) + 0.5) * step);
        let single: Vec<f32> = [7.].into_iter().chain((0..n).map(at)).collect();
        assert_eq!(seen, single);
    }
}

#[test]
fn characters_far_apart_are_followed() {
    // Elements of a character with the gap after it.
    for (symbology, text, elements) in [
        (Symbology::Code39, "TAPIR-39", 10),
        (Symbology::Codabar, "31117013206375", 8),
        (Symbology::Code11, "123-455", 6),
    ] {
        for (gap, blur) in [(1.5, 0.7), (3., 0.4), (4.3, 0.7)] {
            let mut widths = printed(symbology, text, 2.5, 0);
            for gaps in widths.iter_mut().skip(elements - 1).step_by(elements) {
                *gaps += gap;
            }
            for pitch in [2., 5.] {
                let (gray, ends) = row(&widths, pitch, blur);
                check(symbology, &gray, ends, pitch, text);
            }
        }
    }
}
