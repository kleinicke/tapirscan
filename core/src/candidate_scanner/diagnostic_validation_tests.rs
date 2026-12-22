use super::*;
#[test]
fn profile_export_rejects_invalid_paths() {
    let pixels = vec![255; 64 * 64];
    let im = ImageView::new(&pixels, 64, 64, 1, 64).unwrap();
    let q = [[0., 0.], [64., 0.], [64., 64.], [0., 64.]];
    let mut e = CandidateScanner::default();
    for (axis, f) in [(2, 0.5), (0, f64::NAN), (0, -0.01), (1, 1.01)] {
        assert!(e.source_profile(im, q, axis, f).is_err());
    }
}

#[test]
fn segment_sampling_rejects_invalid_paths() {
    let pixels = [0; 100];
    let im = ImageView::new(&pixels, 10, 10, 1, 10).unwrap();
    let m = scan::transform([[0., 0.], [10., 0.], [10., 10.], [0., 10.]])
        .unwrap()
        .0;
    let mut e = CandidateScanner::default();
    let mut sample = |axis, fraction, lo, hi, count| {
        e.sample_segment(
            im,
            m,
            axis,
            fraction,
            lo,
            hi,
            count,
            false,
            &mut Work::default(),
        )
    };
    assert!(sample(0, 0.5, 0., 1., 64).is_ok());
    for (axis, fraction, lo, hi, count) in [
        (2, 0.5, 0., 1., 64),
        (0, f64::NAN, 0., 1., 64),
        (0, 1.01, 0., 1., 64),
        (0, 0.5, f64::NAN, 1., 64),
        (0, 0.5, 0., f64::INFINITY, 64),
        (0, 0.5, 1., 1., 64),
        (0, 0.5, 0., 1., 63),
        (0, 0.5, 0., 1., 4097),
    ] {
        assert!(matches!(
            sample(axis, fraction, lo, hi, count),
            Err(Error::Path)
        ));
    }
}
