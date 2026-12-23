use super::*;

#[test]
fn only_selections_with_a_linear_format_use_the_fast_reader() {
    assert!(enabled(1));
    assert!(!enabled(512));
}

/// Independent ZXing-writer module patterns, reproduced without an encoder dependency.
/// Small UPC-E modules can alias into another checksum-valid payload.
#[test]
fn source_density_preserves_clean_retail_values() {
    let upce = b"101001110100100110111001001101101011110011001010101";
    let ean8 = b"1010001011010111101111010110111010101001110111001010001001011100101";
    for (bits, scale, padding, expected) in [
        (&upce[..], 1, 20, "04252614"),
        (&upce[..], 1, 60, "04252614"),
        (&ean8[..], 6, 60, "96385074"),
    ] {
        for rotated in [false, true] {
            let width = bits.len() * scale + 2 * padding;
            let height = 55 * scale + 2 * padding;
            let (output_width, output_height) = if rotated {
                (height, width)
            } else {
                (width, height)
            };
            let mut pixels = vec![255; width * height];
            for y in padding..height - padding {
                for x in padding..width - padding {
                    let at = if rotated {
                        x * output_width + height - 1 - y
                    } else {
                        y * width + x
                    };
                    pixels[at] = if bits[(x - padding) / scale] == b'1' {
                        0
                    } else {
                        255
                    };
                }
            }
            let image = Image {
                data: &pixels,
                width: output_width,
                height: output_height,
                channels: 1,
                stride: output_width,
            };
            let result = scan(&mut Scanner::default(), image, ScanOptions::default(), 127).unwrap();
            assert_eq!(
                result
                    .barcodes
                    .iter()
                    .map(|read| read.text.as_str())
                    .collect::<Vec<_>>(),
                [expected],
                "scale={scale}, padding={padding}, rotated={rotated}"
            );
        }
    }
}

#[test]
fn two_nearby_equal_ean8_symbols_stay_apart() {
    let bits = b"1010001011010111101111010110111010101001110111001010001001011100101";
    let (width, height) = (340, 220);
    let mut pixels = vec![255; width * height];
    for top in [20, 120] {
        for y in top..top + 80 {
            for (i, bit) in bits.iter().enumerate() {
                if *bit == b'1' {
                    pixels[y * width + 36 + i * 4..y * width + 40 + i * 4].fill(0);
                }
            }
        }
    }
    let image = Image {
        data: &pixels,
        width,
        height,
        channels: 1,
        stride: width,
    };
    for mask in [4, 15, 127] {
        let result = scan(&mut Scanner::default(), image, ScanOptions::default(), mask).unwrap();
        assert_eq!(result.barcodes.len(), 2, "mask={mask}");
        assert!(
            result
                .barcodes
                .iter()
                .all(|r| r.text == "96385074" && r.format.as_str() == "EAN8")
        );
        let mut centers: Vec<_> = result
            .barcodes
            .iter()
            .map(|r| r.polygon.iter().map(|p| p[1]).sum::<f64>() / 4.)
            .collect();
        centers.sort_by(f64::total_cmp);
        assert!((20.0..100.0).contains(&centers[0]));
        assert!((120.0..200.0).contains(&centers[1]));
    }
}

#[test]
fn nearby_confirmation_counts_distinct_rows_and_preserves_extent() {
    let mut pixels = vec![255; 100 * 60];
    for y in 0..60 {
        for x in 10..90 {
            if x / 3 % 2 == 0 {
                pixels[y * 100 + x] = 0;
            }
        }
    }
    let image = Image {
        data: &pixels,
        width: 100,
        height: 60,
        channels: 1,
        stride: 100,
    };
    let mut candidate = Candidate::new(
        image,
        ImageView::new(&pixels, 100, 60, 1, 100).unwrap(),
        [[10., 10.], [90., 10.], [90., 50.], [10., 50.]],
        linear::CODE128,
        100_000,
    );
    let read = || linear::Read {
        decoded: true,
        codabar_start_stop: None,
        format: "Code128",
        text: "example".into(),
        start: 0,
        end: 40,
        error: 0.,
        gs1: false,
        reader_initialization: false,
        linked: false,
    };
    let mut sampler = barcode_research_core::fast_profile::Sampler::default();
    let (mut budget, mut used, mut dense_budget, mut dense_used) = (100_000, 0, 100_000, 0);
    assert_eq!(
        candidate.refine(
            &mut sampler,
            &mut budget,
            &mut used,
            &mut dense_budget,
            &mut dense_used
        ),
        0
    );
    assert_eq!((used, dense_used), (0, 0));
    candidate.admit(read(), 0., 1., 6, 0.5);
    candidate.admit(read(), 0., 1., 19, 0.5);
    assert_eq!(candidate.observations[0].read.support, 1);
    candidate.admit(read(), 0., 1., 6, 0.482);
    candidate.admit(read(), 0., 1., 6, 0.518);
    assert_eq!(candidate.observations.len(), 1);
    candidate.admit(read(), 0., 1., 6, 0.5);
    candidate.admit(read(), 0., 1., 13, 0.482);
    let observation = &candidate.observations[0];
    assert_eq!(observation.read.support, 3);
    assert!((observation.first - 0.482).abs() < 1e-9);
    assert!((observation.last - 0.518).abs() < 1e-9);
}

#[test]
fn truncated_proposal_is_not_a_cropped_image() {
    let pixels = vec![255; 100 * 60];
    let image = ImageView::new(&pixels, 100, 60, 1, 100).unwrap();
    let read = linear::Read {
        decoded: true,
        codabar_start_stop: None,
        format: "ITF",
        text: "0240".into(),
        start: 1,
        end: 8,
        error: 0.,
        gs1: false,
        reader_initialization: false,
        linked: false,
    };
    let mut runs = vec![0.5, 1., 1., 1., 1., 3., 1., 1., 0.5];
    assert!(!source_quiet(&runs, &read, image, [[20., 30.], [80., 30.]]));
    assert!(source_quiet(&runs, &read, image, [[-1., 30.], [100., 30.]]));
    assert!(source_quiet(&runs, &read, image, [[20., -1.], [80., 60.]]));
    runs[0] = 7.;
    runs[8] = 7.;
    assert!(source_quiet(&runs, &read, image, [[20., 30.], [80., 30.]]));
}

#[test]
fn observation_join_respects_single_pixel_separator() {
    fn image(data: &[u8]) -> Image<'_> {
        Image {
            data,
            width: 100,
            height: 60,
            channels: 1,
            stride: 100,
        }
    }
    let mut pixels = vec![255; 100 * 60];
    for y in 0..60 {
        for x in 10..90 {
            if (x / 3) % 2 == 0 {
                pixels[y * 100 + x] = 0;
            }
        }
    }
    let q = [[10., 10.], [90., 10.], [90., 11.], [10., 11.]];
    let r = [[10., 40.], [90., 40.], [90., 41.], [10., 41.]];
    assert!(crate::linear_duplicates::connect_fast(
        q,
        r,
        image(&pixels),
        &mut 100_000
    ));
    pixels[25 * 100..26 * 100].fill(255);
    assert!(!crate::linear_duplicates::connect_fast(
        q,
        r,
        image(&pixels),
        &mut 100_000
    ));
}

/// Gray levels, width and height of an image of a row of `bits` as modules, two pixels wide
/// and blurred by 0.7 modules, which leaves no decodable thresholded row.
// Blurred pixel values stay within 68..=188, so truncating them to u8 is exact enough.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn blurred(bits: &[u8]) -> (Vec<u8>, usize, usize) {
    let (scale, padding, sigma) = (2_usize, 40_usize, 1.4_f64);
    let width = bits.len() * scale + 2 * padding;
    let height = 120 + 2 * padding;
    let sharp: Vec<f64> = (0..width)
        .map(|x| {
            let dark =
                (padding..width - padding).contains(&x) && bits[(x - padding) / scale] == b'1';
            if dark { 68. } else { 188. }
        })
        .collect();
    let row: Vec<u8> = (0..width)
        .map(|x| {
            let (mut sum, mut weights) = (0., 0.);
            for d in -5_i32..=5 {
                let at = x.saturating_add_signed(d as isize).min(width - 1);
                let weight = (-f64::from(d * d) / (2. * sigma * sigma)).exp();
                sum += weight * sharp[at];
                weights += weight;
            }
            (sum / weights) as u8
        })
        .collect();
    let mut pixels = vec![188; width * height];
    for y in padding..height - padding {
        pixels[y * width..(y + 1) * width].copy_from_slice(&row);
    }
    (pixels, width, height)
}

fn gray_image(data: &[u8], width: usize, height: usize) -> Image<'_> {
    Image {
        data,
        width,
        height,
        channels: 1,
        stride: width,
    }
}

/// The texts that Low reads from the symbol with modules `bits`.
fn read_blurred(bits: &[u8], mask: u64) -> Vec<String> {
    let (pixels, width, height) = blurred(bits);
    let image = gray_image(&pixels, width, height);
    let result = scan(&mut Scanner::default(), image, ScanOptions::default(), mask).unwrap();
    result.barcodes.into_iter().map(|read| read.text).collect()
}

#[test]
fn blurred_boxes_are_read_from_their_gray_levels() {
    // Start, LGLLGG digits, centre, R digits, end.
    let ean13 = b"10100011010100111001001101100010010001011100101010111001010001001010000111010011100101001110101";
    assert_eq!(read_blurred(ean13, RETAIL_MASK), ["4002575076905"]);
    // Start B, six characters, check character, stop.
    let code128 = b"11010010000101000110001001110011010001011000110011100101000100011011001011100100111011001100011101011";
    assert_eq!(read_blurred(code128, BOXES_ONLY), ["A1B2C3"]);
    // Without a start or stop, the value is that from left to right.
    let mut bars = *b"10010011100111001110010011100111001001001001";
    let mask = barcode_multiformat::formats::PHARMACODE;
    assert_eq!(read_blurred(&bars, mask), ["5039"]);
    bars.reverse();
    assert_eq!(read_blurred(&bars, mask), ["4315"]);
}

#[test]
fn an_upright_box_around_slanted_bars_is_turned_along_them() {
    let ean13 = b"10100011010100111001001101100010010001011100101010111001010001001010000111010011100101001110101";
    let (mut pixels, width, height) = blurred(ean13);
    // One pixel to the side every eight rows, seven degrees.
    for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
        row.rotate_right(y / 8);
    }
    let [left, right, bottom] =
        [40, width - 24, height - 40].map(barcode_research_core::numeric::usize_f64);
    let upright = [[left, 40.], [right, 40.], [right, bottom], [left, bottom]];
    let view = crate::ImageView::new(&pixels, width, height, 1, width).unwrap();
    let mut sampler = barcode_research_core::fast_profile::Sampler::default();
    let reads = read_gray_retail(view, upright, RETAIL_MASK, &mut sampler);
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].text, "4002575076905");
    let [top, _, _, bottom] = reads[0].polygon;
    assert!((bottom[0] - top[0] - 15.).abs() < 2.);
}

#[test]
fn symbols_side_by_side_in_one_blurred_box_are_all_read() {
    let long = "11010010000101000110001001110011010001011000110011100101000100011011001011100100111011001100011101011";
    let short = "1101001000011100010110111011011101110110100011101001100110010000101100011101011";
    for (symbols, expected) in [
        (vec![long, short, long], vec!["A1B2C3", "A1B2C3", "X7Y8"]),
        (vec![short; 6], vec!["X7Y8"; 6]),
    ] {
        let bits = symbols.join(&"0".repeat(20));
        let (mut pixels, width, height) = blurred(bits.as_bytes());
        let [right, bottom] =
            [width - 36, height - 40].map(barcode_research_core::numeric::usize_f64);
        let boxed = crate::Proposal {
            polygon: [[36., 40.], [right, 40.], [right, bottom], [36., bottom]],
            score: 1.,
        };
        for _ in 0..2 {
            let reads = recover_gray_linear(
                gray_image(&pixels, width, height),
                [&boxed],
                &gray_symbologies(BOXES_ONLY),
                &[],
                &mut barcode_research_core::fast_profile::Sampler::default(),
            )
            .unwrap();
            let mut texts: Vec<_> = reads.iter().map(|read| read.text.as_str()).collect();
            texts.sort_unstable();
            assert_eq!(texts, expected);
            // Then turned by half a turn, where they read from right to left.
            pixels.reverse();
        }
    }
}

#[test]
fn equal_symbols_above_each_other_in_one_box_are_all_read() {
    const EAN8: &[u8] = b"1010001011010111101111010110111010101001110111001010001001011100101";
    let (mut pixels, width, height) = blurred(EAN8);
    pixels[95 * width..105 * width].fill(188);
    let right = barcode_research_core::numeric::usize_f64(width - 36);
    let whole = [[36., 38.], [right, 38.], [right, 162.], [36., 162.]];
    let image = gray_image(&pixels, width, height);
    let view = crate::ImageView::new(&pixels, width, height, 1, width).unwrap();
    let mut sampler = barcode_research_core::fast_profile::Sampler::default();
    let reads = read_gray_retail(view, whole, RETAIL_MASK, &mut sampler);
    assert_eq!(reads.len(), 2);
    for (read, rows) in reads.iter().zip([[40., 95.], [105., 160.]]) {
        assert_eq!(read.text, "96385074");
        let found = [read.polygon[0][1], read.polygon[3][1]];
        assert!((0..2).all(|i| (found[i] - rows[i]).abs() < 1.5));
    }
    // Only the blank rows keep them from being strips of one symbol.
    assert_eq!(
        crate::linear_duplicates::merge_output(reads.clone(), image).len(),
        2
    );
    let (bars, ..) = blurred(EAN8);
    let image = gray_image(&bars, width, height);
    assert_eq!(
        crate::linear_duplicates::merge_output(reads, image).len(),
        1
    );
}

/// A UPC-E or EAN-8 read centred inside an EAN-13 read is a fragment of that symbol;
/// short reads beside it, and short reads without a longer one, stay.
#[test]
fn short_retail_reads_inside_an_ean13_are_dropped() {
    let read = |format: &str, text: &str, polygon: crate::Quad| {
        let mut read = Read::primary(
            [4, 7, 5, 1, 0, 0, 4, 3, 2, 0, 5, 5, 2],
            polygon,
            6,
            0,
            Vec::new(),
        );
        read.format = format.into();
        read.text = text.into();
        read
    };
    let ean13 = [[100., 100.], [300., 100.], [300., 160.], [100., 160.]];
    let inside = [[110., 110.], [190., 110.], [190., 150.], [110., 150.]];
    let beside = [[320., 100.], [420., 100.], [420., 160.], [320., 160.]];
    let kept = drop_nested_short_retail(vec![
        read("EAN13", "4751004320552", ean13),
        read("UPCE", "17510044", inside),
        read("UPCE", "01234565", beside),
        read("EAN8", "96385074", inside),
    ]);
    let texts: Vec<_> = kept.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["4751004320552", "01234565"]);

    let alone = drop_nested_short_retail(vec![read("EAN8", "96385074", inside)]);
    assert_eq!(alone.len(), 1);
}

fn set_runs(sampler: &mut barcode_research_core::fast_profile::Sampler, speck: bool) {
    let mut runs = vec![10_f32; 24];
    if speck {
        runs.splice(5..6, [4.75, 0.5, 4.75]);
    }
    sampler.edges = std::iter::once(0.)
        .chain(runs.iter().scan(0., |at, w| {
            *at += w;
            Some(*at)
        }))
        .collect();
    sampler.runs = runs;
}

#[test]
fn speck_retries_stay_bounded_in_boxes_without_reads() {
    let pixels = vec![255_u8; 100];
    let image = Image {
        data: &pixels,
        width: 10,
        height: 10,
        channels: 1,
        stride: 10,
    };
    let mut candidate = Candidate::new(
        image,
        ImageView::new(&pixels, 10, 10, 1, 10).unwrap(),
        [[0., 0.], [9., 0.], [9., 9.], [0., 9.]],
        linear::EAN8,
        0,
    );
    let mut sampler = barcode_research_core::fast_profile::Sampler::default();
    set_runs(&mut sampler, true);
    assert!(despeckle(&mut candidate, &mut sampler));
    sampler.restore_specks();
    // The unlocalized full-frame axes never retry.
    candidate.localized = false;
    assert!(!despeckle(&mut candidate, &mut sampler));
    candidate.localized = true;
    // Rows without specks count as fruitless attempts; a box that no row decoded stops.
    set_runs(&mut sampler, false);
    for _ in 0..SPECK_MISSES {
        assert!(!despeckle(&mut candidate, &mut sampler));
    }
    set_runs(&mut sampler, true);
    assert!(!despeckle(&mut candidate, &mut sampler));
    // Once a row decoded, the box keeps retrying.
    let read = linear::Read {
        decoded: true,
        codabar_start_stop: None,
        format: "EAN8",
        text: "96385074".into(),
        start: 0,
        end: 43,
        error: 0.,
        gs1: false,
        reader_initialization: false,
        linked: false,
    };
    candidate.admit(read, 0., 1., 0, 0.5);
    assert!(despeckle(&mut candidate, &mut sampler));
}

/// On a sheet, the box of a symbol leads to those beside it.
#[cfg(not(feature = "low"))]
#[test]
fn the_symbols_beside_a_read_one_are_read() {
    const EAN8: &str = "1010001011010111101111010110111010101001110111001010001001011100101";
    let ean13 = "10100011010100111001001101100010010001011100101010111001010001001010000111010011100101001110101";
    let bits = [EAN8, ean13, EAN8].join(&"0".repeat(16));
    let (pixels, width, height) = blurred(bits.as_bytes());
    let view = crate::ImageView::new(&pixels, width, height, 1, width).unwrap();
    let mut sampler = barcode_research_core::fast_profile::Sampler::default();
    // The EAN-13 in the middle, two pixels per module.
    let [left, right] = [67. + 16., 67. + 16. + 95.].map(|module| 40. + 2. * module);
    let place = [[left, 40.], [right, 40.], [right, 160.], [left, 160.]];
    for after in [false, true] {
        let mut read =
            |taken| super::read_beside(view, place, after, |_| taken, RETAIL_MASK, &mut sampler);
        let reads = read(false);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "96385074");
        assert_eq!(read(true).len(), 0);
    }
}
