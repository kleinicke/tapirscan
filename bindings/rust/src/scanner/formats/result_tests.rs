use super::*;
use crate::UndecodedRegion;
#[test]
fn explicit_unread_regions_survive_without_diagnostics() {
    let q = [[0., 0.], [2., 0.], [2., 1.], [0., 1.]];
    let read = Read::ean13([0; 13], q, 4);
    let unread = Region::unknown(q.map(|[x, y]| [x + 3., y]));
    let pixels = [255_u8; 64];
    let image = Gray {
        data: &pixels,
        width: 8,
        height: 8,
    };
    let start = crate::timer::Timer::start();
    let options = ScanOptions::default();
    let result = ranked_result(
        image,
        vec![read],
        vec![unread],
        false,
        None,
        options,
        &start,
    );
    assert_eq!(result.barcodes.len(), 1);
    assert_eq!(result.undecoded.len(), 1);
    assert!((result.undecoded[0].polygon[0][0] - 3.).abs() < f64::EPSILON);
    assert!(result.undecoded[0].format.is_none());
    assert!(result.diagnostics.is_none());
}

#[test]
fn an_outline_without_a_place_takes_no_other_with_it() {
    let q = [[0., 0.], [2., 0.], [2., 1.], [0., 1.]];
    let mut nowhere = q;
    nowhere[1][0] = f64::NAN;
    let mut result = EngineScan {
        barcodes: [q, nowhere]
            .map(|q| Read::ean13([0; 13], q, 4).into_public())
            .into(),
        undecoded: [nowhere, q]
            .map(|polygon| UndecodedRegion {
                format: None,
                polygon,
            })
            .into(),
        diagnostics: None,
    };
    result.drop_placeless();
    let reads = result.barcodes.iter().map(|read| read.polygon);
    let regions = result.undecoded.iter().map(|region| region.polygon);
    assert_eq!(reads.chain(regions).collect::<Vec<_>>(), [q, q]);
}

#[test]
fn a_read_covers_a_box_around_it_but_not_one_of_several_labels() {
    let at = |from: [f64; 2], to: [f64; 2]| [from, [to[0], from[1]], to, [from[0], to[1]]];
    let read = at([20., 20.], [120., 60.]);
    for (from, to, covered) in [
        // The box of the whole label, and one of only a part of the bars.
        ([5., 10.], [135., 75.], true),
        ([25., 25.], [80., 50.], true),
        // Three labels above each other, and two beside each other.
        ([20., -30.], [120., 110.], false),
        ([20., 20.], [240., 60.], false),
    ] {
        assert_eq!(covers(&read, &at(from, to)), covered, "{from:?} {to:?}");
    }
}

#[test]
fn an_msi_symbol_that_the_border_cuts_is_no_read() {
    // Four digits of two pixels a module: 110 pixels wide.
    let cuts = |format: Format, left: f64, width: usize| {
        let right = left + 110.;
        let q = [[left, 20.], [right, 20.], [right, 60.], [left, 60.]];
        let pixels = vec![255; width * 80];
        is_cut(format, 4, &q, Gray::new(&pixels, width, 80))
    };
    for (left, width, cut) in [
        (2., 200, true),
        (87., 200, true),
        (45., 200, false),
        // In the narrow bar behind a wide space, and with more paper than that.
        (5., 200, true),
        (85., 200, true),
        (8., 200, false),
        (82., 200, false),
        // An image tight around the whole symbol.
        (2., 114, false),
    ] {
        let msi = cuts(Format::MsiPlessey, left, width);
        assert_eq!(msi, cut, "{left} {width}");
        // Other formats have a check or patterns of their own at the ends.
        assert!(!cuts(Format::Code128, left, width));
    }
}
