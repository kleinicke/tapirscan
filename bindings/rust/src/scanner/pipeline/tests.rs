use super::*;
use crate::multiformat::gray_ean;

#[test]
fn optional_bands_keep_two_separated_copies_but_not_two_bands_of_one_copy() {
    let digits = [5, 9, 0, 1, 2, 3, 4, 1, 2, 3, 4, 5, 7];
    let bits = gray_ean::encode(&digits);
    let width = 400;
    let height = 100;
    let mut pixels = vec![255; width * height];
    for y in (5..35).chain(55..85) {
        for (module, bit) in bits.iter().enumerate() {
            if *bit > 0.5 {
                pixels[y * width + 50 + module * 3..y * width + 53 + module * 3].fill(0);
            }
        }
    }
    let image = Gray {
        data: &pixels,
        width,
        height,
    };
    let mut reads = Reads::default();
    let bands = [(13., 6), (23., 5), (63., 4)].map(|(top, support)| {
        let band = [[50., top], [335., top], [335., top + 4.], [50., top + 4.]];
        Read::ean13(digits, band, support)
    });
    reads.admit(image, bands.into());
    let support: Vec<_> = reads.long.iter().map(|read| read.support).collect();
    assert_eq!(support, [6, 4]);
}

#[test]
fn a_box_is_open_beside_the_symbol_read_in_it() {
    let read = |left: f64, right: f64| [[left, 0.], [right, 0.], [right, 50.], [left, 50.]];
    let quad = [[0., 0.], [400., 0.], [400., 50.], [0., 50.]];
    let open = |reads: &[Quad], others: &[Quad]| -> Vec<[f64; 2]> {
        let parts = beside(&quad, reads, others).into_iter();
        parts.map(|q| [q[0][0], q[1][0]]).collect()
    };
    assert_eq!(open(&[], &[]), [[0., 400.]]);
    assert_eq!(open(&[read(10., 250.)], &[]), [[250., 400.]]);
    assert_eq!(open(&[read(130., 280.)], &[]), [[0., 130.], [280., 400.]]);
    assert_eq!(open(&[read(10., 390.)], &[]).len(), 0);
    // A low read of another format may be the linear part of a composite.
    let low = read(10., 250.).map(|[x, y]| [x, y * 0.2]);
    assert_eq!(open(&[low], &[]), [[0., 400.]]);
    assert_eq!(open(&[], &[low]), [[250., 400.]]);
}

#[test]
fn only_an_unread_first_box_comes_again_sheared() {
    let [width, height] = [400, 160];
    let boxes = |check: u8| {
        let digits = [5, 9, 0, 1, 2, 3, 4, 1, 2, 3, 4, 5, check];
        let bits = crate::multiformat::gray_ean::encode(&digits);
        let mut pixels = vec![255; width * height];
        for y in 30..130 {
            for (module, bit) in bits.iter().enumerate() {
                if *bit > 0.5 {
                    pixels[y * width + 50 + module * 3..][..3].fill(0);
                }
            }
        }
        let image = Gray::new(&pixels, width, height);
        let formats = crate::multiformat::formats::EAN13;
        let retail = scan(
            image,
            formats,
            false,
            &[],
            Vec::new(),
            &mut Sampler::default(),
        );
        (retail.reads.long.len(), retail.boxes.proposals.len())
    };
    assert_eq!(boxes(7), (1, 1));
    // The same bars with a wrong check digit.
    assert_eq!(boxes(8), (0, 2));
}

/// Even stripes hold no retail symbol, but a symbol of repeated characters looks like them.
#[test]
fn boxes_on_textures_are_kept_apart() {
    let [width, height] = [400, 160];
    let mut pixels = vec![255; width * height];
    for y in 30..130 {
        for stripe in 0..40 {
            pixels[y * width + 40 + stripe * 8..][..4].fill(0);
        }
    }
    let image = Gray::new(&pixels, width, height);
    let formats = crate::multiformat::formats::EAN13;
    let retail = scan(
        image,
        formats,
        false,
        &[],
        Vec::new(),
        &mut Sampler::default(),
    );
    assert!(retail.boxes.proposals.is_empty() && !retail.textures.is_empty());
}

#[test]
fn a_box_that_reaches_into_a_read_label_still_reads_its_own() {
    // Two equal EAN-8 labels above each other.
    let bits = b"1010001011010111101111010110111010101001110111001010001001011100101";
    let [width, height] = [301, 200];
    let mut pixels = vec![255; width * height];
    for y in (10..80).chain(90..190) {
        for (module, bit) in bits.iter().enumerate() {
            if *bit == b'1' {
                pixels[y * width + 50 + module * 3..][..3].fill(0);
            }
        }
    }
    let image = Gray::new(&pixels, width, height);
    let boxes = [[10., 80.], [25., 190.]].map(|[top, bottom]| Proposal {
        polygon: [[50., top], [251., top], [251., bottom], [50., bottom]],
        score: 1.,
    });
    let mut reads = Reads::default();
    let formats = crate::multiformat::formats::EAN8;
    let sampler = &mut Sampler::default();
    reads.scan_gray(image, formats, &[], [&boxes, &[]], sampler);
    let middle = |read: &Read| f64::midpoint(read.polygon[0][1], read.polygon[3][1]);
    let mut found: Vec<_> = reads.short.iter().map(middle).collect();
    found.sort_by(f64::total_cmp);
    assert_eq!(found.len(), 2);
    assert!(
        (found[0] - 45.).abs() < 5. && (found[1] - 140.).abs() < 5.,
        "{found:?}"
    );
}
