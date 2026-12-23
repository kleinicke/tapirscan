use super::*;
#[test]
fn explicit_unread_regions_survive_without_diagnostics() {
    let q = [[0., 0.], [2., 0.], [2., 1.], [0., 1.]];
    let read = Read::ean13([0; 13], q, 4);
    let unread = Region::unknown(q.map(|[x, y]| [x + 3., y]));
    let pixels = [255_u8; 64];
    let image = Image {
        data: &pixels,
        width: 8,
        height: 8,
        channels: 1,
        stride: 8,
    };
    let start = crate::timer::Timer::start();
    let options = ScanOptions::default();
    let mut result = ranked_result(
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
    assert!(result.has_finite_geometry());
    result.undecoded[0].polygon[1][0] = f64::NAN;
    assert!(!result.has_finite_geometry());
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
