//! Height-modulated postal codes. One run of the four-state bar reader per
//! threshold image feeds every selected format's decoder, so each further
//! postal format costs only its decoder on the rows found.
use crate::formats::{
    AUSTRALIA_POST, INTELLIGENT_MAIL, JAPAN_POST, KIX, MAILMARK, PLANET, POSTNET, RM4SCC,
};
use crate::four_state::{self, Bar, Row};
use crate::numeric::{f32_usize, usize_f32};
use crate::{
    Detection, australia_post, binarization, comb, intelligent_mail, japan_post, kix, mailmark,
    postnet, regions, rm4scc,
};

/// Every postal format read by this module.
pub const MASK: u64 = FOUR_STATE | TWO_STATE;
/// Formats of four-state rows.
const FOUR_STATE: u64 = RM4SCC | KIX | AUSTRALIA_POST | JAPAN_POST | INTELLIGENT_MAIL | MAILMARK;
/// Formats of two-state rows (see [`four_state::Row::two_state`]).
const TWO_STATE: u64 = POSTNET | PLANET;

struct Format {
    bit: u64,
    name: &'static str,
    /// Text and the row in its reading direction.
    read: fn(&Row) -> Option<(String, Row)>,
    /// Whether bars in this reading direction carry the format's fixed frame;
    /// such rows become regions when they fail to decode. `None` for formats
    /// without a frame.
    framed: Option<fn(&[Bar]) -> bool>,
}

/// Decoders in priority order. RM4SCC's frame and check character are tried
/// before KIX's bare characters. POSTNET and PLANET read two-state rows only,
/// the others four-state rows only; the two share the 62-bar length and are
/// told apart by their digit patterns.
const FORMATS: [Format; 8] = [
    Format {
        bit: RM4SCC,
        name: "RM4SCC",
        read: |row| either(row, rm4scc::decode),
        framed: Some(rm4scc::framed),
    },
    Format {
        bit: AUSTRALIA_POST,
        name: "AustraliaPost",
        read: |row| either(row, australia_post::decode),
        framed: Some(australia_post::framed),
    },
    Format {
        bit: JAPAN_POST,
        name: "JapanPost",
        read: |row| either(row, japan_post::decode),
        framed: Some(japan_post::framed),
    },
    Format {
        bit: INTELLIGENT_MAIL,
        name: "IntelligentMail",
        read: |row| either(row, intelligent_mail::decode),
        framed: Some(intelligent_mail::framed),
    },
    Format {
        bit: MAILMARK,
        name: "Mailmark",
        read: |row| either(row, mailmark::decode),
        framed: None,
    },
    Format {
        bit: KIX,
        name: "KIX",
        read: kix::read,
        framed: None,
    },
    Format {
        bit: POSTNET,
        name: "POSTNET",
        read: |row| either(row, postnet::decode_postnet),
        framed: None,
    },
    Format {
        bit: PLANET,
        name: "PLANET",
        read: |row| either(row, postnet::decode_planet),
        framed: None,
    },
];

/// The first of `row` and its upside-down reading that `decode` accepts.
fn either(row: &Row, decode: fn(&[Bar]) -> Option<String>) -> Option<(String, Row)> {
    if let Some(text) = decode(&row.bars) {
        return Some((text, row.clone()));
    }
    let rotated = row.rotated();
    decode(&rotated.bars).map(|text| (text, rotated))
}

#[derive(Clone, Copy, PartialEq)]
enum Pass {
    /// A cached threshold image.
    Mode(usize),
    /// The local threshold restricted to pixels at least `margin` gray levels
    /// darker than the mean of the `(2 * radius + 1)`-square around them.
    Fine { radius: usize, margin: u32 },
}

/// The one-module window, and the wider one with a margin for blurred bar ends.
const FINE: Pass = Pass::Fine {
    radius: 1,
    margin: 0,
};
const WIDE: Pass = Pass::Fine {
    radius: 3,
    margin: 4,
};
/// The two-module window of High and Very High and of enlarged crops.
const FINE_2: Pass = Pass::Fine {
    radius: 2,
    margin: 0,
};

/// The postal formats of `mask` read in a threshold image. Rows that carry a
/// selected format's frame but fail to decode become undecoded regions.
pub fn detect(
    image: &[u8],
    [width, height]: [usize; 2],
    effort: usize,
    mode: usize,
    mask: u64,
    regions: &mut regions::Regions,
    binary_images: &mut binarization::Images<'_>,
) -> (Vec<Detection>, bool) {
    let selected: Vec<&Format> = FORMATS.iter().filter(|f| mask & f.bit != 0).collect();
    let two_state = mask & TWO_STATE != 0;
    let mut reads: Vec<Detection> = Vec::new();
    let mut limited = false;
    let mut early_stop = false;
    // The local threshold separates thin bars and the global one recovers large
    // symbols whose bars are wider than the local window. When neither reads,
    // windows about a module across separate blurred bars. Next to the paper at
    // the bar ends the window mean rises and blurred gaps fall below it, joining
    // neighbours; a margin below the mean keeps the gaps open there. High and
    // Very High (`mode` 2 and 3) try a further window size. The margin pass runs only
    // where an earlier pass found bar rows: on frames without any it cost a quarter of
    // the postal scan time and read nothing.
    let passes: &[Pass] = match (effort, mode) {
        (0, _) => &[Pass::Mode(1)],
        (_, 0 | 1) => &[Pass::Mode(1), Pass::Mode(0), FINE, WIDE],
        _ => &[Pass::Mode(1), Pass::Mode(0), FINE, FINE_2, WIDE],
    };
    let mut any_rows = false;
    let mut seen = Vec::new();
    let mut open_rows = Vec::new();
    let mut combs: Vec<four_state::Comb> = Vec::new();
    for &pass in passes {
        if pass == WIDE && !any_rows {
            break;
        }
        let (rows, stopped) = match pass {
            Pass::Mode(0) if binary_images.is_duplicate(1) => continue,
            Pass::Mode(mode) => {
                let (rows, found, stopped) = four_state::rows_and_combs(
                    binary_images.get(mode),
                    width,
                    height,
                    two_state,
                    effort > 0,
                );
                combs.extend(found);
                early_stop |= stopped.is_some_and(|y| 2 * y < height);
                (rows, stopped.is_some())
            }
            Pass::Fine { .. } if !reads.is_empty() => break,
            Pass::Fine { radius, margin } => {
                let bits = four_state::fine_threshold(
                    &image[..width * height],
                    binary_images.get(1),
                    [width, height],
                    radius,
                    margin,
                );
                four_state::rows(&bits, width, height, two_state)
            }
        };
        limited |= stopped;
        any_rows |= !rows.is_empty();
        seen.extend(rows.iter().map(|r| (r.polygon, r.bars.len())));
        open_rows.extend(
            rows.iter()
                .filter(|r| r.open)
                .map(|r| (r.polygon, r.bars.len())),
        );
        consume(rows, &selected, regions, &mut reads, None);
    }
    // Bars a module across or blurred merge into one long component; the bands
    // that only some bars cross still show them in the gray levels.
    if reads.is_empty() && !combs.is_empty() {
        let size = [width, height];
        read_merged(image, size, mask, &selected, regions, &mut reads, &combs);
    }
    if reads.is_empty() && early_stop && effort > 0 {
        read_reduced(
            image,
            [width, height],
            two_state,
            &selected,
            regions,
            &mut reads,
        );
    }
    // Bars a module or two across merge in every threshold image. Rows found but
    // not read get a second look at twice the size.
    if reads.is_empty() && effort > 0 {
        read_enlarged(
            image,
            [width, height],
            two_state,
            &seen,
            &selected,
            &mut reads,
        );
    }
    // Bars a module or so across also break up, leaving rows of only some of a
    // symbol's bars, whose next bars continue past an end.
    if reads.is_empty() && effort > 0 && !open_rows.is_empty() {
        read_open_rows(
            image,
            [width, height],
            mask,
            &selected,
            regions,
            &mut reads,
            open_rows,
        );
    }
    (reads, limited)
}

/// Reads of the merged bars under `combs` from gray levels, one comb per place.
fn read_merged(
    image: &[u8],
    size: [usize; 2],
    mask: u64,
    selected: &[&Format],
    regions: &mut regions::Regions,
    reads: &mut Vec<Detection>,
    combs: &[four_state::Comb],
) {
    let lengths = four_state_lengths(mask);
    let mut readable = |row: &Row| {
        selected
            .iter()
            .any(|f| f.bit & FOUR_STATE != 0 && (f.read)(row).is_some())
    };
    let mut tried: Vec<[f64; 2]> = Vec::new();
    for c in combs {
        if tried
            .iter()
            .any(|t| (t[0] - c.centre[0]).hypot(t[1] - c.centre[1]) < c.width / 2.)
        {
            continue;
        }
        tried.push(c.centre);
        if let Some(row) = comb::row(image, size, c, mask, &lengths, &mut readable) {
            consume(vec![row], selected, regions, reads, None);
        }
    }
}

/// Reads of combs along the longest of `open_rows` (polygon and bar count), out to
/// where their bars end, from gray levels; the first read ends the search.
fn read_open_rows(
    image: &[u8],
    size: [usize; 2],
    mask: u64,
    selected: &[&Format],
    regions: &mut regions::Regions,
    reads: &mut Vec<Detection>,
    mut open_rows: Vec<([[f32; 2]; 4], usize)>,
) {
    let lengths = four_state_lengths(mask);
    let mut readable = |row: &Row| {
        selected
            .iter()
            .any(|f| f.bit & FOUR_STATE != 0 && (f.read)(row).is_some())
    };
    open_rows.sort_by_key(|&(_, bars)| std::cmp::Reverse(bars));
    let mut tried: Vec<four_state::Comb> = Vec::new();
    for &(polygon, bars) in open_rows.iter().take(OPEN_ROWS) {
        for c in comb::along_row(image, size, &polygon, bars) {
            // The same row found in several passes gives the same combs.
            if tried.iter().any(|t| {
                (t.centre[0] - c.centre[0]).hypot(t.centre[1] - c.centre[1]) < 1.
                    && (t.axis[0] * c.axis[1] - t.axis[1] * c.axis[0]).abs() < 0.01
            }) {
                continue;
            }
            tried.push(c);
            if let Some(row) = comb::row(image, size, &c, mask, &lengths, &mut readable) {
                consume(vec![row], selected, regions, reads, None);
                if !reads.is_empty() {
                    return;
                }
            }
        }
    }
}

/// Rows continued past an end that a scan without reads extends into combs.
const OPEN_ROWS: usize = 8;
/// The factor of the second look at undecoded rows.
const ENLARGE: usize = 2;
/// Shortest side of a frame's half-size copy.
const REDUCED_MIN_SIDE: usize = 600;

/// Reads rows found but not read again on copies of their surroundings enlarged
/// [`ENLARGE`] times.
fn read_enlarged(
    image: &[u8],
    [width, height]: [usize; 2],
    two_state: bool,
    seen: &[([[f32; 2]; 4], usize)],
    selected: &[&Format],
    reads: &mut Vec<Detection>,
) {
    let mut ignored = regions::Regions::default();
    for crop in crops(seen, [width, height]) {
        let [x0, y0, x1, y1] = crop;
        let (w, h) = ((x1 - x0) * ENLARGE, (y1 - y0) * ENLARGE);
        let large = crate::resample::bilinear_enlarge(image, width, crop, ENLARGE);
        let mut images = binarization::Images::new(&large, w, h);
        let to_image = ([usize_f32(x0), usize_f32(y0)], usize_f32(ENLARGE));
        for pass in [Pass::Mode(1), FINE, FINE_2] {
            let (rows, _) = match pass {
                Pass::Mode(mode) => four_state::rows(images.get(mode), w, h, two_state),
                Pass::Fine { radius, margin } => {
                    let bits =
                        four_state::fine_threshold(&large, images.get(1), [w, h], radius, margin);
                    four_state::rows(&bits, w, h, two_state)
                }
            };
            let before = reads.len();
            consume(rows, selected, &mut ignored, reads, Some(to_image));
            if reads.len() > before {
                break;
            }
        }
    }
}

/// Reads of a half-size area average of a frame whose texture filled the component
/// budget before the scan reached its lower half: the copy has fewer specks. Its local
/// threshold can split a row that the global one and the module window keep whole, so
/// those follow until one reads. Frames whose copy would be under [`REDUCED_MIN_SIDE`]
/// on a side give none.
fn read_reduced(
    image: &[u8],
    [width, height]: [usize; 2],
    two_state: bool,
    selected: &[&Format],
    regions: &mut regions::Regions,
    reads: &mut Vec<Detection>,
) {
    if width.min(height) < 2 * REDUCED_MIN_SIDE {
        return;
    }
    let (w, h) = (width / 2, height / 2);
    let small = crate::resample::sampled_average(image, width, [0, 0, 2 * w, 2 * h], (w, h));
    let mut images = binarization::Images::new(&small, w, h);
    for pass in [Pass::Mode(1), Pass::Mode(0), FINE] {
        let (rows, _) = match pass {
            Pass::Mode(0) if images.is_duplicate(1) => continue,
            Pass::Mode(mode) => four_state::rows(images.get(mode), w, h, two_state),
            Pass::Fine { radius, margin } => {
                let bits =
                    four_state::fine_threshold(&small, images.get(1), [w, h], radius, margin);
                four_state::rows(&bits, w, h, two_state)
            }
        };
        let before = reads.len();
        consume(rows, selected, regions, reads, Some(([0., 0.], 0.5)));
        if reads.len() > before {
            break;
        }
    }
}

/// Image rectangles around the rows `seen` (polygon and bar count), most bars
/// first. Each extends along its row by the bars a longest symbol could still
/// have, or half its length; overlapping ones merge. Each may cover a fifth of
/// the image and all two fifths, so that textures with many short rows stay cheap.
fn crops(seen: &[([[f32; 2]; 4], usize)], [width, height]: [usize; 2]) -> Vec<[usize; 4]> {
    let mut order: Vec<&([[f32; 2]; 4], usize)> = seen.iter().collect();
    order.sort_by_key(|&&(_, bars)| std::cmp::Reverse(bars));
    let mut out: Vec<[usize; 4]> = Vec::new();
    for &&(p, bars) in &order {
        let n = usize_f32(bars);
        let extend = usize_f32(70usize.saturating_sub(bars)).max(n / 2. + 2.) / n;
        let along = [(p[1][0] - p[0][0]) * extend, (p[1][1] - p[0][1]) * extend];
        let across = [p[3][0] - p[0][0], p[3][1] - p[0][1]];
        let corners = [
            [
                p[0][0] - along[0] - across[0],
                p[0][1] - along[1] - across[1],
            ],
            [
                p[1][0] + along[0] - across[0],
                p[1][1] + along[1] - across[1],
            ],
            [
                p[2][0] + along[0] + across[0],
                p[2][1] + along[1] + across[1],
            ],
            [
                p[3][0] - along[0] + across[0],
                p[3][1] - along[1] + across[1],
            ],
        ];
        let low = |i: usize| f32_usize(corners.iter().map(|q| q[i]).fold(f32::MAX, f32::min));
        let high = |i: usize, size: usize| {
            (f32_usize(corners.iter().map(|q| q[i]).fold(f32::MIN, f32::max)) + 1).min(size)
        };
        let r = [low(0), low(1), high(0, width), high(1, height)];
        if r[2] < r[0] + 8 || r[3] < r[1] + 8 {
            continue;
        }
        if let Some(o) = out
            .iter_mut()
            .find(|o| o[0] < r[2] && r[0] < o[2] && o[1] < r[3] && r[1] < o[3])
        {
            *o = [
                o[0].min(r[0]),
                o[1].min(r[1]),
                o[2].max(r[2]),
                o[3].max(r[3]),
            ];
        } else {
            out.push(r);
        }
    }
    let mut budget = 2 * width * height / 5;
    out.retain(|r| {
        let area = (r[2] - r[0]) * (r[3] - r[1]);
        let keep = 5 * area <= width * height && area <= budget;
        if keep {
            budget -= area;
        }
        keep
    });
    out
}

/// Bar counts of the four-state formats in `mask`, for [`comb::four_state`].
fn four_state_lengths(mask: u64) -> Vec<comb::Length> {
    let mut lengths: Vec<comb::Length> = Vec::new();
    if mask & RM4SCC != 0 {
        // A start bar, the data and check characters, and a stop bar.
        lengths.extend((2..=21).map(|characters| (4 * characters + 2, Some(1))));
    }
    if mask & KIX != 0 {
        lengths.extend((7..=18).map(|characters| (4 * characters, Some(0))));
    }
    for (bit, counts) in [
        (AUSTRALIA_POST, &[37, 52, 67][..]),
        (JAPAN_POST, &[67]),
        (INTELLIGENT_MAIL, &[65]),
        (MAILMARK, &[66, 78]),
    ] {
        if mask & bit != 0 {
            lengths.extend(counts.iter().map(|&bars| (bars, None)));
        }
    }
    lengths.sort_unstable();
    lengths.dedup();
    lengths
}

/// Reads of `rows` into `reads`, and regions for framed rows that fail. `map`
/// takes rows of an enlarged crop to image coordinates: its origin and factor.
fn consume(
    rows: Vec<Row>,
    selected: &[&Format],
    regions: &mut regions::Regions,
    reads: &mut Vec<Detection>,
    map: Option<([f32; 2], f32)>,
) {
    for mut row in rows {
        if let Some((offset, scale)) = map {
            for q in &mut row.polygon {
                *q = [offset[0] + q[0] / scale, offset[1] + q[1] / scale];
            }
        }
        let read = selected
            .iter()
            .filter(|f| (f.bit & TWO_STATE != 0) == row.two_state)
            .find_map(|f| (f.read)(&row).map(|(text, row)| (f.name, text, row)));
        let Some((format, text, row)) = read else {
            if let Some(f) = selected.iter().find(|f| {
                (f.bit & TWO_STATE != 0) == row.two_state
                    && f.framed
                        .is_some_and(|framed| framed(&row.bars) || framed(&row.rotated().bars))
            }) {
                regions.add(f.name, row.polygon, 0.5, row.bars.len());
            }
            continue;
        };
        // A part of a longer symbol can frame and check by chance; keep the
        // read with more bars where two overlap.
        let support = row.bars.len();
        if let Some(at) = reads
            .iter()
            .position(|r| regions::overlap(&r.polygon, &row.polygon) > 0.5)
        {
            if reads[at].support >= support {
                continue;
            }
            reads.remove(at);
        }
        reads.push(Detection {
            assembled_rows: false,
            bytes: Some(text.clone().into_bytes()),
            structured_append: None,
            reader_initialization: false,
            linked: false,
            addon: None,
            codabar_start_stop: None,
            format: format.into(),
            text,
            polygon: row.polygon,
            support,
            error: 0.,
            gs1: false,
        });
    }
}

#[cfg(test)]
#[must_use]
pub fn scan(gray: &[u8], width: usize, height: usize, effort: usize, mask: u64) -> Vec<String> {
    let mut images = binarization::Images::new(gray, width, height);
    let mut regions = regions::Regions::default();
    let (reads, _) = detect(
        gray,
        [width, height],
        effort,
        effort,
        mask,
        &mut regions,
        &mut images,
    );
    reads.into_iter().map(|r| r.text).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::four_state::testing::{render, zint_bars};

    #[test]
    fn each_format_reads_only_when_selected() {
        let symbols = [
            (KIX, KIX_DUMP, "2500GG30250"),
            // zint --dump --barcode=AUSPOST -d 39987520
            (
                AUSTRALIA_POST,
                [
                    "8A AA 22 02 88 A0 88 8A 22 0",
                    "AA AA AA AA AA AA AA AA AA 8",
                    "08 82 22 A8 2A A0 A2 02 28 0",
                ],
                "1139987520",
            ),
        ];
        for (bit, dump, text) in symbols {
            let (gray, width, height) = render(&zint_bars(dump), 3., 12., 0);
            assert_eq!(scan(&gray, width, height, 1, bit), [text]);
            assert_eq!(scan(&gray, width, height, 1, MASK), [text]);
            assert_eq!(scan(&gray, width, height, 1, MASK & !bit), [""; 0]);
        }
    }

    // zint --dump --barcode=KIX -d 2500GG30250
    const KIX_DUMP: [&str; 3] = [
        "0A 0A 0A 0A 28 28 0A 0A 0A 0A 0A",
        "AA AA AA AA AA AA AA AA AA AA AA",
        "28 A0 0A 0A 88 88 82 0A 28 A0 0A",
    ];

    #[test]
    fn combs_along_a_partial_row_read_its_symbol() {
        let bars = zint_bars(KIX_DUMP);
        let (module, degrees) = (2., 8.);
        let (gray, width, height) = render(&bars, module, degrees, 1);
        let (n, centre) = (usize_f32(bars.len()), usize_f32(width) / 2.);
        let (sin, cos) = f32::to_radians(degrees).sin_cos();
        let point = |along: f32, across: f32| {
            [
                centre + along * cos - across * sin,
                centre + along * sin + across * cos,
            ]
        };
        // The first 13 bars, as a threshold image that broke up the rest leaves them.
        let (first, last) = (-n * module, (25. - n) * module);
        let row = [
            point(first, -5. * module),
            point(last, -5. * module),
            point(last, 5. * module),
            point(first, 5. * module),
        ];
        let combs = comb::along_row(&gray, [width, height], &row, 13);
        let found = combs.first().expect("a comb along the row");
        let symbol = f64::from((2. * n - 1.) * module);
        assert!(
            (found.length - symbol).abs() < 4.,
            "{} {symbol}",
            found.length
        );
        let middle = point(-0.5 * module, 0.).map(f64::from);
        let off = (found.centre[0] - middle[0]).hypot(found.centre[1] - middle[1]);
        assert!(off < 4., "{off}");
        let kix = FORMATS.iter().find(|f| f.bit == KIX).expect("KIX");
        let row = comb::row(
            &gray,
            [width, height],
            found,
            KIX,
            &four_state_lengths(KIX),
            &mut |row: &Row| (kix.read)(row).is_some(),
        )
        .expect("a row");
        assert_eq!(
            (kix.read)(&row).map(|(text, _)| text).as_deref(),
            Some("2500GG30250")
        );
    }

    #[test]
    fn half_size_copies_of_large_frames_read() {
        let (gray, width, height) =
            crate::four_state::testing::render_on_paper(&zint_bars(KIX_DUMP), 6., 5., 0);
        assert!(width.min(height) >= 2 * REDUCED_MIN_SIDE);
        let selected: Vec<&Format> = FORMATS.iter().filter(|f| f.bit == KIX).collect();
        let mut reads = Vec::new();
        read_reduced(
            &gray,
            [width, height],
            false,
            &selected,
            &mut regions::Regions::default(),
            &mut reads,
        );
        let texts: Vec<&str> = reads.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["2500GG30250"]);
    }

    #[test]
    fn crops_extend_rows_and_stay_within_budget() {
        // A 20-bar row with a pitch of 4 pixels, 10 pixels tall.
        let row = |x: f32, y: f32| [[x, y], [x + 80., y], [x + 80., y + 10.], [x, y + 10.]];
        // Extended by 50 pitches on each side and by its height across.
        assert_eq!(
            crops(&[(row(300., 100.), 20)], [1000, 500]),
            [[100, 90, 581, 121]]
        );
        // Overlapping rows merge; one that would cover more than a fifth of the
        // image is left out.
        assert_eq!(
            crops(&[(row(300., 100.), 20), (row(320., 105.), 20)], [1000, 500]),
            [[100, 90, 601, 126]]
        );
        let diagonal = [[100., 50.], [160., 110.], [153., 117.], [93., 57.]];
        assert_eq!(crops(&[(diagonal, 20)], [400, 300]), [] as [[usize; 4]; 0]);
        // Many short rows of a texture: at most two fifths of the image in all.
        let texture: Vec<_> = (0u8..40)
            .map(|i| (row(f32::from(i % 8) * 120., f32::from(i / 8) * 90.), 10))
            .collect();
        let area: usize = crops(&texture, [1000, 500])
            .iter()
            .map(|r| (r[2] - r[0]) * (r[3] - r[1]))
            .sum();
        assert!(area <= 2 * 1000 * 500 / 5, "{area}");
    }
}
