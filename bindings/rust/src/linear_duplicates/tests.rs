use super::*;

#[test]
fn contrast_shortcut_preserves_boundary_color_and_budget_semantics() {
    for channels in [1, 3, 4] {
        for contrast in [0_u8, 23, 24, 200] {
            let mut pixels = vec![0; 80 * 64 * channels];
            for y in 0..64 {
                for x in 0..80 {
                    for c in 0..channels {
                        pixels[(y * 80 + x) * channels + c] = if (x / 3 + y / 5 + c) % 2 == 0 {
                            20
                        } else {
                            20 + contrast
                        };
                    }
                }
            }
            let image = Image {
                data: &pixels,
                width: 80,
                height: 64,
                channels,
                stride: 80 * channels,
            };
            for left in [
                [0., 0.],
                [2., 2.],
                [40., 31.],
                [-0.49, 10.],
                [-1., 20.],
                [79.4, 63.4],
            ] {
                for right in [
                    [79., 63.],
                    [70., 10.],
                    [2., 2.],
                    [-1., 0.],
                    [80., 64.],
                    [40., 31.],
                ] {
                    for budget in [0, 63, 64, 128, 4096] {
                        let mut reference = Evidence {
                            image,
                            remaining: budget,
                        };
                        let mut candidate = Evidence {
                            image,
                            remaining: budget,
                        };
                        assert_eq!(
                            candidate.has_contrast([left, right]),
                            reference.bits([left, right]).is_some()
                        );
                        assert_eq!(candidate.remaining, reference.remaining);
                    }
                }
            }
        }
    }
}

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
            Image {
                data: pixels,
                width: 460,
                height: 460,
                channels: 1,
                stride: 460,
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
        let image = Image {
            data: pixels,
            width: 320,
            height: 200,
            channels: 1,
            stride: 320,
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
    let image = Image {
        data: &pixels,
        width: 460,
        height: 460,
        channels: 1,
        stride: 460,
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
        let image = Image {
            data: &pixels,
            width: 320,
            height: 640,
            channels: 1,
            stride: 320,
        };
        let reads = merge_output(vec![read(60.), read(560.)], image);
        assert_eq!(reads.len(), count, "{ink}");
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
    let image = Image {
        data: &pixels,
        width: 320,
        height: 100,
        channels: 1,
        stride: 320,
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
    let image = Image {
        data: &pixels,
        width: 212,
        height: 4820,
        channels: 1,
        stride: 212,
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
        let mut read = Read::ean13([0; 13], polygon, 7);
        read.format = "Code93".into();
        read.text = "SAME-CODE".into();
        read
    };
    let count = |pixels: &[u8]| {
        let image = Image {
            data: pixels,
            width: 320,
            height: 160,
            channels: 1,
            stride: 320,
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
            let image = Image {
                data: pixels,
                width: 320,
                height: 180,
                channels: 1,
                stride: 320,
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
    weak.format = "ITF".into();
    weak.text = "123456".into();
    weak.support = 2;
    weak.polygon = [[60., 70.], [252., 70.], [252., 180.], [60., 180.]];
    let scan = |pixels: &[u8], weak: Read| {
        merge(
            vec![primary.clone(), weak],
            Image {
                data: pixels,
                width: 320,
                height: 260,
                channels: 1,
                stride: 320,
            },
        )
    };
    assert_eq!(scan(&pixels, weak.clone()).len(), 1);
    let mut supported = weak.clone();
    supported.support = 3;
    // The grown area proves that this stronger alias uses the same bars.
    assert_eq!(scan(&pixels, supported).len(), 1);
    // Part of the bars reads as a different symbol, however many rows agree on it.
    for format in ["ITF", "DataBarLimited"] {
        let mut part = weak.clone();
        part.format = format.into();
        part.support = 13;
        part.polygon = [[60., 50.], [210., 50.], [210., 160.], [60., 160.]];
        let reads = scan(&pixels, part);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].format, "EAN13");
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
    code39.format = "Code39".into();
    code39.text = "0CSSBD".into();
    let mut itf = code39.clone();
    itf.format = "ITF".into();
    itf.text = "123456".into();
    itf.support = 4;
    itf.polygon = [[60., 70.], [252., 70.], [252., 180.], [60., 180.]];
    let scan = |pixels: &[u8], itf: Read| {
        merge(
            vec![code39.clone(), itf],
            Image {
                data: pixels,
                width: 320,
                height: 260,
                channels: 1,
                stride: 320,
            },
        )
    };
    let reads = scan(&pixels, itf.clone());
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].format, "Code39");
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
    let image = Image {
        data: &pixels,
        width: 320,
        height: 260,
        channels: 1,
        stride: 320,
    };
    for format in [
        "Industrial25",
        "IATA25",
        "Matrix25",
        "Datalogic25",
        "Pharmacode",
    ] {
        let mut first = Read::ean13(
            [0; 13],
            [[60., 50.], [252., 50.], [252., 140.], [60., 140.]],
            4,
        );
        first.format = format.into();
        first.text = "4711".into();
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
    let make = |text: &str, y, support| Read {
        assembled_rows: false,
        text: text.to_owned(),
        format: "EAN8".to_owned(),
        support,
        polygon: [[60., y - 2.], [252., y - 2.], [252., y + 2.], [60., y + 2.]],
        ..Read::default()
    };
    let scan = |p: &[u8]| {
        consolidate(
            vec![make("42267638", 70., 7), make("12345670", 180., 3)],
            Image {
                data: p,
                width: 320,
                height: 260,
                channels: 1,
                stride: 320,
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

    fn read(assembled_rows: bool, text: &str, support: u64, polygon: Quad) -> Read {
        Read {
            assembled_rows,
            text: text.into(),
            format: "DataBarExpanded".into(),
            gs1: Some(true),
            support,
            polygon,
            ..Read::default()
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

    fn image(pixels: &[u8]) -> Image<'_> {
        Image {
            data: pixels,
            width: 320,
            height: 260,
            channels: 1,
            stride: 320,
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
    fn assembly_provenance_is_internal() {
        let detection = barcode_multiformat::Detection {
            assembled_rows: true,
            format: "DataBarExpanded".into(),
            text: "a".into(),
            polygon: [[0., 0.], [10., 0.], [10., 10.], [0., 10.]],
            support: 3,
            error: 0.,
            gs1: true,
            ..barcode_multiformat::Detection::default()
        };
        assert!(
            serde_json::to_value(&detection)
                .unwrap()
                .get("assembled_rows")
                .is_none()
        );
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
