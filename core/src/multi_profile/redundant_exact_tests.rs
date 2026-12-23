use super::*;
#[test]
fn exact_geometry_key_rejects_near_equal_polarity_shape_nan() {
    let i = [(0, 10, false), (10, 20, true)];
    let f = [(0., 10., false), (10., 20., true)];
    assert!(exact_same_runs(&i, &f));
    let mut near = f;
    near[1].1 = f64::from_bits(20f64.to_bits() + 1);
    assert!(!exact_same_runs(&i, &near));
    let mut polarity = f;
    polarity[1].2 = false;
    assert!(!exact_same_runs(&i, &polarity));
    assert!(!exact_same_runs(&i, &f[..1]));
    let mut nan = f;
    nan[0].0 = f64::NAN;
    assert!(!exact_same_runs(&i, &nan));
    let mut signed = f;
    signed[0].0 = -0.;
    assert!(!exact_same_runs(&i, &signed));
}
