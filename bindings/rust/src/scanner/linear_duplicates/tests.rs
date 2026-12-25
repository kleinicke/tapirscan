use super::*;
use crate::Format;

#[test]
fn continuous_bands_merge_but_separators_preserve_products() {
    let mut pixels = vec![255; 460 * 460];
    for y in 20..420 {
        for x in 60..252 {
            pixels[y * 460 + x] = if (x - 60) / 3 % 3 == 0 { 20 } else { 220 };
        }
    }
    let read = |lo, hi| {
        Read::ean13(
            [4, 0, 0, 6, 3, 8, 1, 3, 3, 3, 9, 3, 1],
            [[60., lo], [252., lo], [252., hi], [60., hi]],
            7,
        )
    };
    let reads = vec![read(30., 120.), read(280., 400.)];
    let scan = |pixels: &[u8], reads| {
        merge(
            reads,
            Gray {
                data: pixels,
                width: 460,
                height: 460,
            },
        )
    };
    assert_eq!(scan(&pixels, reads.clone()).len(), 1);
    pixels[200 * 460..202 * 460].fill(255);
    assert_eq!(scan(&pixels, reads).len(), 2);
}

#[test]
fn strips_of_a_symbol_without_a_measured_area_are_one_read() {
    // Bars that run out of the image have no measured end.
    let mut pixels = vec![220; 320 * 200];
    for (at, pixel) in pixels.iter_mut().enumerate() {
        let x = at % 320;
        if (60..252).contains(&x) && (x - 60) / 3 % 3 == 0 {
            *pixel = 20;
        }
    }
    let read = |polygon: Quad| {
        let digits = [4, 0, 0, 6, 3, 8, 1, 3, 3, 3, 9, 3, 1];
        Read::ean13(digits, polygon, 7)
    };
    let upper = [[60., 40.], [252., 40.], [252., 50.], [60., 50.]];
    let lower = [[60., 90.], [252., 90.], [252., 100.], [60., 100.]];
    // The same strip, read from its other end.
    let turned = [lower[2], lower[3], lower[0], lower[1]];
    let merged = |pixels: &[u8], polygons: [Quad; 2]| {
        let image = Gray {
            data: pixels,
            width: 320,
            height: 200,
        };
        let reads = merge_output(polygons.map(read).to_vec(), image);
        reads.iter().map(|read| read.polygon).collect::<Vec<_>>()
    };
    let whole = [upper[0], upper[1], lower[2], lower[3]];
    assert_eq!(merged(&pixels, [upper, lower]), [whole]);
    assert_eq!(merged(&pixels, [lower, upper]), [whole]);
    assert_eq!(merged(&pixels, [upper, turned]), [whole]);
    pixels[70 * 320..72 * 320].fill(220);
    assert_eq!(merged(&pixels, [upper, lower]).len(), 2);
}

#[test]
fn glare_across_the_bars_does_not_split_one_symbol() {
    // Bars stay faintly visible under a wide glare band, unlike a printed separator.
    let mut pixels = vec![255; 460 * 460];
    for y in 20..420 {
        for x in 60..252 {
            let bar = (x - 60) / 3 % 3 == 0;
            pixels[y * 460 + x] = match (bar, (190..220).contains(&y)) {
                (true, false) => 20,
                (false, false) => 220,
                (true, true) => 200,
                (false, true) => 250,
            };
        }
    }
    let read = |lo, hi| {
        Read::ean13(
            [4, 0, 0, 6, 3, 8, 1, 3, 3, 3, 9, 3, 1],
            [[60., lo], [252., lo], [252., hi], [60., hi]],
            7,
        )
    };
    let image = Gray {
        data: &pixels,
        width: 460,
        height: 460,
    };
    let reads = merge_output(vec![read(60., 120.), read(300., 360.)], image);
    assert_eq!(reads.len(), 1);
    let ys: Vec<f64> = reads[0].polygon.iter().map(|p| p[1]).collect();
    assert!(
        ys.iter().any(|&y| y < 30.) && ys.iter().any(|&y| y > 410.),
        "{ys:?}"
    );
}
/// Pixels with the same 192 pixels of bars from `left` in each of the `rows`.
fn banded(width: usize, height: usize, left: usize, rows: impl Iterator<Item = usize>) -> Vec<u8> {
    let mut pixels = vec![240; width * height];
    for y in rows {
        for x in (0..192).filter(|x| x / 3 % 3 == 0) {
            pixels[y * width + left + x] = 20;
        }
    }
    pixels
}

#[test]
fn a_wide_faint_band_far_from_both_reads_does_not_split_one_symbol() {
    let read = |y: f64| {
        let digits = [4, 0, 0, 6, 3, 8, 1, 3, 3, 3, 9, 3, 1];
        let polygon = [[60., y], [252., y], [252., y + 8.], [60., y + 8.]];
        Read::ean13(digits, polygon, 7)
    };
    // The bars go on through the band with a fifth of their contrast, or not at all.
    for (ink, count) in [(196, 1), (240, 2)] {
        let mut pixels = banded(320, 640, 60, 20..620);
        for pixel in &mut pixels[300 * 320..330 * 320] {
            *pixel = if *pixel == 20 { ink } else { 240 };
        }
        let image = Gray {
            data: &pixels,
            width: 320,
            height: 640,
        };
        let reads = merge_output(vec![read(60.), read(560.)], image);
        assert_eq!(reads.len(), count, "{ink}");
    }
}

/// Two labels lie on paper or on a dark ground; ink, unlike paper, covers a part of one label.
#[test]
fn a_strip_between_equal_reads_parts_labels_and_not_the_parts_of_one() {
    const STRIP: usize = 6;
    for (heights, level, count) in [
        ([30, 30], 240, 2),
        ([60, 60], 240, 2),
        ([60, 60], 20, 2),
        ([60, 20], 240, 2),
        ([60, 20], 20, 1),
    ] {
        let tops = [20, 20 + heights[0] + STRIP];
        let rows = (0..2).flat_map(|i| tops[i]..tops[i] + heights[i]);
        let mut pixels = banded(320, 160, 60, rows);
        pixels[(tops[1] - STRIP) * 320..tops[1] * 320].fill(level);
        let image = Gray {
            data: &pixels,
            width: 320,
            height: 160,
        };
        let read = |i: usize| {
            let [y, bottom] = [tops[i], tops[i] + heights[i]].map(usize_f64);
            let polygon = [[60., y], [252., y], [252., bottom], [60., bottom]];
            Read::ean13([4, 0, 0, 6, 3, 8, 1, 3, 3, 3, 9, 3, 1], polygon, 7)
        };
        let reads = merge_output(vec![read(0), read(1)], image);
        assert_eq!(reads.len(), count, "{heights:?} {level}");
    }
}

#[test]
fn rows_with_half_of_the_bars_elsewhere_are_not_connected() {
    let mut pixels = banded(320, 100, 60, 0..100);
    // Another print between the rows: the bars of the left half are where the gaps were.
    for row in pixels[40 * 320..60 * 320].chunks_mut(320) {
        for pixel in &mut row[60..156] {
            *pixel = if *pixel == 20 { 240 } else { 20 };
        }
    }
    let image = Gray {
        data: &pixels,
        width: 320,
        height: 100,
    };
    let row = |y| [[60., y], [252., y]];
    assert!(connect_fast(row(10.), row(30.), image, &mut 65536));
    assert!(!connect_fast(row(10.), row(90.), image, &mut 65536));
}

#[test]
fn every_label_of_a_dense_sheet_gets_its_whole_outline() {
    let pixels = banded(212, 4820, 10, (10..4810).filter(|y| (y - 10) % 40 < 30));
    let reads = (0..120_u8).map(|i| {
        let y = 24. + 40. * f64::from(i);
        let digits = std::array::from_fn(|k| [i / 100, i / 10 % 10, i % 10][k % 3]);
        let polygon = [[10., y], [202., y], [202., y + 2.], [10., y + 2.]];
        Read::ean13(digits, polygon, 7)
    });
    let image = Gray {
        data: &pixels,
        width: 212,
        height: 4820,
    };
    let reads = merge_output(reads.collect(), image);
    assert_eq!(reads.len(), 120);
    for read in reads {
        let height = distance(read.polygon[0], read.polygon[3]);
        assert!((26. ..=31.).contains(&height), "{height}");
    }
}

#[test]
fn equal_code93_labels_apart_stay_two() {
    let mut pixels = vec![255; 320 * 160];
    for y in 10..150 {
        for x in 40..280 {
            pixels[y * 320 + x] = if (x - 40) / 3 % 3 == 0 { 20 } else { 220 };
        }
    }
    let read = |top, bottom| {
        let polygon = [[40., top], [280., top], [280., bottom], [40., bottom]];
        Read::new(Format::Code93, "SAME-CODE".into(), polygon, 7)
    };
    let count = |pixels: &[u8]| {
        let image = Gray {
            data: pixels,
            width: 320,
            height: 160,
        };
        merge(vec![read(20., 50.), read(110., 140.)], image).len()
    };
    assert_eq!(count(&pixels), 1);
    pixels[74 * 320..86 * 320].fill(255);
    assert_eq!(count(&pixels), 2);
}

#[test]
fn rows_connect_along_their_bars_but_not_across_a_white_cut() {
    // Straight bars, bars that widen towards the bottom, and slanted ones.
    for (widening, slant) in [(0, 0), (1, 0), (0, 5)] {
        let mut pixels = vec![220; 320 * 180];
        for y in 30_usize..160 {
            let width = 5 + widening * (y.saturating_sub(70) / 20).min(2);
            let shift = slant * y / 20;
            for x in 40..280 {
                if (x - 40) % 12 < width {
                    pixels[y * 320 + x + shift] = 20;
                }
            }
        }
        let row = |y| {
            let [y, shift] = [y, slant * y / 20].map(usize_f64);
            [[40. + shift, y], [280. + shift, y]]
        };
        let connect = |pixels: &[u8]| {
            let image = Gray {
                data: pixels,
                width: 320,
                height: 180,
            };
            connect_fast(row(80), row(128), image, &mut 65536)
        };
        assert!(connect(&pixels), "{widening} {slant}");
        // One white row, level or slanted, separates two symbols.
        for fall in [0, 16] {
            let mut cut = pixels.clone();
            for x in 0..320 {
                cut[(100 + fall * x / 320) * 320 + x] = 255;
            }
            assert!(!connect(&cut), "{widening} {slant} {fall}");
        }
    }
}

#[test]
fn weak_itf_requires_shared_bars_not_just_overlapping_retail_boxes() {
    let mut pixels = vec![220; 320 * 260];
    for y in 20..240 {
        for x in 60..252 {
            if (x - 60) / 3 % 3 == 0 {
                pixels[y * 320 + x] = 20;
            }
        }
    }
    let primary = Read::ean13(
        [4, 0, 0, 6, 3, 8, 1, 3, 3, 3, 9, 3, 1],
        [[60., 50.], [252., 50.], [252., 160.], [60., 160.]],
        7,
    );
    let mut weak = primary.clone();
    weak.format = Format::Itf;
    weak.text = "123456".into();
    weak.support = 2;
    weak.polygon = [[60., 70.], [252., 70.], [252., 180.], [60., 180.]];
    let scan = |pixels: &[u8], weak: Read| {
        merge(
            vec![primary.clone(), weak],
            Gray {
                data: pixels,
                width: 320,
                height: 260,
            },
        )
    };
    assert_eq!(scan(&pixels, weak.clone()).len(), 1);
    let mut supported = weak.clone();
    supported.support = 3;
    // The grown area proves that this stronger alias uses the same bars.
    assert_eq!(scan(&pixels, supported).len(), 1);
    // Part of the bars reads as a different symbol, however many rows agree on it.
    for format in [Format::Itf, Format::DataBarLimited] {
        let mut part = weak.clone();
        part.format = format;
        part.support = 13;
        part.polygon = [[60., 50.], [210., 50.], [210., 160.], [60., 160.]];
        let reads = scan(&pixels, part);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].format, Format::Ean13);
    }
    pixels[115 * 320..116 * 320].fill(255);
    assert_eq!(scan(&pixels, weak).len(), 2);
}
#[test]
fn itf_on_the_bars_of_a_code39_read_yields_to_it() {
    let mut pixels = vec![220; 320 * 260];
    for y in 20..240 {
        for x in 60..252 {
            if (x - 60) / 3 % 3 == 0 {
                pixels[y * 320 + x] = 20;
            }
        }
    }
    let mut code39 = Read::ean13(
        [0; 13],
        [[60., 50.], [252., 50.], [252., 160.], [60., 160.]],
        5,
    );
    code39.format = Format::Code39;
    code39.text = "0CSSBD".into();
    let mut itf = code39.clone();
    itf.format = Format::Itf;
    itf.text = "123456".into();
    itf.support = 4;
    itf.polygon = [[60., 70.], [252., 70.], [252., 180.], [60., 180.]];
    let scan = |pixels: &[u8], itf: Read| {
        merge(
            vec![code39.clone(), itf],
            Gray {
                data: pixels,
                width: 320,
                height: 260,
            },
        )
    };
    let reads = scan(&pixels, itf.clone());
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].format, Format::Code39);
    // On separate bars both stay.
    pixels[115 * 320..116 * 320].fill(255);
    assert_eq!(scan(&pixels, itf).len(), 2);
}
#[test]
fn opt_in_bar_code_reads_of_one_symbol_merge() {
    let mut pixels = vec![220; 320 * 260];
    for y in 20..240 {
        for x in 60..252 {
            if (x - 60) / 3 % 3 == 0 {
                pixels[y * 320 + x] = 20;
            }
        }
    }
    let image = Gray {
        data: &pixels,
        width: 320,
        height: 260,
    };
    for format in [
        Format::Industrial25,
        Format::Iata25,
        Format::Matrix25,
        Format::Datalogic25,
        Format::Pharmacode,
    ] {
        let polygon = [[60., 50.], [252., 50.], [252., 140.], [60., 140.]];
        let first = Read::new(format, "4711".into(), polygon, 4);
        let mut second = first.clone();
        second.polygon = [[60., 100.], [252., 100.], [252., 180.], [60., 180.]];
        let reads = merge(vec![first, second], image);
        assert_eq!(reads.len(), 1, "{format}");
    }
}
#[test]
fn areas_arbitrate_different_payloads_only_on_connected_source_bars() {
    let mut pixels = vec![240; 320 * 260];
    for y in 20..240 {
        for x in 60..252 {
            if (x - 60) / 3 % 3 == 0 {
                pixels[y * 320 + x] = 20;
            }
        }
    }
    let make = |text: &str, y, support| {
        let polygon = [[60., y - 2.], [252., y - 2.], [252., y + 2.], [60., y + 2.]];
        Read::new(Format::Ean8, text.into(), polygon, support)
    };
    let scan = |p: &[u8]| {
        consolidate(
            vec![make("42267638", 70., 7), make("12345670", 180., 3)],
            Gray {
                data: p,
                width: 320,
                height: 260,
            },
            true,
        )
    };
    assert_eq!(scan(&pixels).len(), 1);
    pixels[120 * 320..121 * 320].fill(240);
    assert_eq!(scan(&pixels).len(), 2);
}

mod assembled_rows {
    use super::*;
    use crate::multiformat::Detection;

    fn read(assembled_rows: bool, text: &str, support: u64, polygon: Quad) -> Read {
        Read {
            assembled_rows,
            gs1: Some(true),
            ..Read::new(Format::DataBarExpanded, text.into(), polygon, support)
        }
    }

    fn pixels(top: usize, bottom: usize) -> Vec<u8> {
        let mut pixels = vec![240; 320 * 260];
        for y in top..bottom {
            for x in 60..252 {
                if (x - 60) / 3 % 3 == 0 {
                    pixels[y * 320 + x] = 20;
                }
            }
        }
        pixels
    }

    fn image(pixels: &[u8]) -> Gray<'_> {
        Gray {
            data: pixels,
            width: 320,
            height: 260,
        }
    }

    #[test]
    fn assembly_outline_does_not_collapse_to_midpoint_profile() {
        let pixels = pixels(120, 130);
        let quad = [[60., 20.], [252., 20.], [252., 230.], [60., 230.]];
        let assembled = consolidate(vec![read(true, "a", 6, quad)], image(&pixels), true);
        assert_eq!(assembled[0].polygon, quad);
        let direct = consolidate(vec![read(false, "a", 6, quad)], image(&pixels), true);
        assert_ne!(direct[0].polygon, quad);
    }

    #[test]
    fn assembly_is_neither_a_profile_owner_nor_a_profile_target() {
        let pixels = pixels(20, 240);
        let first = [[60., 58.], [252., 58.], [252., 62.], [60., 62.]];
        let second = [[60., 148.], [252., 148.], [252., 152.], [60., 152.]];
        for (owner, target, count) in [(false, false, 1), (true, false, 2), (false, true, 2)] {
            let reads = consolidate(
                vec![read(owner, "a", 10, first), read(target, "b", 3, second)],
                image(&pixels),
                true,
            );
            assert_eq!(reads.len(), count);
        }
    }

    #[test]
    fn a_direct_read_takes_the_assembled_one_on_its_bars() {
        let quad = |top| [[60., top], [252., top], [252., top + 4.], [60., top + 4.]];
        for (gap, count) in [(false, 1), (true, 2)] {
            let mut pixels = pixels(20, 240);
            if gap {
                pixels[100 * 320..110 * 320].fill(240);
            }
            for assembled in [3, 10] {
                let reads = vec![
                    read(true, "a", assembled, quad(148.)),
                    read(false, "a", 5, quad(58.)),
                ];
                let reads = consolidate(reads, image(&pixels), true);
                assert_eq!(reads.len(), count);
                assert!(reads.iter().any(|read| !read.assembled_rows));
            }
        }
    }

    #[test]
    fn polygon_overlap_keeps_ranked_winner_provenance() {
        let pixels = pixels(20, 240);
        let quad = [[60., 58.], [252., 58.], [252., 62.], [60., 62.]];
        for winner in [false, true] {
            let reads = consolidate(
                vec![read(!winner, "a", 3, quad), read(winner, "a", 10, quad)],
                image(&pixels),
                false,
            );
            assert_eq!(reads.len(), 1);
            assert_eq!(reads[0].assembled_rows, winner);
            assert_eq!(reads[0].support, 10);
            assert_eq!(reads[0].polygon, quad);
        }
    }

    #[test]
    fn a_stacked_symbol_has_one_value() {
        let pixels = pixels(20, 240);
        let quad = |bottom| [[60., 20.], [252., 20.], [252., bottom], [60., bottom]];
        let reads = vec![
            read(true, "a", 3, quad(150.)),
            read(true, "b", 10, quad(200.)),
            read(true, "a", 3, quad(200.).map(|[x, y]| [x, y + 200.])),
        ];
        let texts = consolidate(reads, image(&pixels), true);
        let texts: Vec<&str> = texts.iter().map(|read| read.text.as_str()).collect();
        assert_eq!(texts, ["b", "a"]);
    }

    #[test]
    fn assembly_provenance_is_internal() {
        let polygon = [[0., 0.], [10., 0.], [10., 10.], [0., 10.]];
        let detection = Detection {
            assembled_rows: true,
            ..Detection::new(Format::DataBarExpanded, "a".into(), polygon, 3, 0.)
        };
        let read = Read::additional(detection);
        assert!(read.assembled_rows);
        assert!(
            serde_json::to_value(&read)
                .unwrap()
                .get("assembled_rows")
                .is_none()
        );
    }
}
