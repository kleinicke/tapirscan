//! Refine an already decoded linear symbol using bar direction and cross-row
//! texture continuity. This never creates a payload or merges by text alone.
use crate::Detection;
type Quad = [[f32; 2]; 4];
fn pixel(image: &[u8], width: usize, height: usize, x: f32, y: f32) -> Option<f32> {
    if x < 0.
        || y < 0.
        || x >= crate::numeric::usize_f32(width - 1)
        || y >= crate::numeric::usize_f32(height - 1)
    {
        return None;
    }
    let xx = crate::numeric::f32_usize(x.floor());
    let yy = crate::numeric::f32_usize(y.floor());
    let fx = x - crate::numeric::usize_f32(xx);
    let fy = y - crate::numeric::usize_f32(yy);
    let at = yy * width + xx;
    Some(
        (f32::from(image[at]) * (1. - fx) + f32::from(image[at + 1]) * fx) * (1. - fy)
            + (f32::from(image[at + width]) * (1. - fx) + f32::from(image[at + width + 1]) * fx)
                * fy,
    )
}
#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
fn pixels4(
    image: &[u8],
    width: usize,
    height: usize,
    x: core::arch::wasm32::v128,
    y: core::arch::wasm32::v128,
) -> Option<[f32; 4]> {
    use core::arch::wasm32::{
        f32x4, f32x4_add, f32x4_extract_lane, f32x4_floor, f32x4_ge, f32x4_lt, f32x4_mul,
        f32x4_splat, f32x4_sub, i32x4_all_true, v128_and,
    };
    let valid = v128_and(
        v128_and(
            f32x4_ge(x, f32x4_splat(0.)),
            f32x4_lt(x, f32x4_splat(crate::numeric::usize_f32(width - 1))),
        ),
        v128_and(
            f32x4_ge(y, f32x4_splat(0.)),
            f32x4_lt(y, f32x4_splat(crate::numeric::usize_f32(height - 1))),
        ),
    );
    if !i32x4_all_true(valid) {
        return None;
    }
    let floor_x = f32x4_floor(x);
    let floor_y = f32x4_floor(y);
    let left = [
        f32x4_extract_lane::<0>(floor_x),
        f32x4_extract_lane::<1>(floor_x),
        f32x4_extract_lane::<2>(floor_x),
        f32x4_extract_lane::<3>(floor_x),
    ]
    .map(crate::numeric::f32_usize);
    let top = [
        f32x4_extract_lane::<0>(floor_y),
        f32x4_extract_lane::<1>(floor_y),
        f32x4_extract_lane::<2>(floor_y),
        f32x4_extract_lane::<3>(floor_y),
    ]
    .map(crate::numeric::f32_usize);
    let offsets: [usize; 4] = std::array::from_fn(|i| top[i] * width + left[i]);
    let read = |offset: usize| {
        f32x4(
            f32::from(image[offsets[0] + offset]),
            f32::from(image[offsets[1] + offset]),
            f32::from(image[offsets[2] + offset]),
            f32::from(image[offsets[3] + offset]),
        )
    };
    let fx = f32x4_sub(x, floor_x);
    let fy = f32x4_sub(y, floor_y);
    let ix = f32x4_sub(f32x4_splat(1.), fx);
    let iy = f32x4_sub(f32x4_splat(1.), fy);
    let upper = f32x4_add(f32x4_mul(read(0), ix), f32x4_mul(read(1), fx));
    let lower = f32x4_add(f32x4_mul(read(width), ix), f32x4_mul(read(width + 1), fx));
    let value = f32x4_add(f32x4_mul(upper, iy), f32x4_mul(lower, fy));
    Some([
        f32x4_extract_lane::<0>(value),
        f32x4_extract_lane::<1>(value),
        f32x4_extract_lane::<2>(value),
        f32x4_extract_lane::<3>(value),
    ])
}
/// Cosine of the angle between a scanline and the bar normal from which
/// [`refine_retail`] takes the symbol as rotated: four degrees.
const ROTATED: f32 = 0.9976;
/// Cosine of eight degrees: bar angle estimates further apart than this cannot
/// both be right.
const ALIASED: f32 = 0.9903;
/// Direction of the dominant gradient inside `quad`, sampled on `columns` by
/// `rows` points: the normal of its bars. `None` without one clear direction.
fn bar_normal(
    image: &[u8],
    width: usize,
    height: usize,
    quad: Quad,
    [columns, rows]: [u16; 2],
) -> Option<f32> {
    let edge = [quad[1][0] - quad[0][0], quad[1][1] - quad[0][1]];
    let side = [quad[3][0] - quad[0][0], quad[3][1] - quad[0][1]];
    let mut xx = 0_f64;
    let mut yy = 0_f64;
    let mut xy = 0_f64;
    for j in 0..rows {
        for i in 0..columns {
            let u = (f32::from(i) + 0.5) / f32::from(columns);
            let v = (f32::from(j) + 0.5) / f32::from(rows);
            let x = crate::numeric::f32_isize((quad[0][0] + edge[0] * u + side[0] * v).round());
            let y = crate::numeric::f32_isize((quad[0][1] + edge[1] * u + side[1] * v).round());
            if x < 1 || y < 1 || x >= (width).cast_signed() - 1 || y >= (height).cast_signed() - 1 {
                continue;
            }
            let at = (y).cast_unsigned() * width + (x).cast_unsigned();
            let dx = f64::from(image[at + 1]) - f64::from(image[at - 1]);
            let dy = f64::from(image[at + width]) - f64::from(image[at - width]);
            xx += dx * dx;
            yy += dy * dy;
            xy += dx * dy;
        }
    }
    if (xx - yy).hypot(2. * xy) < f64::midpoint(xx, yy) || xx + yy < 100. {
        return None;
    }
    Some(crate::numeric::f64_f32(0.5 * (2. * xy).atan2(xx - yy)))
}
pub(crate) fn refine(image: &[u8], width: usize, height: usize, quad: Quad) -> Quad {
    refine_axes(image, width, height, quad, false)
}
pub(crate) fn refine_retail(image: &[u8], width: usize, height: usize, quad: Quad) -> Quad {
    refine_axes(image, width, height, quad, true)
}
#[expect(
    clippy::too_many_lines,
    reason = "Axis refinement deliberately shares accumulated moments and ordered fallbacks; the sampling sequence must remain unchanged."
)]
fn refine_axes(image: &[u8], width: usize, height: usize, quad: Quad, preserve_axis: bool) -> Quad {
    if width < 3 || height < 3 {
        return quad;
    }
    let edge = [quad[1][0] - quad[0][0], quad[1][1] - quad[0][1]];
    let side = [quad[3][0] - quad[0][0], quad[3][1] - quad[0][1]];
    let length = edge[0].hypot(edge[1]);
    let original_height = side[0].hypot(side[1]);
    if length < 30. {
        return quad;
    }
    let Some(mut theta) = bar_normal(image, width, height, quad, [64, 5]) else {
        return quad;
    };
    let turned = |theta: f32| (theta.cos() * edge[0] + theta.sin() * edge[1]).abs() / length;
    // A few hundred samples can fall into step with the bars and report a wrong
    // angle. A turn away from the scanline is checked on a denser grid, which
    // replaces the estimate only when the two clearly disagree.
    if turned(theta) < ROTATED {
        let Some(dense) = bar_normal(image, width, height, quad, [257, 17]) else {
            return quad;
        };
        if (dense - theta).cos().abs() < ALIASED {
            theta = dense;
        }
    }
    if theta.cos() * edge[0] + theta.sin() * edge[1] < 0. {
        theta += std::f32::consts::PI;
    }
    let cosine = theta.cos();
    let rotation_sine = theta.sin();
    let agreement = (cosine * edge[0] + rotation_sine * edge[1]) / length;
    if agreement < 0.85 {
        return quad;
    }
    // A valid scanline need not be perpendicular to the bars, especially on
    // curved labels. Preserve its endpoints; extend along the bar direction
    // instead of rotating the decoded span away from the actual symbol. Bars
    // more than four degrees off are those of a rotated symbol, whose box
    // follows them.
    let (cosine, rotation_sine, axis_width, shear) = if preserve_axis && agreement > ROTATED {
        let u = [edge[0] / length, edge[1] / length];
        let shear = (cosine * u[1] - rotation_sine * u[0]) / agreement;
        (u[0], u[1], length, shear)
    } else {
        (cosine, rotation_sine, length * agreement, 0.)
    };
    let center = quad
        .iter()
        .fold([0_f32, 0.], |a, p| [a[0] + p[0] * 0.25, a[1] + p[1] * 0.25]);
    let a = center[0] * cosine + center[1] * rotation_sine;
    let b = -center[0] * rotation_sine + center[1] * cosine;
    let sample_count = crate::numeric::f32_usize(axis_width.ceil()).clamp(64, 256);
    let a0 = a - axis_width * 0.5;
    let along_samples: Vec<f32> = (0..sample_count)
        .map(|i| {
            a0 + axis_width * (crate::numeric::usize_f32(i) + 0.5)
                / crate::numeric::usize_f32(sample_count)
        })
        .collect();
    let profile = |cross: f32, output: &mut Vec<f32>| -> bool {
        output.clear();
        let shear_offset = shear * (cross - b);
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        let remaining = {
            use core::arch::wasm32::{f32x4, f32x4_add, f32x4_mul, f32x4_splat, f32x4_sub};
            let (chunks, remainder) = along_samples.as_chunks::<4>();
            for chunk in chunks {
                let along = f32x4_add(
                    f32x4(chunk[0], chunk[1], chunk[2], chunk[3]),
                    f32x4_splat(shear_offset),
                );
                let x = f32x4_sub(
                    f32x4_mul(along, f32x4_splat(cosine)),
                    f32x4_splat(cross * rotation_sine),
                );
                let y = f32x4_add(
                    f32x4_mul(along, f32x4_splat(rotation_sine)),
                    f32x4_splat(cross * cosine),
                );
                let Some(values) = pixels4(image, width, height, x, y) else {
                    return false;
                };
                output.extend_from_slice(&values);
            }
            remainder
        };
        #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
        let remaining = &along_samples;
        for &base_along in remaining {
            let along = base_along + shear_offset;
            let Some(value) = pixel(
                image,
                width,
                height,
                along * cosine - cross * rotation_sine,
                along * rotation_sine + cross * cosine,
            ) else {
                return false;
            };
            output.push(value);
        }
        true
    };
    let mut reference = Vec::with_capacity(sample_count);
    if !profile(b, &mut reference) {
        return quad;
    }
    let mean = reference.iter().sum::<f32>() / crate::numeric::usize_f32(sample_count);
    let reference: Vec<_> = reference.iter().map(|v| v - mean).collect();
    let variance = reference.iter().map(|v| v * v).sum::<f32>();
    if variance < crate::numeric::usize_f32(sample_count) * 36. {
        return quad;
    }
    let continuous = |row: &[f32], shift: isize| -> Option<isize> {
        let mean = row.iter().sum::<f32>() / crate::numeric::usize_f32(sample_count);
        let var = row.iter().map(|v| (v - mean).powi(2)).sum::<f32>();
        if var <= variance * 0.025 {
            return None;
        }
        let correlation = |offset: isize| {
            if offset == 0 {
                let cov = reference
                    .iter()
                    .zip(row)
                    .map(|(&r, &v)| r * (v - mean))
                    .sum::<f32>();
                return cov / (variance * var).sqrt().max(1.);
            }
            let mut cov = 0_f32;
            let mut reference_var = 0_f32;
            let mut row_var = 0_f32;
            for (i, &r) in reference.iter().enumerate() {
                let j = (i).cast_signed() + offset;
                if j >= 0 && j < (sample_count).cast_signed() {
                    let d = row[(j).cast_unsigned()] - mean;
                    cov += r * d;
                    reference_var += r * r;
                    row_var += d * d;
                }
            }
            cov / (reference_var * row_var).sqrt().max(1.)
        };
        let mut best = (correlation(shift), shift);
        if best.0 < 0.8 {
            for offset in [shift - 1, shift + 1] {
                if offset.abs() > (sample_count / 12).cast_signed() {
                    continue;
                }
                let score = correlation(offset);
                if score > best.0 {
                    best = (score, offset);
                }
            }
        }
        (best.0 > 0.4).then_some(best.1)
    };
    let step = (axis_width / 400.).clamp(1., 3.);
    let extent = |direction: f32| {
        let mut last = b;
        let mut misses = 0;
        let mut shift = 0;
        let mut row = Vec::with_capacity(sample_count);
        for i in 1..=crate::numeric::f32_usize(
            (crate::numeric::usize_f32(width).hypot(crate::numeric::usize_f32(height)) / step)
                .ceil(),
        ) {
            let cross = b + direction * crate::numeric::usize_f32(i) * step;
            if !profile(cross, &mut row) {
                break;
            }
            if let Some(next_shift) = continuous(&row, shift) {
                shift = next_shift;
                last = cross;
                misses = 0;
            } else {
                misses += 1;
                if misses >= 2 {
                    break;
                }
            }
        }
        last + direction * step * 0.5
    };
    let top = extent(-1.);
    let bottom = extent(1.);
    if bottom - top < original_height * 0.75 || bottom - top < 2. {
        return quad;
    }
    [
        [a0, top],
        [a0 + axis_width, top],
        [a0 + axis_width, bottom],
        [a0, bottom],
    ]
    .map(|[along, cross]| {
        let along = along + shear * (cross - b);
        [
            along * cosine - cross * rotation_sine,
            along * rotation_sine + cross * cosine,
        ]
    })
}

fn join_partial(first_detection: &Detection, second_detection: &Detection) -> Option<Quad> {
    if !matches!(
        first_detection.format.as_str(),
        "EAN13" | "UPCA" | "EAN8" | "UPCE" | "Code128" | "Code39" | "Code93" | "ITF" | "Codabar"
    ) {
        return None;
    }
    let axis = [
        first_detection.polygon[1][0] - first_detection.polygon[0][0],
        first_detection.polygon[1][1] - first_detection.polygon[0][1],
    ];
    let other = [
        second_detection.polygon[1][0] - second_detection.polygon[0][0],
        second_detection.polygon[1][1] - second_detection.polygon[0][1],
    ];
    let length = axis[0].hypot(axis[1]);
    let other_length = other[0].hypot(other[1]);
    if length < 20.
        || other_length < 20.
        || (axis[0] * other[0] + axis[1] * other[1]).abs() < length * other_length * 0.995
    {
        return None;
    }
    let cosine = axis[0] / length;
    let sine = axis[1] / length;
    let project = |q: &Quad| {
        q.iter().fold(
            [
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
            ],
            |mut bounds, p| {
                let x = p[0] * cosine + p[1] * sine;
                let y = -p[0] * sine + p[1] * cosine;
                bounds[0] = bounds[0].min(x);
                bounds[1] = bounds[1].max(x);
                bounds[2] = bounds[2].min(y);
                bounds[3] = bounds[3].max(y);
                bounds
            },
        )
    };
    let first = project(&first_detection.polygon);
    let second = project(&second_detection.polygon);
    let along_overlap = first[1].min(second[1]) - first[0].max(second[0]);
    if along_overlap < (first[1] - first[0]).max(second[1] - second[0]) * 0.95
        || crate::regions::overlap(&first_detection.polygon, &second_detection.polygon) < 0.4
    {
        return None;
    }
    let left = first[0].min(second[0]);
    let right = first[1].max(second[1]);
    let top = first[2].min(second[2]);
    let bottom = first[3].max(second[3]);
    Some(
        [[left, top], [right, top], [right, bottom], [left, bottom]]
            .map(|[x, y]| [x * cosine - y * sine, x * sine + y * cosine]),
    )
}
pub(crate) fn distinct(reads: &mut Vec<Detection>) {
    reads.sort_by_key(|r| std::cmp::Reverse(r.support));
    let mut result: Vec<Detection> = Vec::new();
    for read in reads.drain(..) {
        let same = |r: &Detection| {
            r.format == read.format
                && r.text == read.text
                && r.addon == read.addon
                && r.structured_append == read.structured_append
                && r.reader_initialization == read.reader_initialization
        };
        if result
            .iter()
            .any(|r| same(r) && crate::regions::overlap(&r.polygon, &read.polygon) >= 0.65)
        {
            continue;
        }
        if let Some((index, quad)) = result
            .iter()
            .enumerate()
            .filter(|(_, r)| same(r))
            .find_map(|(i, r)| join_partial(r, &read).map(|q| (i, q)))
        {
            result[index].polygon = quad;
        } else {
            result.push(read);
        }
    }
    *reads = result;
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read(top: f32, bottom: f32) -> Detection {
        Detection {
            assembled_rows: false,
            bytes: None,
            structured_append: None,
            reader_initialization: false,
            linked: false,
            addon: None,
            codabar_start_stop: None,
            format: "EAN8".into(),
            text: "20013233".into(),
            polygon: [[20., top], [160., top], [160., bottom], [20., bottom]],
            support: 3,
            error: 0.,
            gs1: false,
        }
    }
    #[test]
    fn partial_fragments_join_but_separate_identical_symbols_survive() {
        let mut reads = vec![read(20., 80.), read(50., 110.), read(140., 200.)];
        distinct(&mut reads);
        assert_eq!(reads.len(), 2);
        assert_eq!(reads[0].polygon, read(20., 110.).polygon);
        assert_eq!(reads[1].polygon, read(140., 200.).polygon);
        let mut reads = vec![read(20., 80.), read(50., 110.)];
        reads[1].text = "12345670".into();
        distinct(&mut reads);
        assert_eq!(reads.len(), 2);
    }
    #[test]
    fn matrix_duplicates_merge_without_collapsing_separate_copies() {
        let mut first = read(20., 160.);
        first.format = "DataMatrix".into();
        let mut duplicate = first.clone();
        duplicate.polygon = duplicate.polygon.map(|[x, y]| [x + 4., y - 3.]);
        let mut separate = first.clone();
        separate.polygon = separate.polygon.map(|[x, y]| [x + 180., y]);
        let mut reads = vec![first, duplicate, separate];
        distinct(&mut reads);
        assert_eq!(reads.len(), 2);
        assert_eq!(reads[0].polygon[0], [20., 20.]);
        assert_eq!(reads[1].polygon[0], [200., 20.]);
    }
    #[test]
    fn box_angle_survives_samples_in_step_with_the_bars() {
        let (width, height) = (630_usize, 558_usize);
        let (sine, cosine) = (-35_f32).to_radians().sin_cos();
        let mut image = vec![255; width * height];
        for y in 0..height {
            for x in 0..width {
                let (dx, dy) = (
                    crate::numeric::usize_f32(x) - 315.,
                    crate::numeric::usize_f32(y) - 279.,
                );
                let (along, across) = (dx * cosine + dy * sine, dy * cosine - dx * sine);
                if along.abs() < 246. && across.abs() < 100. {
                    let wave = (along * 0.78).sin() + (along * 0.31).sin();
                    image[y * width + x] = crate::numeric::f32_u8(127.5 + 60. * wave);
                }
            }
        }
        // A wide decoded span on a line ten degrees off the bar normal.
        let line: Quad = [[92., 422.7], [459., 55.8], [538.2, 135.], [171.2, 501.9]];
        // Every point of the sparse grid sits on a stray edge turned 18 degrees.
        for row in 0..5_u16 {
            for column in 0..64_u16 {
                let (along_edge, along_side) =
                    ((f32::from(column) + 0.5) / 64., (f32::from(row) + 0.5) / 5.);
                let [x, y] = [0, 1].map(|k| {
                    let at = line[0][k]
                        + (line[1][k] - line[0][k]) * along_edge
                        + (line[3][k] - line[0][k]) * along_side;
                    crate::numeric::f32_usize(at.round())
                });
                (image[y * width + x - 1], image[y * width + x + 1]) = (7, 248);
                (image[(y - 1) * width + x], image[(y + 1) * width + x]) = (165, 90);
            }
        }
        let sparse = bar_normal(&image, width, height, line, [64, 5]).unwrap();
        assert!((sparse.to_degrees() + 17.).abs() < 2., "{sparse}");
        let quad = refine(&image, width, height, line);
        let slope = (quad[1][1] - quad[0][1])
            .atan2(quad[1][0] - quad[0][0])
            .to_degrees();
        assert!((slope + 35.).abs() < 4., "{slope} {quad:?}");
    }
    #[test]
    fn retail_box_follows_rotated_bars_and_keeps_a_near_perpendicular_line() {
        let (w, h) = (260_usize, 220_usize);
        let bars = |degrees: f32| {
            let (sine, cosine) = degrees.to_radians().sin_cos();
            let mut image = vec![255; w * h];
            for y in 0..h {
                for x in 0..w {
                    let (dx, dy) = (
                        crate::numeric::usize_f32(x) - 130.,
                        crate::numeric::usize_f32(y) - 110.,
                    );
                    let (along, across) = (dx * cosine + dy * sine, dy * cosine - dx * sine);
                    // Soft-edged bars of two widths, as a camera shows them.
                    if along.abs() < 80. && across.abs() < 45. {
                        let wave = (along * 0.45).sin() + (along * 0.2).sin();
                        image[y * w + x] = crate::numeric::f32_u8(127.5 + 60. * wave);
                    }
                }
            }
            image
        };
        let line = [[50., 100.], [210., 100.], [210., 120.], [50., 120.]];
        let slope = |quad: Quad| {
            (quad[1][1] - quad[0][1])
                .atan2(quad[1][0] - quad[0][0])
                .to_degrees()
        };
        let rotated = refine_retail(&bars(15.), w, h, line);
        assert!((slope(rotated) - 15.).abs() < 2., "{rotated:?}");
        let near = refine_retail(&bars(2.), w, h, line);
        assert!(slope(near).abs() < 0.01, "{near:?}");
    }
    #[test]
    fn texture_extent_stops_between_distinct_identical_copies() {
        let (w, h) = (180, 160);
        let mut image = vec![255; w * h];
        for y in (20..60).chain(95..140) {
            for x in 20..160 {
                if (x - 20) / 3 % 2 == 0 {
                    image[y * w + x] = 0;
                }
            }
        }
        let first = refine(
            &image,
            w,
            h,
            [[20., 35.], [160., 35.], [160., 40.], [20., 40.]],
        );
        let second = refine(
            &image,
            w,
            h,
            [[20., 110.], [160., 110.], [160., 115.], [20., 115.]],
        );
        assert!((first[0][1] - 20.).abs() < 3. && (first[2][1] - 60.).abs() < 3.);
        assert!((second[0][1] - 95.).abs() < 3. && (second[2][1] - 140.).abs() < 3.);
        assert!(crate::regions::overlap(&first, &second) < 0.01);
    }
}
