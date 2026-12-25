use super::*;
use crate::Format;
use crate::multiformat::numeric::{f64_usize, usize_f64};
use crate::multiformat::{formats, gray_ean};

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
            let image = Gray {
                data: &pixels,
                width: output_width,
                height: output_height,
            };
            let result = scan(&mut Scanner::default(), image, ScanOptions::default(), 127);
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
    let image = Gray {
        data: &pixels,
        width,
        height,
    };
    for mask in [4, 15, 127] {
        let result = scan(&mut Scanner::default(), image, ScanOptions::default(), mask);
        assert_eq!(result.barcodes.len(), 2, "mask={mask}");
        assert!(
            result
                .barcodes
                .iter()
                .all(|r| r.text == "96385074" && r.format == Format::Ean8)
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
    let image = Gray {
        data: &pixels,
        width: 100,
        height: 60,
    };
    let mut candidate = Candidate::new(
        image,
        [[10., 10.], [90., 10.], [90., 50.], [10., 50.]],
        linear::CODE128,
    );
    let read = || linear::Read::new(Format::Code128, "example".into(), [0, 40], 0.);
    let mut sampler = Sampler::default();
    let mut budgets = FAST_PATH_BUDGETS;
    assert!(!candidate.refine(&mut sampler, &mut budgets));
    candidate.admit(read(), 0., 1., 0.5);
    candidate.admit(read(), 0., 1., 0.5);
    assert_eq!(candidate.observations[0].read.support, 1);
    candidate.admit(read(), 0., 1., 0.482);
    candidate.admit(read(), 0., 1., 0.518);
    assert_eq!(candidate.observations.len(), 1);
    candidate.admit(read(), 0., 1., 0.5);
    candidate.admit(read(), 0., 1., 0.482);
    let observation = &candidate.observations[0];
    assert_eq!(observation.read.support, 3);
    assert!((observation.first - 0.482).abs() < 1e-9);
    assert!((observation.last - 0.518).abs() < 1e-9);
}

#[test]
fn truncated_proposal_is_not_a_cropped_image() {
    let pixels = vec![255; 100 * 60];
    let image = Gray::new(&pixels, 100, 60);
    let read = linear::Read::new(Format::Itf, "0240".into(), [1, 8], 0.);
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
    fn image(data: &[u8]) -> Gray<'_> {
        Gray {
            data,
            width: 100,
            height: 60,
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
    let q = [[10., 10.], [90., 10.]];
    let r = [[10., 40.], [90., 40.]];
    assert!(linear_duplicates::connect_fast(
        q,
        r,
        image(&pixels),
        &mut 100_000
    ));
    pixels[25 * 100..26 * 100].fill(255);
    assert!(!linear_duplicates::connect_fast(
        q,
        r,
        image(&pixels),
        &mut 100_000
    ));
}

/// The image of `bits` blurred by 0.7 modules, which leaves no decodable thresholded row.
fn blurred(bits: &[u8]) -> (Vec<u8>, usize, usize) {
    drawn(1.4, [2, 120], bits)
}

/// Gray levels, width and height of an image of a row of `bits` as modules, `scale` pixels wide,
/// `high` pixels high and blurred by `sigma` pixels.
// Blurred pixel values stay within 68..=188, so truncating them to u8 is exact enough.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn drawn(sigma: f64, [scale, high]: [usize; 2], bits: &[u8]) -> (Vec<u8>, usize, usize) {
    let padding = 40_usize;
    let width = bits.len() * scale + 2 * padding;
    let height = high + 2 * padding;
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

fn gray_image(data: &[u8], width: usize, height: usize) -> Gray<'_> {
    Gray {
        data,
        width,
        height,
    }
}

/// The texts that Low reads from the symbol with modules `bits`.
fn read_blurred(bits: &[u8], mask: u64) -> Vec<String> {
    read(blurred(bits), mask)
}

fn read((pixels, width, height): (Vec<u8>, usize, usize), mask: u64) -> Vec<String> {
    let image = gray_image(&pixels, width, height);
    let result = scan(&mut Scanner::default(), image, ScanOptions::default(), mask);
    result.barcodes.into_iter().map(|read| read.text).collect()
}

#[test]
fn the_whole_frame_is_read_if_no_box_reads() {
    const EAN8: &[u8] = b"1010001011010111101111010110111010101001110111001010001001011100101";
    const EAN13: &[u8] = b"10100011010100111001001101100010010001011100101010111001010001001010000111010011100101001110101";
    let (faint, narrow, _) = drawn(1., [2, 120], EAN8);
    let (mut pixels, width, _) = drawn(0.5, [2, 120], EAN13);
    // Voting finds no box for blurred bars of a fifth of the contrast.
    let beside: Vec<u8> = (faint.chunks(narrow))
        .flat_map(|row| {
            let row = row.iter().map(|v| 188 - (188 - v) / 5);
            row.chain(std::iter::repeat(188)).take(width)
        })
        .collect();
    let alone = [vec![188; pixels.len()], beside.clone()].concat();
    pixels.extend(beside);
    let height = pixels.len() / width;
    assert_eq!(read((alone, width, height), RETAIL_MASK), ["96385074"]);
    assert_eq!(
        read((pixels, width, height), RETAIL_MASK),
        ["4002575076905"]
    );
}

#[test]
fn blurred_boxes_are_read_from_their_gray_levels() {
    // Start, LGLLGG digits, centre, R digits, end.
    let ean13 = b"10100011010100111001001101100010010001011100101010111001010001001010000111010011100101001110101";
    assert_eq!(read_blurred(ean13, RETAIL_MASK), ["4002575076905"]);
    assert_eq!(read_blurred(A1B2C3, BOXES_ONLY), ["A1B2C3"]);
    // Without a start or stop, the value is that from left to right.
    let mut bars = *b"10010011100111001110010011100111001001001001";
    let mask = crate::multiformat::formats::PHARMACODE;
    assert_eq!(read_blurred(&bars, mask), ["5039"]);
    bars.reverse();
    assert_eq!(read_blurred(&bars, mask), ["4315"]);
}

/// Start B, six characters, check character, stop.
const A1B2C3: &[u8] = b"11010010000101000110001001110011010001011000110011100101000100011011001011100100111011001100011101011";

#[test]
fn the_gray_levels_of_further_boxes_are_read_while_they_show_symbols() {
    let (label, width, height) = blurred(A1B2C3);
    // Bars without a code between two pairs of labels.
    let (bars, _, _) = blurred(&b"110".repeat(33));
    let blank = vec![188; label.len() - bars.len()];
    let sheet = [&label[..], &label, &[bars, blank].concat(), &label, &label].concat();
    let texts = read((sheet, width, 5 * height), BOXES_ONLY);
    assert_eq!(texts, ["A1B2C3"; 4]);
}

/// A frame with this many EAN-13 `labels`, the seventh one narrow, under them two symbols that
/// are smaller and lower, and this many `others`: an EAN-8 with bars beside it.
fn sheet(labels: u8, others: usize) -> (Vec<u8>, usize, usize) {
    const EAN8: &[u8] = b"1010001011010111101111010110111010101001110111001010001001011100101";
    let (width, height) = (2800, 1800);
    let mut pixels = vec![188; width * height];
    let mut draw = |[left, top]: [usize; 2], (label, w, _): (Vec<u8>, usize, usize)| {
        for (y, row) in label.chunks(w).enumerate() {
            pixels[(top + y) * width + left..][..w].copy_from_slice(row);
        }
    };
    for label in 0..labels {
        // The check digit of 1, 2.. is 7, 4, 1, 8, 5, 2 and 9.
        let mut digits = [0; 13];
        digits[11] = label + 1;
        digits[12] = (10 - 3 * (label + 1) % 10) % 10;
        let bits = gray_ean::encode(&digits).map(|dark| if dark > 0. { b'1' } else { b'0' });
        let at = usize::from(label);
        let (at, size) = if label < 6 {
            ([at % 3 * 600, at / 3 * 300], [4, 100])
        } else {
            ([1600, 800], [2, 70])
        };
        draw(at, drawn(0.5, size, &bits));
    }
    draw([800, 700], drawn(0.5, [2, 14], A1B2C3));
    draw([1200, 700], drawn(0.5, [2, 14], EAN8));
    for other in 0..others {
        let at = [other % 6 * 460, 1000 + other / 6 * 160];
        draw(at, drawn(0.5, [4, 70], &[&EAN8[..13], EAN8].concat()));
    }
    (pixels, width, height)
}

#[test]
fn a_sheet_is_voted_again_for_its_smallest_symbols() {
    assert_eq!(read(sheet(5, 0), BOXES_ONLY).len(), 5);
    let texts = read(sheet(6, 0), BOXES_ONLY);
    // Not the short EAN-8, as which a part of a longer symbol can read.
    assert_eq!(texts.len(), 7);
    assert!(texts.contains(&"A1B2C3".into()));
}

#[test]
fn the_vote_again_finds_labels_beyond_the_first_boxes() {
    let mask = Format::Ean13 as u64 | CODE128;
    // The seventh label is the 25th box. Six boxes in a row without a read end the pass.
    for (others, seventh) in [(18, true), (26, false)] {
        let texts = read(sheet(7, others), mask);
        assert_eq!(texts.contains(&"0000000000079".into()), seventh, "{others}");
    }
}

#[test]
fn bars_whose_widths_show_another_number_are_read_from_their_gray_levels() {
    // The widths of the bars at half their contrast agree on 7050595906112, 9765744494072
    // and 7219182008121, whose check digits are right.
    for (bits, text) in [
        (
            b"10100011010111001000110101110010001011011100101010111010011100101010000100010010001001001000101",
            "7050595906778",
        ),
        (
            b"10101110110000101011101101110110011101010000101010101110011101001011100111001010001001101100101",
            "4767743494072",
        ),
        (
            b"10100100110110011000101101100110110111001101101010111001011100101001000100010010010001000100101",
            "7219182008787",
        ),
    ] {
        assert_eq!(read(drawn(1.2, [2, 120], bits), RETAIL_MASK), [text]);
    }
}

#[test]
fn a_box_across_a_stack_of_labels_is_divided_into_them() {
    const EAN8: &[u8] = b"1010001011010111101111010110111010101001110111001010001001011100101";
    let (mut pixels, width, height) = drawn(1., [2, 120], EAN8);
    let split = |pixels: &[u8]| {
        let right = usize_f64(width - 36);
        // Its first side runs along the bars.
        let across = Proposal {
            polygon: [[36., 160.], [36., 40.], [right, 40.], [right, 160.]],
            score: 1.,
        };
        let mut boxes = vec![across; 2];
        let view = Gray::new(pixels, width, height);
        let mut sampler = Sampler::default();
        let whole = split_stacks(view, &mut boxes, &mut sampler);
        (boxes, whole.len())
    };
    let (boxes, whole) = split(&pixels);
    assert_eq!([boxes.len(), whole], [2, 2]);
    // Three labels of 32 rows, 12 rows apart: the first ones of both boxes come first.
    for gap in [72, 116] {
        pixels[gap * width..(gap + 12) * width].fill(188);
    }
    let (labels, whole) = split(&pixels);
    assert_eq!([labels.len(), whole], [6, 0]);
    for (label, top) in labels.iter().zip([40., 40., 84., 84., 128., 128.]) {
        let found = [label.polygon[0][1], label.polygon[3][1]];
        assert!(
            (found[0] - top).abs() < 4. && (found[1] - top - 32.).abs() < 4.,
            "{found:?}"
        );
    }
}

#[test]
fn an_upright_box_around_slanted_bars_is_turned_along_them() {
    let ean13 = b"10100011010100111001001101100010010001011100101010111001010001001010000111010011100101001110101";
    let (mut pixels, width, height) = blurred(ean13);
    // One pixel to the side every eight rows, seven degrees.
    for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
        row.rotate_right(y / 8);
    }
    let [left, right, bottom] = [40, width - 24, height - 40].map(usize_f64);
    let upright = [[left, 40.], [right, 40.], [right, bottom], [left, bottom]];
    let view = Gray::new(&pixels, width, height);
    let mut sampler = Sampler::default();
    let reads = read_gray_retail(view, upright, RETAIL_MASK, &mut sampler);
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].text, "4002575076905");
    let [top, _, _, bottom] = reads[0].polygon;
    assert!((bottom[0] - top[0] - 15.).abs() < 2.);
}

#[test]
fn a_symbol_under_a_spot_of_glare_is_read() {
    let ean13 = b"10100011010100111001001101100010010001011100101010111001010001001010000111010011100101001110101";
    let (pixels, width, height) = blurred(ean13);
    let [right, bottom] = [width - 40, height - 40].map(usize_f64);
    let q = [[40., 40.], [right, 40.], [right, bottom], [40., bottom]];
    for (rows, bars, halved) in [
        (82..118, 90..114, 1),
        // The mean of all rows looks like 4002575076967.
        (40..100, 188..224, 2),
    ] {
        let mut pixels = pixels.clone();
        // Little of the contrast is left where the spot covers some bars.
        for y in rows {
            for v in &mut pixels[y * width..][bars.clone()] {
                (0..halved).for_each(|_| *v = v.midpoint(250));
            }
        }
        let view = Gray::new(&pixels, width, height);
        let mut sampler = Sampler::default();
        let reads = read_gray_retail(view, q, RETAIL_MASK, &mut sampler);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "4002575076905");
    }
}

#[test]
fn a_doubtful_number_is_read_only_if_the_upper_and_the_lower_rows_show_it() {
    let ean13 = b"10100011010100111001001101100010010001011100101010111001010001001010000111010011100101001110101";
    let (mut pixels, width, height) = drawn(3.4, [2, 120], ean13);
    let [right, bottom] = [width - 40, height - 40].map(usize_f64);
    let q = [[40., 40.], [right, 40.], [right, bottom], [40., bottom]];
    let read = |pixels: &[u8]| {
        let mut sampler = Sampler::default();
        let image = Gray::new(pixels, width, height);
        let reads = read_gray_retail(image, q, RETAIL_MASK, &mut sampler);
        reads.into_iter().map(|read| read.text).collect::<Vec<_>>()
    };
    // Noise of 12 gray levels, the same for 60 rows at a time.
    for (rows, seed) in pixels.chunks_mut(60 * width).zip((34_u32..).step_by(77)) {
        for row in rows.chunks_mut(width) {
            let mut random = seed;
            for v in row {
                random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                *v = *v + u8::try_from((random >> 16) % 25).unwrap() - 12;
            }
        }
    }
    assert_eq!(read(&pixels), ["4002575076905"]);
    // Every row is the mean of all bars.
    let bars = &pixels[40 * width..(height - 40) * width];
    let mean: Vec<u8> = (0..width)
        .map(|x| {
            let column = bars.iter().skip(x).step_by(width);
            let sum: usize = column.map(|v| usize::from(*v)).sum();
            u8::try_from(sum / (height - 80)).unwrap()
        })
        .collect();
    assert_eq!(read(&mean.repeat(height)), [""; 0]);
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
        let [right, bottom] = [width - 36, height - 40].map(usize_f64);
        let boxed = Proposal {
            polygon: [[36., 40.], [right, 40.], [right, bottom], [36., bottom]],
            score: 1.,
        };
        for _ in 0..2 {
            let reads = recover_gray_linear(
                gray_image(&pixels, width, height),
                [&boxed],
                &gray_symbologies(BOXES_ONLY),
                &[],
                &mut Vec::new(),
                &mut Sampler::default(),
            );
            let mut texts: Vec<_> = reads.iter().map(|read| read.text.as_str()).collect();
            texts.sort_unstable();
            assert_eq!(texts, expected);
            // Then turned by half a turn, where they read from right to left.
            pixels.reverse();
        }
    }
}

#[test]
fn a_symbol_with_a_check_under_a_spot_of_glare_is_read() {
    let bits = b"11010010000101000110001001110011010001011000110011100101000100011011001011100100111011001100011101011";
    let (clean, width, height) = blurred(bits);
    let [right, bottom] = [width - 36, height - 40].map(usize_f64);
    let boxed = Proposal {
        polygon: [[36., 40.], [right, 40.], [right, bottom], [36., bottom]],
        score: 1.,
    };
    for from in [40, 100, 160] {
        let mut pixels = clean.clone();
        // A quarter of the contrast is left where the spot covers some bars in 48 of 120 rows.
        for row in pixels.chunks_mut(width).skip(40).take(48) {
            for v in &mut row[from..from + 30] {
                *v = v.midpoint(250).midpoint(250);
            }
        }
        let reads = recover_gray_linear(
            gray_image(&pixels, width, height),
            [&boxed],
            &gray_symbologies(BOXES_ONLY),
            &[],
            &mut Vec::new(),
            &mut Sampler::default(),
        );
        assert_eq!(reads.len(), 1, "{from}");
        assert_eq!(reads[0].text, "A1B2C3");
    }
}

/// The texts read in the box of `bits` blurred by half a module where `light` falls on them,
/// given for the share of the box from its left to its right end. The image ends `beside`
/// pixels right of them.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn read_in(light: impl Fn(f64) -> f64, bits: &[u8], beside: usize) -> Vec<String> {
    let (pixels, drawn, height) = drawn(1., [2, 120], bits);
    let [right, bottom] = [drawn - 40, height - 40].map(usize_f64);
    let width = drawn - 40 + beside;
    let rows = pixels
        .chunks(drawn)
        .flat_map(|row| row[..width].iter().enumerate());
    let lit =
        rows.map(|(x, v)| (f64::from(*v) * light((usize_f64(x) - 40.) / (right - 40.))) as u8);
    let pixels: Vec<u8> = lit.collect();
    let boxed = Proposal {
        polygon: [[40., 40.], [right, 40.], [right, bottom], [40., bottom]],
        score: 1.,
    };
    let reads = recover_gray_linear(
        gray_image(&pixels, width, height),
        [&boxed],
        &gray_symbologies(BOXES_ONLY),
        &[],
        &mut Vec::new(),
        &mut Sampler::default(),
    );
    reads.into_iter().map(|read| read.text).collect()
}

#[test]
fn a_symbol_in_uneven_light_is_read() {
    // Code 39 without a check.
    const TAPIR: &[u8] = b"100010111011101010101110111000101110101000101110101110111010001010111010001110101110101011100010100010111011101";
    // A fifth of the light is left in a shadow, which gets dark between two places.
    let shadow = |from: f64, to: f64, x: f64| 1. - 0.8 * ((x - from) / (to - from)).clamp(0., 1.);
    for (bits, text) in [(A1B2C3, "A1B2C3"), (TAPIR, "TAPIR")] {
        for [from, to] in [[0., 1.], [1., 0.], [0.2, 0.3], [0.4, 0.5], [0.6, 0.7]] {
            let read = read_in(|x| shadow(from, to, x), bits, 40);
            assert_eq!(read, [text], "{from}");
        }
    }
    // Where the paper is dark beside the symbol, or the image ends, more bars may lie: that takes
    // a check.
    let both = |x: f64| shadow(0.8, 0.9, 1. - x) * shadow(1.05, 1.07, x);
    for beside in [40, 4] {
        assert_eq!(read_in(both, A1B2C3, beside), ["A1B2C3"]);
        assert_eq!(read_in(both, TAPIR, beside), [""; 0]);
    }
    // The paper goes on as it is at the end of the image.
    let left = |x: f64| shadow(0.2, 0.3, x);
    for beside in 0..5 {
        assert_eq!(read_in(left, A1B2C3, beside), ["A1B2C3"], "{beside}");
    }
}

#[test]
fn bars_of_one_or_two_whole_pixels_read_on_a_tilted_label() {
    const MODULE: f64 = 1.25;
    let bits = b"11010010000101000110001001110011010001011000110011100101000100011011001011100100111011001100011101011";
    let (width, height) = (180, 60);
    let (sin, cos) = 3_f64.to_radians().sin_cos();
    let long = usize_f64(bits.len()) * MODULE;
    let pixels: Vec<u8> = (0..width * height)
        .map(|i| {
            let [x, y] = [i % width, i / width].map(usize_f64);
            let (x, y) = (x - 25., y - 10.);
            let (along, down) = (x * cos + y * sin, y * cos - x * sin);
            let inside = (0. ..long).contains(&along) && (0. ..35.).contains(&down);
            let dark = inside && bits[f64_usize(along / MODULE)] == b'1';
            if dark { 40 } else { 215 }
        })
        .collect();
    let corner = |along: f64, down: f64| {
        [
            25. + along * cos - down * sin,
            10. + along * sin + down * cos,
        ]
    };
    let boxed = Proposal {
        polygon: [
            corner(0., 0.),
            corner(long, 0.),
            corner(long, 35.),
            corner(0., 35.),
        ],
        score: 1.,
    };
    let reads = recover_gray_linear(
        gray_image(&pixels, width, height),
        [&boxed],
        &gray_symbologies(BOXES_ONLY),
        &[],
        &mut Vec::new(),
        &mut Sampler::default(),
    );
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].text, "A1B2C3");
}

/// One box over labels a few modules apart, blurred by most of a module.
#[test]
fn retail_symbols_side_by_side_in_one_box_are_all_read() {
    const EAN8: &str = "1010001011010111101111010110111010101001110111001010001001011100101";
    const UPCE: &str = "101001110100010110010001010011101011110111010101";
    let read = |bits: &str| {
        let (pixels, width, height) = drawn(1.4, [2, 60], bits.as_bytes());
        let [right, bottom] = [width - 40, height - 40].map(usize_f64);
        let q = [[40., 40.], [right, 40.], [right, bottom], [40., bottom]];
        let view = Gray::new(&pixels, width, height);
        let reads = read_gray_retail(view, q, RETAIL_MASK, &mut Sampler::default());
        let mut texts: Vec<_> = reads.into_iter().map(|read| read.text).collect();
        texts.sort_unstable();
        texts
    };
    let gap = "0".repeat(14);
    assert_eq!(read(&[EAN8; 3].join(&gap)), ["96385074"; 3]);
    // The bars of an add-on, and a strip of a neighbor that only looks like a short symbol.
    assert_eq!(
        read(&[EAN8, "1011001101010011"].join("0000000")),
        ["96385074"]
    );
    assert_eq!(read(&[EAN8, &UPCE[..34]].join(&gap)), ["96385074"]);
}

#[test]
fn equal_symbols_above_each_other_in_one_box_are_all_read() {
    const EAN8: &[u8] = b"1010001011010111101111010110111010101001110111001010001001011100101";
    let (mut pixels, width, height) = blurred(EAN8);
    pixels[95 * width..105 * width].fill(188);
    let right = usize_f64(width - 36);
    let whole = [[36., 38.], [right, 38.], [right, 162.], [36., 162.]];
    let image = gray_image(&pixels, width, height);
    let view = Gray::new(&pixels, width, height);
    let mut sampler = Sampler::default();
    let reads = read_gray_retail(view, whole, RETAIL_MASK, &mut sampler);
    assert_eq!(reads.len(), 2);
    for (read, rows) in reads.iter().zip([[40., 95.], [105., 160.]]) {
        assert_eq!(read.text, "96385074");
        let found = [read.polygon[0][1], read.polygon[3][1]];
        assert!((0..2).all(|i| (found[i] - rows[i]).abs() < 1.5));
    }
    // Only the blank rows keep them from being strips of one symbol.
    assert_eq!(
        linear_duplicates::merge_output(reads.clone(), image).len(),
        2
    );
    let (bars, ..) = blurred(EAN8);
    let image = gray_image(&bars, width, height);
    assert_eq!(linear_duplicates::merge_output(reads, image).len(), 1);
}

/// A UPC-E or EAN-8 read centred inside an EAN-13 read is a fragment of that symbol;
/// short reads beside it, and short reads without a longer one, stay.
#[test]
fn short_retail_reads_inside_an_ean13_are_dropped() {
    let read = |format, text: &str, polygon| Read::new(format, text.into(), polygon, 6);
    let ean13 = [[100., 100.], [300., 100.], [300., 160.], [100., 160.]];
    let inside = [[110., 110.], [190., 110.], [190., 150.], [110., 150.]];
    let beside = [[320., 100.], [420., 100.], [420., 160.], [320., 160.]];
    let kept = drop_nested_short_retail(vec![
        read(Format::Ean13, "4751004320552", ean13),
        read(Format::Upce, "17510044", inside),
        read(Format::Upce, "01234565", beside),
        read(Format::Ean8, "96385074", inside),
    ]);
    let texts: Vec<_> = kept.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["4751004320552", "01234565"]);

    let alone = drop_nested_short_retail(vec![read(Format::Ean8, "96385074", inside)]);
    assert_eq!(alone.len(), 1);
}

fn set_runs(sampler: &mut Sampler, speck: bool) {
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
    let image = Gray {
        data: &pixels,
        width: 10,
        height: 10,
    };
    let mut candidate = Candidate::new(
        image,
        [[0., 0.], [9., 0.], [9., 9.], [0., 9.]],
        linear::EAN8,
    );
    candidate.despeckled = true;
    let mut sampler = Sampler::default();
    set_runs(&mut sampler, true);
    assert!(despeckle(&mut candidate, &mut sampler));
    sampler.restore_specks();
    // Full-frame axes and the boxes of Medium never retry.
    candidate.despeckled = false;
    assert!(!despeckle(&mut candidate, &mut sampler));
    candidate.despeckled = true;
    // Rows without specks count as fruitless attempts; a box that no row decoded stops.
    set_runs(&mut sampler, false);
    for _ in 0..SPECK_MISSES {
        assert!(!despeckle(&mut candidate, &mut sampler));
    }
    set_runs(&mut sampler, true);
    assert!(!despeckle(&mut candidate, &mut sampler));
    // Once a row decoded, the box keeps retrying.
    let read = linear::Read::new(Format::Ean8, "96385074".into(), [0, 43], 0.);
    candidate.admit(read, 0., 1., 0.5);
    assert!(despeckle(&mut candidate, &mut sampler));
}

/// On a sheet, the box of a symbol leads to those beside it.
#[test]
fn the_symbols_beside_a_read_one_are_read() {
    const EAN8: &str = "1010001011010111101111010110111010101001110111001010001001011100101";
    let ean13 = "10100011010100111001001101100010010001011100101010111001010001001010000111010011100101001110101";
    let bits = [EAN8, ean13, EAN8].join(&"0".repeat(16));
    let (pixels, width, height) = blurred(bits.as_bytes());
    let view = Gray::new(&pixels, width, height);
    let mut sampler = Sampler::default();
    // The EAN-13 in the middle, two pixels per module.
    let [left, right] = [67. + 16., 67. + 16. + 95.].map(|module| 40. + 2. * module);
    let place = [[left, 40.], [right, 40.], [right, 160.], [left, 160.]];
    for after in [false, true] {
        let mut read =
            |free| super::read_beside(view, place, after, |_| free, RETAIL_MASK, &mut sampler);
        let reads = read(true);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "96385074");
        assert_eq!(read(false).len(), 0);
    }
}

#[test]
fn rows_of_a_label_in_perspective_confirm_one_read() {
    // Bars that spread towards the bottom, so that every row starts further left.
    let half = |y: usize| 80. + 0.4 * usize_f64(y);
    let mut pixels = vec![220; 400 * 120];
    for y in 0..120 {
        for x in 0..400 {
            let along = (usize_f64(x) - 200.) / half(y) * 40. + 40.;
            if (0. ..80.).contains(&along) && along % 4. < 2. {
                pixels[y * 400 + x] = 20;
            }
        }
    }
    let image = Gray {
        data: &pixels,
        width: 400,
        height: 120,
    };
    let quad = [[0., 0.], [400., 0.], [400., 100.], [0., 100.]];
    let mut candidate = Candidate::new(image, quad, linear::CODE128);
    candidate.remaining = 100_000;
    for (row, v) in [(36, 0.36), (43, 0.43), (50, 0.5), (57, 0.57)] {
        let read = linear::Read::new(Format::Code128, "example".into(), [0, 40], 0.);
        let share = half(row) / 400.;
        candidate.admit(read, 0.5 - share, 0.5 + share, v);
    }
    assert_eq!(candidate.observations.len(), 1);
    assert_eq!(candidate.observations[0].read.support, 4);
}

#[test]
fn a_line_of_small_print_is_no_short_symbol() {
    let strokes = b"110011001111000110000110000011100000111101111000111100000110001111000011100111100011111001100110011";
    for high in [12, 24] {
        let expected: &[&str] = if high == 12 { &[] } else { &["05221118"] };
        assert_eq!(read(drawn(0.5, [1, high], strokes), RETAIL_MASK), expected);
    }
}

#[test]
fn strokes_like_half_an_ean13_are_no_upce() {
    // The widths of these bars show the UPC-E 11851714, but its bars would look different.
    let strokes = b"0010011010000001100010000010000001100011010000001100001000011000100000110010001100000010010010100000000101000";
    assert_eq!(read(drawn(0.5, [1, 24], strokes), RETAIL_MASK).len(), 0);
}

/// The element widths of a `DataBar` Limited symbol from Zint 2.16.
#[test]
fn databar_limited_is_read_light_on_dark() {
    const WIDTHS: &[u8] = b"111111111116163111111211123112131113121511311";
    let bars = WIDTHS.iter().zip(b"10".iter().copied().cycle());
    let modules = bars.flat_map(|(&width, bar)| std::iter::repeat_n(bar, (width - b'0').into()));
    let (mut pixels, width, height) = drawn(0.5, [3, 60], &modules.collect::<Vec<u8>>());
    for pixel in &mut pixels {
        *pixel = 255 - *pixel;
    }
    let texts = read((pixels, width, height), formats::DATA_BAR_LIMITED);
    assert_eq!(texts, ["0100000000915328"]);
}
