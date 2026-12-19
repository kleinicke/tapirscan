//! Height-modulated postal codes. One run of the four-state bar reader per
//! threshold image feeds every selected format's decoder, so each further
//! postal format costs only its decoder on the rows found.
use crate::formats::{
    AUSTRALIA_POST, INTELLIGENT_MAIL, JAPAN_POST, KIX, MAILMARK, PLANET, POSTNET, RM4SCC,
};
use crate::four_state::{self, Bar, Row};
use crate::{
    Detection, australia_post, binarization, intelligent_mail, japan_post, kix, mailmark, postnet,
    regions, rm4scc,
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
        _ => &[
            Pass::Mode(1),
            Pass::Mode(0),
            FINE,
            Pass::Fine {
                radius: 2,
                margin: 0,
            },
            WIDE,
        ],
    };
    let mut any_rows = false;
    for &pass in passes {
        if pass == WIDE && !any_rows {
            break;
        }
        let (rows, stopped) = match pass {
            Pass::Mode(0) if binary_images.is_duplicate(1) => continue,
            Pass::Mode(mode) => four_state::rows(binary_images.get(mode), width, height, two_state),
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
        for row in rows {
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
    (reads, limited)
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
            // zint --dump --barcode=KIX -d 2500GG30250
            (
                KIX,
                [
                    "0A 0A 0A 0A 28 28 0A 0A 0A 0A 0A",
                    "AA AA AA AA AA AA AA AA AA AA AA",
                    "28 A0 0A 0A 88 88 82 0A 28 A0 0A",
                ],
                "2500GG30250",
            ),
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
}
