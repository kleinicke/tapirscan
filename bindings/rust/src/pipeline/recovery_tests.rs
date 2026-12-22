use super::*;

#[test]
fn optional_bands_keep_two_separated_copies_but_not_two_bands_of_one_copy() {
    let digits = [5, 9, 0, 1, 2, 3, 4, 1, 2, 3, 4, 5, 7];
    let bits = barcode_research_core::ean::encode(&digits);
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
    let image = Image {
        data: &pixels,
        width,
        height,
        channels: 1,
        stride: width,
    };
    let mut scan = super::super::ScanResult {
        frame: barcode_research_core::frame::Frame {
            candidates: Vec::new(),
            barcodes: Vec::new(),
            reconciliation: barcode_research_core::frame::ReconciliationWork::default(),
            unfinished: false,
        },
        errors: Vec::new(),
    };
    let reads = [(13., 6), (23., 5), (63., 4)].map(|(top, support)| {
        super::super::read::Read::primary(
            digits,
            [[50., top], [335., top], [335., top + 4.], [50., top + 4.]],
            support,
            0,
            Vec::new(),
        )
    });
    admit_primary_reads(image, &mut scan, Vec::new(), reads).unwrap();
    assert_eq!(scan.frame.barcodes.len(), 2);
    assert_eq!(scan.frame.barcodes[0].detection.support, 6);
    assert_eq!(scan.frame.barcodes[1].detection.support, 4);
}
