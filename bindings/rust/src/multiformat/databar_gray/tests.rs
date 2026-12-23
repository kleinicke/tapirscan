use super::*;
use crate::multiformat::bar_patches;
use crate::multiformat::blur::phi;
use crate::multiformat::databar::tests::widths as omni_widths;
use crate::multiformat::expanded::stacked_instance_tests::rows as expanded_rows;

/// How a symbol is drawn: pixels per module, blur in modules, turn in degrees and drop
/// of its rows per pixel across the bars.
#[derive(Clone, Copy, Debug)]
struct View {
    module: f32,
    blur: f32,
    degrees: f32,
    slope: f32,
}

/// A row of a symbol: its elements in modules, the first a bar, and its height in modules.
pub(crate) type Printed = (Vec<u8>, f32);

/// The image of the rows of a symbol, one under the other, in the middle of a light page.
fn render(rows: &[Printed], view: View) -> (Vec<u8>, [usize; 2]) {
    let modules = |row: &Printed| row.0.iter().map(|&w| f32::from(w)).sum::<f32>();
    let wide = rows.iter().map(modules).fold(0., f32::max);
    let high: f32 = rows.iter().map(|row| row.1).sum();
    let side = f32_usize((wide.hypot(high) + 16.) * view.module);
    let (sin, cos) = view.degrees.to_radians().sin_cos();
    let darkness = |i: usize| {
        let [x, y] = [i % side, i / side].map(|v| usize_f32(v) + 0.5 - usize_f32(side) / 2.);
        let u = (x * cos + y * sin) / view.module;
        let v = (y * cos - x * sin) / view.module - view.slope * u + high / 2.;
        let (u, inside) = (u + wide / 2., |v: f32, [from, to]: [f32; 2]| {
            phi((v - from) / view.blur) - phi((v - to) / view.blur)
        });
        let mut top = 0.;
        let mut dark = 0.;
        for (widths, height) in rows {
            let share = inside(v, [top, top + height]);
            top += height;
            let mut at = 0.;
            for (k, &width) in widths.iter().enumerate() {
                let end = at + f32::from(width);
                if k % 2 == 0 {
                    dark += share * inside(u, [at, end]);
                }
                at = end;
            }
        }
        dark
    };
    let gray = (0..side * side)
        .map(|i| f32_u8(230. - 190. * darkness(i)))
        .collect();
    (gray, [side; 2])
}

const SLOPES: [f32; 3] = [0., 0.08, -0.08];

/// What is read on all patches of the image; the same symbol may lie on two of them.
fn texts(gray: &[u8], size: [usize; 2], mask: u64, mut left: f32) -> Vec<String> {
    let patches = bar_patches::find(gray, size, &[]);
    let reads = patches
        .iter()
        .flat_map(|patch| read(gray, size, patch, mask, &SLOPES, &mut left, &mut Vec::new()));
    let mut texts: Vec<String> = reads.map(|read| read.text).collect();
    texts.dedup();
    texts
}

/// Two printed rows with the separator between them, as gray as its checks blur to.
fn stacked(rows: &[Vec<u8>], heights: [f32; 2]) -> Vec<Printed> {
    let row = |(row, height): (&Vec<u8>, f32)| (row.clone(), height);
    let mut out: Vec<Printed> = rows.iter().zip(heights).map(row).collect();
    out.insert(1, (Vec::new(), 1.));
    out
}

#[test]
fn reads_modules_little_wider_than_a_pixel() {
    let [left, right] = omni_widths([100, 200, 300, 400]);
    let mut single = left[..left.len() - 1].to_vec();
    single.extend(&right[2..]);
    let expanded = expanded_rows();
    let symbols = [
        (DATA_BAR, vec![(single, 33.)]),
        (DATA_BAR, stacked(&[left.clone(), right.clone()], [7., 9.])),
        (DATA_BAR, stacked(&[left, right], [33., 33.])),
        (DATA_BAR_EXPANDED, stacked(&expanded, [34., 34.])),
    ];
    for (format, rows) in &symbols {
        let mut seen = Vec::new();
        for (blur, degrees, slope) in [
            (0.1, 0., 0.),
            (0.5, 0., 0.),
            (0.5, 17., 0.),
            (0.5, 90., 0.),
            (0.5, 200., 0.),
            (0.5, -30., 0.09),
        ] {
            let view = View {
                module: 1.7,
                blur,
                degrees,
                slope,
            };
            let (gray, size) = render(rows, view);
            let read = texts(&gray, size, DATA_BAR | DATA_BAR_EXPANDED, 1e6);
            assert_eq!(read.len(), 1, "{format} {view:?} {read:?}");
            seen.extend(read);
        }
        assert!(seen.iter().all(|text| *text == seen[0]), "{seen:?}");
    }
}

#[test]
fn stops_at_the_limit_of_pixels() {
    let expanded = expanded_rows();
    let view = View {
        module: 1.4,
        blur: 0.5,
        degrees: 0.,
        slope: 0.,
    };
    let (gray, size) = render(&stacked(&expanded, [34., 34.]), view);
    assert_eq!(texts(&gray, size, DATA_BAR_EXPANDED, 1.).len(), 0);
}

#[test]
fn low_tilted_rows_are_read_with_their_own_slope() {
    let rows = stacked(&omni_widths([100, 200, 300, 400]), [7., 9.]);
    let view = View {
        module: 1.7,
        blur: 0.5,
        degrees: 0.,
        slope: 0.09,
    };
    let (gray, size) = render(&rows, view);
    let patch = &bar_patches::find(&gray, size, &[])[0];
    let reads = |slopes: &[f32]| {
        read(
            &gray,
            size,
            patch,
            DATA_BAR,
            slopes,
            &mut 1e6,
            &mut Vec::new(),
        )
    };
    assert_eq!(reads(&SLOPES[..1]).len(), 0);
    let tilted = reads(&SLOPES);
    assert_eq!(tilted.len(), 1);
}

/// The reads of a symbol seen on these rows.
fn seen_on(lines: impl IntoIterator<Item = usize>) -> Vec<Detection> {
    let [left, right] = omni_widths([100, 200, 300, 400]);
    let widths = [1, 1].iter().chain(&left[1..left.len() - 1]);
    let widths = widths.chain(&right[2..]);
    let row = Line {
        format: DATA_BAR,
        start: 0.,
        runs: widths.map(|&width| f32::from(width) * 5.).collect(),
        first_black: false,
    };
    let mut symbols = Symbols::default();
    for line in lines {
        symbols.observe(&row, line, usize_f32(line) * SCALE);
    }
    symbols.finish()
}

#[test]
fn three_rows_show_a_symbol() {
    assert_eq!(seen_on(4..6).len(), 0);
    assert_eq!(seen_on(4..7).len(), 1);
}

#[test]
fn rows_far_apart_belong_to_two_symbols() {
    assert_eq!(seen_on((0..20).chain(24..40)).len(), 1);
    let two = seen_on((0..20).chain(30..50));
    assert_eq!(two.len(), 2);
    assert_eq!(two[0].text, two[1].text);
    assert!(two[0].polygon[2][1] < two[1].polygon[0][1]);
}

#[test]
fn parts_of_a_symbol_are_one_symbol() {
    let rows = stacked(&omni_widths([100, 200, 300, 400]), [33., 33.]);
    let view = View {
        module: 1.7,
        blur: 0.5,
        degrees: 0.,
        slope: 0.,
    };
    let (gray, size) = render(&rows, view);
    let patch = &bar_patches::find(&gray, size, &[])[0];
    let (mut left, mut known) = (1e6, Vec::new());
    let whole = &read(&gray, size, patch, DATA_BAR, &SLOPES, &mut left, &mut known)[0];
    // Rows from `top` to `bottom` in the middle that drop by `drop` over 200 pixels.
    let part = |top: f32, bottom: f32, drop: f32| Detection {
        polygon: [
            [0., top - drop / 2.],
            [200., top + drop / 2.],
            [200., bottom + drop / 2.],
            [0., bottom - drop / 2.],
        ],
        ..whole.clone()
    };
    let read = part(100., 120., 0.);
    for other in [
        part(90., 130., 16.),
        part(105., 110., -16.),
        part(122., 130., 16.),
        part(80., 97., -16.),
    ] {
        assert!(same_symbol(&read, &other) && same_symbol(&other, &read));
    }
    // The next label below, and another symbol on the same place.
    assert!(!same_symbol(&read, &part(128., 148., 0.)));
    let text = "another".into();
    assert!(!same_symbol(
        &read,
        &Detection {
            text,
            ..read.clone()
        }
    ));
}
