//! Height-modulated postal codes. One run of the four-state bar reader per
//! threshold image feeds every selected format's decoder, so each further
//! postal format costs only its decoder on the rows found.
use crate::formats::{
    AUSTRALIA_POST, INTELLIGENT_MAIL, JAPAN_POST, KIX, MAILMARK, PLANET, POSTNET, RM4SCC,
};
use crate::four_state::{self, Bar, Row};
use crate::{
    Detection, australia_post, binarization, intelligent_mail, japan_post, kix, mailmark,
    postal_gray, postal_strip, postnet, regions, rm4scc,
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

/// The first selected format that reads `row`: its name, the text and the row in its
/// reading direction.
fn read(row: &Row, selected: &[&Format]) -> Option<(&'static str, String, Row)> {
    let mut formats = selected
        .iter()
        .filter(|f| (f.bit & TWO_STATE != 0) == row.two_state);
    formats.find_map(|f| (f.read)(row).map(|(text, row)| (f.name, text, row)))
}

/// The postal formats of `mask` read in a threshold image, or from gray levels where
/// blurred or narrow bars merge in it. Rows that carry a selected format's frame but fail
/// to decode become undecoded regions.
pub fn detect(
    image: &[u8],
    size: [usize; 2],
    effort: usize,
    mask: u64,
    regions: &mut regions::Regions,
    binary_images: &mut binarization::Images<'_>,
) -> (Vec<Detection>, bool) {
    let [width, height] = size;
    let selected: Vec<&Format> = FORMATS.iter().filter(|f| mask & f.bit != 0).collect();
    let mut reads: Vec<Detection> = Vec::new();
    let mut limited = false;
    let mut early_stop = false;
    // The local threshold separates thin bars, and the global one recovers large symbols
    // whose bars are wider than the local window.
    for mode in if effort == 0 { 1..=1 } else { 0..=1 }.rev() {
        if mode == 0 && binary_images.is_duplicate(1) {
            continue;
        }
        let bits = binary_images.get(mode);
        let (rows, stopped) = four_state::rows(bits, width, height, mask & TWO_STATE != 0);
        limited |= stopped.is_some();
        early_stop |= stopped.is_some_and(|y| 2 * y < height);
        // A row that goes on beyond an end may be a part of a symbol half in shadow.
        let open = rows.iter().filter(|row| row.open != [false; 2]);
        let copies = open.filter_map(|row| postal_strip::rows(image, size, row));
        let longer = copies.take(MAX_COPIES).flatten().collect();
        consume(rows, &selected, regions, &mut reads);
        consume(longer, &selected, regions, &mut reads);
    }
    if effort > 0 && reads.is_empty() {
        let readable = |row: &Row| read(row, &selected).is_some();
        let rows = postal_gray::read(image, size, mask, readable);
        consume(rows, &selected, regions, &mut reads);
    }
    if effort > 0 && reads.is_empty() && early_stop {
        reads = read_reduced(image, size, effort, mask);
    }
    (reads, limited)
}

/// Most straight copies of a threshold image's rows that are searched for longer ones.
const MAX_COPIES: usize = 16;

/// Shortest side of a frame's half-size copy.
const REDUCED_MIN_SIDE: usize = 600;

/// Reads of a half-size area average of a frame whose texture filled the component budget
/// before the scan reached its lower half: the copy has fewer specks. Frames whose copy
/// would be under [`REDUCED_MIN_SIDE`] on a side give none.
fn read_reduced(
    image: &[u8],
    [width, height]: [usize; 2],
    effort: usize,
    mask: u64,
) -> Vec<Detection> {
    if width.min(height) < 2 * REDUCED_MIN_SIDE {
        return Vec::new();
    }
    let (w, h) = (width / 2, height / 2);
    let small = crate::resample::sampled_average(image, width, [0, 0, 2 * w, 2 * h], (w, h));
    let mut images = binarization::Images::new(&small, w, h);
    let mut ignored = regions::Regions::default();
    let (mut reads, _) = detect(&small, [w, h], effort, mask, &mut ignored, &mut images);
    for value in reads.iter_mut().flat_map(|r| &mut r.polygon).flatten() {
        *value *= 2.;
    }
    reads
}

/// Reads of `rows` into `reads`, and regions for framed rows that fail.
fn consume(
    rows: Vec<Row>,
    selected: &[&Format],
    regions: &mut regions::Regions,
    reads: &mut Vec<Detection>,
) {
    for row in rows {
        let Some((format, text, row)) = read(&row, selected) else {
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
        mask,
        &mut regions,
        &mut images,
    );
    reads.into_iter().map(|r| r.text).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::four_state::testing::{render, render_on_paper, zint_bars};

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
    fn narrow_symbols_below_print_read() {
        let (symbol, width, _) = render_on_paper(&zint_bars(KIX_DUMP), 1.25, 0., 1);
        // Twenty lines of words.
        let print = |i: usize| {
            let (x, y) = (i % width, i / width);
            let word = !(x + 7 * (y / 16)).is_multiple_of(23) && x % 3 < 2 && y % 16 < 9;
            if word { 30 } else { 230 }
        };
        let mut gray: Vec<u8> = (0..20 * 16 * width).map(print).collect();
        gray.extend(symbol);
        let height = gray.len() / width;
        assert_eq!(scan(&gray, width, height, 1, KIX), ["2500GG30250"]);
    }

    #[test]
    fn half_size_copies_of_large_frames_read() {
        let (gray, width, height) = render_on_paper(&zint_bars(KIX_DUMP), 6., 5., 0);
        assert!(width.min(height) >= 2 * REDUCED_MIN_SIDE);
        let reads = read_reduced(&gray, [width, height], 1, KIX);
        let texts: Vec<&str> = reads.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["2500GG30250"]);
    }

    #[test]
    fn symbols_half_in_shadow_read() {
        // zint --barcode=POSTNET -d 12345 --dump
        let (tall, all) = ("80 A0 88 28 20 88 82 22", "AA AA AA AA AA AA AA AA");
        let symbols = [
            (KIX, KIX_DUMP, "2500GG30250"),
            (POSTNET, [tall, all, all], "123455"),
        ];
        for (bit, dump, text) in symbols {
            let (light, width, height) = render_on_paper(&zint_bars(dump), 4., 8., 1);
            for share in [40, 50, 60] {
                // The edge of the shadow lies slanted across the bars.
                let shadow =
                    |i: usize| i % width + i / width / 4 > width * share / 100 + height / 8;
                let shaded = light.iter().enumerate();
                let shaded = shaded.map(|(i, &g)| if shadow(i) { g / 5 * 2 } else { g });
                let gray: Vec<u8> = shaded.collect();
                assert_eq!(scan(&gray, width, height, 0, bit), [text], "{share}");
            }
        }
    }
}
