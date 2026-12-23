//! Independent PDF417 row reader, metadata voting and payload compaction.
use crate::{Detection, pdf417_tables::CODES, reed_prime};
use std::{collections::BTreeMap, sync::OnceLock};

mod drift;
mod grid;

// PDF417 codewords are 17-bit patterns with a fixed one at the MSB and zero
// at the LSB. Removing those fixed bits leaves a dense 15-bit table index.
pub(crate) fn lookup(pattern: u32) -> Option<(usize, usize)> {
    static TABLE: OnceLock<Vec<u16>> = OnceLock::new();
    if pattern >= (1 << 17) || pattern & 0x1_0000 == 0 || pattern & 1 != 0 {
        return None;
    }
    let table = TABLE.get_or_init(|| {
        let mut table = vec![0; 1 << 15];
        for (cluster, row) in CODES.iter().enumerate() {
            for (value, &pattern) in row.iter().enumerate() {
                assert!(pattern < (1 << 17) && pattern & 0x1_0000 != 0 && pattern & 1 == 0);
                let index = ((pattern & 0xffff) >> 1) as usize;
                let encoded = u16::try_from((cluster << 10) | value)
                    .expect("PDF417 cluster and value fit the packed lookup word")
                    + 1;
                assert_eq!(table[index], 0, "duplicate PDF417 codeword pattern");
                table[index] = encoded;
            }
        }
        table
    });
    let encoded = table[((pattern & 0xffff) >> 1) as usize];
    if encoded == 0 {
        return None;
    }
    let encoded = usize::from(encoded - 1);
    Some((encoded & 0x3ff, encoded >> 10))
}

#[cfg(test)]
fn sorted_lookup_reference() -> Vec<(u32, usize, usize)> {
    let mut v = Vec::new();
    for (c, row) in CODES.iter().enumerate() {
        for (i, &p) in row.iter().enumerate() {
            v.push((p, i, c));
        }
    }
    v.sort_unstable();
    v
}
fn quantized_symbol(r: &[f32]) -> Option<(usize, usize, f32)> {
    if r.len() < 8 {
        return None;
    }
    let module = r[..8].iter().sum::<f32>() / 17.;
    if module < crate::linear::MIN_MODULE {
        return None;
    }
    let mut widths: [usize; 8] =
        std::array::from_fn(|i| crate::numeric::f32_usize((r[i] / module).round().clamp(1., 6.)));
    let total = widths.iter().sum::<usize>();
    if !(15..=19).contains(&total) {
        return None;
    }
    while widths.iter().sum::<usize>() != 17 {
        let add = widths.iter().sum::<usize>() < 17;
        let i = (0..8)
            .filter(|&i| if add { widths[i] < 6 } else { widths[i] > 1 })
            .max_by(|&a, &b| {
                let score = |i: usize| {
                    if add {
                        r[i] / module - crate::numeric::usize_f32(widths[i])
                    } else {
                        crate::numeric::usize_f32(widths[i]) - r[i] / module
                    }
                };
                score(a).total_cmp(&score(b))
            })?;
        if add {
            widths[i] += 1;
        } else {
            widths[i] -= 1;
        }
    }
    let mut pattern = 0;
    for (i, &count) in widths.iter().enumerate() {
        for _ in 0..count {
            pattern = (pattern << 1) | u32::from(i % 2 == 0);
        }
    }
    let (value, cluster) = lookup(pattern)?;
    let pattern: [u8; 8] = widths.map(|v| (v).to_le_bytes()[0]);
    Some((value, cluster, crate::linear::pattern_error(r, &pattern)))
}
pub(crate) fn symbol(r: &[f32]) -> Option<(usize, usize)> {
    if r.len() < 8 {
        return None;
    }
    let module = r[..8].iter().sum::<f32>() / 17.;
    let mut candidates = [(0, 0, f32::INFINITY); 3];
    let mut count = 0;
    for gain in [0f32, -0.3, 0.3] {
        let adjusted: [f32; 8] =
            std::array::from_fn(|i| r[i] - gain * module * if i % 2 == 0 { 1. } else { -1. });
        if let Some((value, cluster, error)) = quantized_symbol(&adjusted) {
            let error = error + gain.abs() * 0.02;
            if error < 0.23 {
                candidates[count] = (value, cluster, error);
                count += 1;
            }
        }
    }
    let candidates = &mut candidates[..count];
    candidates.sort_by(|a, b| a.2.total_cmp(&b.2));
    let &(value, cluster, error) = candidates.first()?;
    if candidates
        .iter()
        .skip(1)
        .any(|&(v, c, e)| (v, c) != (value, cluster) && e - error < 0.012)
    {
        return None;
    }
    Some((value, cluster))
}
/// Check codewords a decode with erasures must leave unused: spending every
/// check codeword on erasures leaves nothing to confirm the result.
const MIN_SPARE: usize = 2;
/// Most crops in a row that Medium re-reads by template matching without success.
const GRID_REREADS: usize = 24;
/// Most such crops for Low, which re-reads only symbols that the image border may cut.
const BORDER_REREADS: usize = 4;
/// Area in pixels below which a localized proposal nothing read is read again from a
/// crop at twice its size.
const SMALL_AREA: f32 = 30_000.;
/// Most lines of an upright crop that are read as rows, about.
const MOST_SCANLINES: usize = 500;
/// Most pixels of a module in the first crop of a proposal.
const CROP_MODULE: f32 = 4.;
#[derive(Clone)]
struct Row {
    left: Option<usize>,
    right: Option<usize>,
    cluster: usize,
    values: Vec<Option<usize>>,
    x0: f32,
    x1: f32,
    y: f32,
}
// Subpixel edges move by at most half a pixel; a run or an eight-run span
// therefore changes by at most one pixel (plus float rounding). The accepted
// start guard's first run is 8 modules with at most 1 module error. Reject only
// integer-run bounds that cannot satisfy that existing check after refinement.
fn possible_start(offsets: &[usize], start: usize) -> bool {
    if start + 8 >= offsets.len() {
        return false;
    }
    let span = crate::numeric::usize_f32(offsets[start + 8] - offsets[start]);
    let margin = 2. + span * 1e-6;
    let low_module = (span - margin).max(0.) / 17.;
    let high_module = (span + margin) / 17.;
    let first = crate::numeric::usize_f32(offsets[start + 1] - offsets[start]);
    let last = crate::numeric::usize_f32(offsets[start + 8] - offsets[start + 7]);
    first + margin >= low_module * 7.
        && first - margin <= high_module * 9.
        && last + margin >= low_module * 2.
        && last - margin <= high_module * 4.
        && (start + 1..start + 7).all(|i| {
            crate::numeric::usize_f32(offsets[i + 1] - offsets[i]) - margin <= high_module * 2.
        })
}
fn accepted_start(offsets: &[usize], start: usize, gray: &[u8], reverse: bool) -> bool {
    if !possible_start(offsets, start) {
        return false;
    }
    let mut previous = crate::refined_edge(offsets[start], gray, reverse);
    let widths: [f32; 8] = std::array::from_fn(|i| {
        let edge = crate::refined_edge(offsets[start + i + 1], gray, reverse);
        let width = edge - previous;
        previous = edge;
        width
    });
    crate::linear::pattern_error(&widths, &[8, 1, 1, 1, 1, 1, 1, 3]) <= 0.18
}
pub(crate) fn left_indicator(gray: &[u8], mode: usize) -> Option<(usize, usize, f32)> {
    let bits = crate::threshold(gray, mode);
    let start = usize::from(!bits[0]);
    let offsets = crate::run_offsets(&bits);
    if !accepted_start(&offsets, start, gray, false) {
        return None;
    }
    let (r, _) = crate::refine_run_offsets(offsets, gray, false);
    if r.len() < start + 16
        || crate::linear::pattern_error(&r[start..], &[8, 1, 1, 1, 1, 1, 1, 3]) > 0.18
    {
        return None;
    }
    let (value, cluster) = symbol(&r[start + 8..])?;
    Some((
        value,
        cluster,
        r[start..start + 16].iter().sum::<f32>() / 34.,
    ))
}
fn read_row_reuse(
    bits: &[bool],
    gray: &[u8],
    reversed: bool,
    y: f32,
    offsets: &mut Vec<usize>,
    refined: &mut Vec<f32>,
) -> Vec<Row> {
    crate::run_offsets_into(bits, offsets);
    let first = usize::from(!bits[0]);
    let runs = offsets.len().saturating_sub(1);
    if !(first..runs.saturating_sub(24))
        .step_by(2)
        .any(|start| accepted_start(offsets, start, gray, reversed))
    {
        return Vec::new();
    }
    crate::refine_run_offsets_into(offsets, gray, reversed, refined);
    let r = refined.as_slice();
    let mut out = Vec::new();
    let mut s = usize::from(!bits[0]);
    while s + 25 <= r.len() {
        if crate::linear::pattern_error(&r[s..], &[8, 1, 1, 1, 1, 1, 1, 3]) > 0.18 {
            s += 2;
            continue;
        }
        let left_symbol = symbol(&r[s + 8..]);
        let mut at = s + 16;
        let mut values = Vec::new();
        while at + 9 <= r.len() && values.len() < 32 {
            let val = symbol(&r[at..]);
            if at + 17 <= r.len()
                && crate::linear::pattern_error(&r[at + 8..], &[7, 1, 1, 3, 1, 1, 1, 2, 1]) < 0.18
            {
                if let Some((_, cluster)) = left_symbol.or(val)
                    && !values.is_empty()
                    && left_symbol.is_none_or(|(_, c)| c == cluster)
                    && val.is_none_or(|(_, c)| c == cluster)
                {
                    out.push(Row {
                        left: left_symbol.map(|(v, _)| v),
                        right: val.map(|(v, _)| v),
                        cluster,
                        values: values
                            .iter()
                            .map(|&v: &Option<(usize, usize)>| {
                                v.and_then(|(v, c)| if c == cluster { Some(v) } else { None })
                            })
                            .collect(),
                        x0: crate::numeric::usize_f32(offsets[s]),
                        x1: crate::numeric::usize_f32(offsets[at + 17]),
                        y,
                    });
                }
                break;
            }
            values.push(val);
            // Compact PDF417 ends after the data cells with a single-module
            // black bar. It has no right row indicator or full stop pattern.
            let module = r[at..at + 8].iter().sum::<f32>() / 17.;
            if r[at + 8] >= module * 0.5
                && r[at + 8] <= module * 1.8
                && (at + 9 == r.len() || r[at + 9] >= module * 1.75)
                && let Some((left, cluster)) = left_symbol
            {
                out.push(Row {
                    left: Some(left),
                    right: None,
                    cluster,
                    values: values
                        .iter()
                        .map(|v| v.and_then(|(value, c)| (c == cluster).then_some(value)))
                        .collect(),
                    x0: crate::numeric::usize_f32(offsets[s]),
                    x1: crate::numeric::usize_f32(offsets[at + 9]),
                    y,
                });
            }
            at += 8;
        }
        s += 2;
    }
    out
}
fn numeric(values: &[usize]) -> Option<Vec<u8>> {
    let mut decimal = vec![0u8];
    for &v in values {
        let mut carry = v;
        for d in decimal.iter_mut().rev() {
            let x = *d as usize * 900 + carry;
            *d = (x % 10).to_le_bytes()[0];
            carry = x / 10;
        }
        while carry > 0 {
            decimal.insert(0, (carry % 10).to_le_bytes()[0]);
            carry /= 10;
        }
    }
    if decimal.first() != Some(&1) {
        return None;
    }
    Some(decimal[1..].iter().map(|&d| d + b'0').collect())
}
fn text_value(
    v: usize,
    mode: &mut usize,
    shift: &mut Option<usize>,
    out: &mut Vec<u8>,
) -> Option<()> {
    let active = shift.take().unwrap_or(*mode);
    let c = match active {
        0 => match v {
            0..=25 => Some(b'A' + (v).to_le_bytes()[0]),
            26 => Some(b' '),
            27 => {
                *mode = 1;
                None
            }
            28 => {
                *mode = 2;
                None
            }
            29 => {
                *shift = Some(3);
                None
            }
            _ => return None,
        },
        1 => match v {
            0..=25 => Some(b'a' + (v).to_le_bytes()[0]),
            26 => Some(b' '),
            27 => {
                *shift = Some(0);
                None
            }
            28 => {
                *mode = 2;
                None
            }
            29 => {
                *shift = Some(3);
                None
            }
            _ => return None,
        },
        2 => match v {
            0..=24 => Some(b"0123456789&\r\t,:#-.$/+%*=^"[v]),
            25 => {
                *mode = 3;
                None
            }
            26 => Some(b' '),
            27 => {
                *mode = 1;
                None
            }
            28 => {
                *mode = 0;
                None
            }
            29 => {
                *shift = Some(3);
                None
            }
            _ => return None,
        },
        3 => match v {
            0..=28 => Some(b";<>@[\\]_`~!\r\t,:\n-.$/\"|*()?{}'"[v]),
            29 => {
                *mode = 0;
                None
            }
            _ => return None,
        },
        _ => return None,
    };
    if let Some(c) = c {
        out.push(c);
    }
    Some(())
}
#[cfg(test)]
fn payload(code: &[usize]) -> Option<Vec<u8>> {
    Some(parse_payload(code)?.text.into_bytes())
}
/// `MicroPDF417` omits the length descriptor and begins in byte compaction.
pub(crate) fn micro_payload(words: &[usize]) -> Option<crate::qr::Payload> {
    let mut framed = Vec::with_capacity(words.len() + 2);
    framed.push(words.len() + 1);
    framed.extend_from_slice(words);
    let payload = parse_payload_mode(&framed, 901)?;
    Some(crate::qr::Payload {
        bytes: payload.bytes,
        text: payload.text,
        corrected: 0,
        gs1: payload.component,
        reader_initialization: payload.reader_initialization,
        structured_append: payload.structured_append,
    })
}
pub(crate) struct DecodedPayload {
    pub(crate) bytes: Vec<u8>,
    pub(crate) text: String,
    pub(crate) reader_initialization: bool,
    pub(crate) structured_append: Option<crate::StructuredAppend>,
    /// Data after codeword 920: a GS1 Composite CC-B or CC-C component.
    pub(crate) component: bool,
}
impl DecodedPayload {
    /// The read as it is reported: as `format`, or as a composite component with
    /// its element string, or `None` for a component whose bit stream does not
    /// decode.
    pub(crate) fn reported(self, format: &'static str) -> Option<Reported> {
        let (format, text) = if self.component {
            let text = crate::composite::component_text(&self.bytes)?;
            ("GS1Composite", text)
        } else {
            (format, self.text)
        };
        Some(Reported {
            format,
            text,
            gs1: self.component,
            bytes: self.bytes,
            reader_initialization: self.reader_initialization,
            structured_append: self.structured_append,
        })
    }
}
pub(crate) struct Reported {
    pub(crate) format: &'static str,
    pub(crate) text: String,
    pub(crate) gs1: bool,
    pub(crate) bytes: Vec<u8>,
    pub(crate) reader_initialization: bool,
    pub(crate) structured_append: Option<crate::StructuredAppend>,
}
/// Text-compaction codewords as ASCII, as used by the Macro PDF417 file id.
fn text_codewords(values: &[usize]) -> Option<String> {
    let (mut mode, mut shift, mut out) = (0, None, Vec::new());
    for &v in values {
        text_value(v / 30, &mut mode, &mut shift, &mut out)?;
        text_value(v % 30, &mut mode, &mut shift, &mut out)?;
    }
    String::from_utf8(out).ok()
}
/// Macro PDF417 control block after a 928 codeword: five-digit segment index,
/// file id, optional tagged fields and the optional last-segment terminator
/// 922. Returns the next codeword position and the sequence position, which is
/// only exposed once the segment count is known (field 1 or a terminator).
fn macro_block(
    code: &[usize],
    mut at: usize,
    end: usize,
) -> Option<(usize, Option<crate::StructuredAppend>)> {
    let digits = numeric(&[*code.get(at)?, *code.get(at + 1)?])?;
    at += 2;
    if digits.len() != 5 || at > end {
        return None;
    }
    let index: usize = std::str::from_utf8(&digits).ok()?.parse().ok()?;
    let begin = at;
    while at < end && code[at] < 900 {
        at += 1;
    }
    let id = text_codewords(&code[begin..at])?;
    let mut count = None;
    let mut last = false;
    while at < end {
        match code[at] {
            923 => {
                let tag = *code.get(at + 1)?;
                at += 2;
                let begin = at;
                while at < end && code[at] < 900 {
                    at += 1;
                }
                if tag == 1 {
                    let digits = numeric(code.get(begin..at.min(begin + 15))?)?;
                    count = std::str::from_utf8(&digits).ok()?.parse::<usize>().ok();
                }
            }
            922 => {
                last = true;
                at += 1;
                break;
            }
            _ => break,
        }
    }
    let count = count.or(last.then_some(index + 1));
    Some((
        at,
        count.map(|count| crate::StructuredAppend {
            index: index + 1,
            count,
            id: Some(id),
            parity: None,
        }),
    ))
}
fn parse_payload(code: &[usize]) -> Option<DecodedPayload> {
    parse_payload_mode(code, 900)
}

#[expect(
    clippy::too_many_lines,
    reason = "PDF417 compaction modes share a payload cursor, ECI and macro state in one sequential dispatcher."
)]
fn parse_payload_mode(code: &[usize], initial_mode: usize) -> Option<DecodedPayload> {
    let length = *code.first()?;
    if length < 2 || length > code.len() {
        return None;
    }
    let mut at = 1;
    let mut out = Vec::new();
    let mut mode = 0;
    let mut shift = None;
    let mut eci = None;
    let mut segment_start = 0;
    let mut text = String::new();
    let mut compaction = initial_mode;
    let mut reader_initialization = false;
    let mut component = false;
    let mut structured_append = None;
    while at < length {
        let mut c = code[at];
        at += 1;
        // An ECI boundary changes character interpretation, not the active
        // compaction mode. Continue byte/numeric segments after that boundary.
        if c < 900 && compaction != 900 {
            at -= 1;
            c = compaction;
        }
        match c {
            0..=899 => {
                text_value(c / 30, &mut mode, &mut shift, &mut out)?;
                text_value(c % 30, &mut mode, &mut shift, &mut out)?;
            }
            900 => {
                compaction = 900;
                mode = 0;
                shift = None;
            }
            913 => {
                // A pending punctuation shift can be the text padding before
                // a byte shift. The byte consumes it; it must not affect the
                // next text-compacted character.
                shift = None;
                let b = *code.get(at)?;
                if b > 255 {
                    return None;
                }
                out.push((b).to_le_bytes()[0]);
                at += 1;
            }
            901 | 924 => {
                compaction = c;
                let begin = at;
                while at < length && code[at] < 900 {
                    at += 1;
                }
                let values = &code[begin..at];
                // A byte-latch run whose length is a multiple of five is read
                // as raw bytes unless a value above 255 proves it is a group.
                let groups = if c == 901
                    && !(!values.is_empty()
                        && values.len().is_multiple_of(5)
                        && values[values.len() - 5..].iter().any(|&v| v > 255))
                {
                    values.len().saturating_sub(1) / 5
                } else {
                    values.len() / 5
                };
                for block in values[..groups * 5].as_chunks::<5>().0 {
                    let mut value = 0u64;
                    for &v in block {
                        value = value * 900 + v as u64;
                    }
                    if value >= 1u64 << 48 {
                        return None;
                    }
                    for i in (0..6).rev() {
                        out.push((value >> (i * 8)).to_le_bytes()[0]);
                    }
                }
                if c == 924 && !values.len().is_multiple_of(5) {
                    return None;
                }
                for &v in &values[groups * 5..] {
                    if v > 255 {
                        return None;
                    }
                    out.push((v).to_le_bytes()[0]);
                }
            }
            902 => {
                compaction = 902;
                while at < length && code[at] < 900 {
                    let start = at;
                    while at < length && at - start < 15 && code[at] < 900 {
                        at += 1;
                    }
                    out.extend(numeric(&code[start..at])?);
                }
            }
            925..=927 => {
                // Unknown character sets matter only when bytes follow them.
                if out.len() > segment_start {
                    text.push_str(&crate::encoding::decode_segment(
                        &out[segment_start..],
                        eci,
                    )?);
                }
                segment_start = out.len();
                let first = *code.get(at)?;
                let (number, next) = match c {
                    927 => (first, at + 1),
                    926 => (900 + first * 900 + *code.get(at + 1)?, at + 2),
                    _ => (810_900 + first, at + 1),
                };
                (eci, at) = (Some(number), next);
            }
            928 => {
                let (next, sequence) = macro_block(code, at, length)?;
                at = next;
                structured_append = sequence;
            }
            921 if at == 2 => reader_initialization = true,
            crate::composite::COMPONENT_MARKER if at == 2 => component = true,
            _ => return None,
        }
    }
    if out.is_empty() {
        return None;
    }
    if out.len() > segment_start {
        text.push_str(&crate::encoding::decode_segment(
            &out[segment_start..],
            eci,
        )?);
    }
    Some(DecodedPayload {
        bytes: out,
        text,
        reader_initialization,
        structured_append,
        component,
    })
}
/// The rows, the data columns and the check codewords most indicators agree on.
fn group_metadata(rows: &[Row]) -> Option<(usize, usize, usize)> {
    let mut votes = [[0; 31]; 3];
    for r in rows {
        // The right indicators are those of the left side, two clusters on.
        let sides = [(r.left, r.cluster), (r.right, r.cluster + 2)];
        for (indicator, cluster) in sides {
            if let Some(indicator) = indicator {
                let kind = cluster % 3;
                votes[kind][indicator % 30 + usize::from(kind == 2)] += 1;
            }
        }
    }
    let best = |kind: usize| {
        let (value, votes) = votes[kind].iter().enumerate().max_by_key(|(_, n)| **n)?;
        (*votes > 0).then_some(value)
    };
    metadata(best(0)?, best(1)?, best(2)?)
}
/// The rows, the data columns and the check codewords of a symbol, from what its indicators
/// tell of the row count and the correction level.
pub(crate) fn metadata(upper: usize, lower: usize, cols: usize) -> Option<(usize, usize, usize)> {
    let count = upper * 3 + lower % 3 + 1;
    let level = lower / 3;
    if !(3..=90).contains(&count) || !(1..=30).contains(&cols) || level > 8 || count * cols > 928 {
        return None;
    }
    let ecc = 1usize << (level + 1);
    if ecc >= count * cols {
        return None;
    }
    Some((count, cols, ecc))
}
fn decode_group(rows: &[Row]) -> Option<(DecodedPayload, usize)> {
    let (count, cols, ecc) = group_metadata(rows)?;
    let mut cells = vec![BTreeMap::<usize, usize>::new(); count * cols];
    for r in rows {
        let Some(index) = row_index(r).filter(|&index| index < count && r.values.len() == cols)
        else {
            continue;
        };
        for (i, v) in r.values.iter().enumerate() {
            if let Some(v) = v {
                *cells[index * cols + i].entry(*v).or_default() += 1;
            }
        }
    }
    let mut erasures = Vec::new();
    let mut code: Vec<usize> = cells
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if let Some((&v, _)) = c.iter().max_by_key(|(_, n)| *n) {
                v
            } else {
                erasures.push(i);
                0
            }
        })
        .collect();
    let corrected = reed_prime::correct(&mut code, ecc, &erasures)?;
    let (errors, erased) = (corrected.saturating_sub(erasures.len()), erasures.len());
    if erased > 0 && 2 * errors + erased + MIN_SPARE.min(ecc) > ecc {
        return None;
    }
    if code[0] != count * cols - ecc {
        return None;
    }
    let pp = parse_payload(&code);
    Some((pp?, corrected))
}
/// The row of a symbol that a line shows by its indicators, which must agree.
fn row_index(row: &Row) -> Option<usize> {
    let indicator = row.left.or(row.right)?;
    let agree = row.right.is_none_or(|right| right / 30 == indicator / 30);
    agree.then_some(indicator / 30 * 3 + row.cluster)
}

/// From where to where the rows of a decoded group reach, with those that no line shows.
fn symbol_height(group: &[Row]) -> Option<(f32, f32)> {
    let (count, ..) = group_metadata(group)?;
    let rows = group
        .iter()
        .filter_map(|row| Some((row_index(row)?, row.y)));
    let points = rows.filter(|row| row.0 < count);
    let fit = crate::pdf_localize::fit_line(points.map(|(i, y)| [y, crate::numeric::usize_f32(i)]));
    let at = |row: f32| fit.intercept + fit.slope * row;
    let ends = (at(-0.5), at(crate::numeric::usize_f32(count) - 0.5));
    Some((ends.0.min(ends.1), ends.0.max(ends.1)))
}

/// Reads the rows of an upright crop, from both ends.
fn read_rows(gray: &[u8], width: usize, height: usize) -> Vec<Detection> {
    let mut results: Vec<Detection> = Vec::new();
    for threshold in 0..2 {
        let mut groups: Vec<Vec<Row>> = Vec::new();
        let mut previous: &[u8] = &[];
        let mut bits = Vec::new();
        let mut run_offsets = Vec::new();
        let mut refined_runs = Vec::new();
        for y in (0..height).step_by((height / MOST_SCANLINES).max(1)) {
            let row = &gray[y * width..][..width];
            // A constant line cannot contain a start guard.
            if row.iter().all(|&value| value == row[0]) {
                continue;
            }
            if previous == row {
                // The loop over both directions leaves the bits reversed.
                bits.reverse();
            } else {
                crate::threshold_into(row, threshold, &mut bits);
                previous = row;
            }
            for reversed in [false, true] {
                if reversed {
                    bits.reverse();
                }
                for mut r in read_row_reuse(
                    &bits,
                    row,
                    reversed,
                    crate::numeric::usize_f32(y),
                    &mut run_offsets,
                    &mut refined_runs,
                ) {
                    if reversed {
                        let x0 = crate::numeric::usize_f32(width) - r.x1;
                        r.x1 = crate::numeric::usize_f32(width) - r.x0;
                        r.x0 = x0;
                    }
                    let span = r.x1 - r.x0;
                    if let Some(g) = groups.iter_mut().find(|g| {
                        let p = &g[g.len() - 1];
                        p.values.len() == r.values.len()
                            && (p.x0 - r.x0).abs() < span * 0.15
                            && (p.x1 - r.x1).abs() < span * 0.15
                            && r.y - p.y < span * 0.2
                    }) {
                        g.push(r);
                    } else {
                        groups.push(vec![r]);
                    }
                }
            }
        }
        for group in groups.iter().filter(|group| group.len() >= 3) {
            let Some((read, corrected)) = decode_group(group)
                .and_then(|(read, corrected)| Some((read.reported("PDF417")?, corrected)))
            else {
                continue;
            };
            let x0 = group.iter().map(|r| r.x0).fold(f32::INFINITY, f32::min);
            let x1 = group.iter().map(|r| r.x1).fold(f32::NEG_INFINITY, f32::max);
            let (y0, y1) = (group[0].y, group[group.len() - 1].y);
            let (y0, y1) = symbol_height(group).map_or((y0, y1), |(a, b)| (a.min(y0), b.max(y1)));
            if results.iter().any(|r| {
                let [x, y] = r.polygon[0];
                r.text == read.text && (x - x0).hypot(y - y0) < (x1 - x0) * 0.3
            }) {
                continue;
            }
            results.push(Detection {
                assembled_rows: false,
                bytes: Some(read.bytes),
                structured_append: read.structured_append,
                reader_initialization: read.reader_initialization,
                linked: false,
                addon: None,
                codabar_start_stop: None,
                format: read.format.into(),
                text: read.text,
                polygon: [[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
                support: group.len(),
                error: crate::numeric::usize_f32(corrected),
                gs1: read.gs1,
            });
        }
    }
    results
}

/// Whether a quadrilateral reaches within a few pixels of the image border.
fn touches_border(polygon: &[[f32; 2]; 4], w: usize, h: usize) -> bool {
    let margin = 8.;
    polygon.iter().any(|p| {
        p[0] < margin
            || p[1] < margin
            || p[0] > crate::numeric::usize_f32(w) - margin
            || p[1] > crate::numeric::usize_f32(h) - margin
    })
}
/// Reads symbols at any angle in upright crops laid out along their guards, with the retry
/// limits of a scanner `mode` (0 Low, 1 Medium). A frame that localizes a symbol but reads
/// none is read again after sharpening.
pub fn detect(
    gray: &[u8],
    w: usize,
    h: usize,
    regions: &mut crate::regions::Regions,
    mode: usize,
) -> (Vec<Detection>, bool) {
    let localized = |regions: &crate::regions::Regions| {
        regions
            .candidates
            .iter()
            .filter(|region| region.format == "PDF417")
            .count()
    };
    let before = localized(regions);
    let (results, limited) = detect_plain(gray, w, h, regions, mode);
    // Blur in which the guards are still found but that merges the narrow runs of
    // every codeword: read the frame again after sharpening. Its regions stay those of
    // the plain pass.
    if results.is_empty()
        && localized(regions) > before
        && w * h <= crate::qr_detect::SHARPEN_MAX_PIXELS
    {
        let sharp = crate::qr_enhance::sharpen(gray, w, h);
        let (sharp_results, sharp_limited) =
            detect_plain(&sharp, w, h, &mut crate::regions::Regions::default(), mode);
        return (sharp_results, limited || sharp_limited);
    }
    (results, limited)
}

/// Crops that may still be read by template matching.
struct Rereads {
    left: usize,
    /// How many again after a read.
    most: usize,
    /// Only crops of proposals at the image border.
    border: bool,
}

/// Read a localized proposal from an upright crop at `scale` times its size: laid out along
/// its rows, if they slope, or as it was localized.
fn read_proposal(
    gray: &[u8],
    (w, h): (usize, usize),
    polygon: [[f32; 2]; 4],
    scale: f32,
    rereads: &mut Rereads,
) -> Option<Vec<Detection>> {
    let crop = crate::pdf_localize::rectify(gray, w, h, polygon, scale)?;
    let level = drift::measure(&crop.0, crop.1, crop.2).and_then(|drift| {
        // The right edge of the crop moves with the rows.
        let [left_top, top, bottom, left_bottom] = polygon;
        let share = drift / crate::numeric::usize_f32(crop.2);
        let moved = |corner: [f32; 2]| [0, 1].map(|i| corner[i] + (bottom[i] - top[i]) * share);
        let level = [left_top, moved(top), moved(bottom), left_bottom];
        crate::pdf_localize::rectify(gray, w, h, level, scale)
    });
    let again = !rereads.border || touches_border(&polygon, w, h);
    for (pixels, width, height, mut t) in level.into_iter().chain([crop]) {
        let mut found = read_rows(&pixels, width, height);
        if found.is_empty() && again {
            let mut read = grid::read(&pixels, width, height, &mut rereads.left);
            if let Some(Err(outline)) = read {
                let outline = outline.map(|[x, y]| crate::qr_detect::map(&t, x, y));
                read = crate::pdf_localize::rectify(gray, w, h, outline, scale).and_then(
                    |(pixels, width, height, placed)| {
                        t = placed;
                        grid::read(&pixels, width, height, &mut rereads.left)
                    },
                );
            }
            if let Some(Ok(read)) = read {
                found = vec![read];
                // More symbols of a sheet are worth the same effort.
                rereads.left = rereads.most;
            }
        }
        if !found.is_empty() {
            for read in &mut found {
                read.polygon = read.polygon.map(|p| crate::qr_detect::map(&t, p[0], p[1]));
            }
            return Some(found);
        }
    }
    Some(Vec::new())
}

/// One read of the symbols that their guards localize in `gray`.
fn detect_plain(
    gray: &[u8],
    w: usize,
    h: usize,
    regions: &mut crate::regions::Regions,
    mode: usize,
) -> (Vec<Detection>, bool) {
    let mut results: Vec<Detection> = Vec::new();
    let (proposals, mut limited) = crate::pdf_localize::proposals(gray, w, h);
    let most = if mode == 0 {
        BORDER_REREADS
    } else {
        GRID_REREADS
    };
    let mut rereads = Rereads {
        left: most,
        most,
        border: mode == 0,
    };
    for crate::pdf_localize::Proposal {
        quad: polygon,
        support,
        module,
    } in proposals
    {
        // The crop of a larger proposal can span several symbols of a sheet: only a read
        // of about the proposal's size covers it.
        let area = crate::regions::area(&polygon).abs();
        if results.iter().any(|d| {
            crate::regions::overlap(&d.polygon, &polygon) > 0.7
                && crate::regions::area(&d.polygon).abs() <= area * 2.
        }) {
            continue;
        }
        regions.add("PDF417", polygon, 1., support);
        // Wide modules read as well from fewer pixels.
        let scale = (CROP_MODULE / module).min(1.);
        let scales: &[f32] = if area < SMALL_AREA {
            &[1., 2.]
        } else {
            &[scale]
        };
        let mut found = Vec::new();
        for &scale in scales {
            let reads = read_proposal(gray, (w, h), polygon, scale, &mut rereads);
            limited |= reads.is_none();
            found = reads.unwrap_or_default();
            if !found.is_empty() {
                break;
            }
        }
        for read in found {
            let same = results.iter_mut().find(|d| {
                d.text == read.text && crate::regions::overlap(&d.polygon, &read.polygon) > 0.65
            });
            match same {
                // A read from a crop of several symbols of a sheet can outline its neighbours
                // too; a smaller crop gives the symbol its own outline.
                Some(d) => {
                    if crate::regions::area(&read.polygon).abs()
                        < crate::regions::area(&d.polygon).abs() * 0.5
                    {
                        d.polygon = read.polygon;
                    }
                }
                None => results.push(read),
            }
        }
    }
    drop_conflicting_corrections(&mut results);
    (results, limited)
}

/// Two different payloads decoded at the same place cannot both be right.
/// Low error-correction levels let a damaged row group "correct" into another
/// valid codeword, so the read that needed more corrections is dropped.
fn drop_conflicting_corrections(results: &mut Vec<Detection>) {
    let keep: Vec<bool> = results
        .iter()
        .map(|read| {
            read.error == 0.
                || !results.iter().any(|other| {
                    other.text != read.text
                        && other.error < read.error
                        && crate::regions::overlap(&other.polygon, &read.polygon) > 0.5
                })
        })
        .collect();
    let mut keep = keep.into_iter();
    results.retain(|_| keep.next().unwrap_or(true));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::numeric::{f32_u8, f32_usize, usize_f32};

    /// `pixels` turned and shrunk into the middle of a light image.
    fn turned(
        (pixels, w, h): &(Vec<u8>, usize, usize),
        shrink: f32,
        degrees: f32,
    ) -> (Vec<u8>, usize, usize) {
        let (width, height) = (320usize, 160usize);
        let (sin, cos) = degrees.to_radians().sin_cos();
        let value = |x: f32, y: f32| {
            let (x, y) = (x - 160., y - 80.);
            let along = (x * cos + y * sin) * shrink + usize_f32(*w) / 2.;
            let across = (y * cos - x * sin) * shrink + usize_f32(*h) / 2.;
            if along < 0. || across < 0. || along >= usize_f32(*w) || across >= usize_f32(*h) {
                return 255.;
            }
            f32::from(pixels[f32_usize(across) * w + f32_usize(along)])
        };
        let out = (0..width * height)
            .map(|at| {
                let (x, y) = (usize_f32(at % width), usize_f32(at / width));
                let sum: f32 = (0..16)
                    .map(|i| {
                        let part = |i: usize| (usize_f32(i) + 0.5) / 4.;
                        value(x + part(i % 4), y + part(i / 4))
                    })
                    .sum();
                f32_u8(sum / 16.)
            })
            .collect();
        (out, width, height)
    }

    #[test]
    fn small_tilted_symbols_without_a_stop_guard_read() {
        let symbol = grid::tests::render(false, 4.8, 1.);
        for degrees in [0., 5., -8.] {
            let (image, w, h) = turned(&symbol, 4., degrees);
            let mut regions = crate::regions::Regions::default();
            let (reads, _) = detect_plain(&image, w, h, &mut regions, 0);
            assert_eq!(reads.len(), 1, "{degrees} degrees");
            assert_eq!(reads[0].text, grid::tests::TEXT);
        }
    }

    #[test]
    fn macro_control_block_reports_the_sequence_position() {
        // Text "AB", then 928, index 00000 (codewords 111 100), file id "AB",
        // and the last-segment terminator 922.
        let parsed = parse_payload(&[7, 1, 928, 111, 100, 1, 922]).expect("macro block parses");
        assert_eq!(parsed.text, "AB");
        let append = parsed.structured_append.expect("segment count is known");
        assert_eq!((append.index, append.count), (1, 1));
        assert_eq!(append.id.as_deref(), Some("AB"));
    }

    #[test]
    fn macro_block_without_a_known_count_is_not_a_sequence() {
        let parsed = parse_payload(&[6, 1, 928, 111, 100, 1]).expect("macro block parses");
        assert!(parsed.structured_append.is_none());
    }

    #[test]
    fn eci_codeword_before_a_text_run_selects_its_charset() {
        let parsed = parse_payload(&[4, 927, 3, 1]).expect("ECI 3 parses");
        assert_eq!(parsed.text, "AB");
    }

    #[test]
    fn conflicting_reads_keep_the_one_with_fewer_corrections() {
        let read = |text: &str, x: f32, error: f32| Detection {
            assembled_rows: false,
            bytes: None,
            structured_append: None,
            reader_initialization: false,
            linked: false,
            addon: None,
            codabar_start_stop: None,
            format: "PDF417".into(),
            text: text.into(),
            polygon: [[x, 0.], [x + 100., 0.], [x + 100., 40.], [x, 40.]],
            support: 20,
            error,
            gs1: false,
        };
        let mut results = vec![
            read("right", 0., 0.),
            read("miscorrected", 5., 1.),
            read("elsewhere", 300., 2.),
            read("also uncorrected", 3., 0.),
        ];
        drop_conflicting_corrections(&mut results);
        let texts: Vec<_> = results.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["right", "elsewhere", "also uncorrected"]);
    }

    #[test]
    fn dense_lookup_matches_sorted_reference_for_every_pattern() {
        let reference = sorted_lookup_reference();
        for pattern in 0..(1_u32 << 17) {
            let expected = reference
                .binary_search_by_key(&pattern, |entry| entry.0)
                .ok()
                .map(|index| (reference[index].1, reference[index].2));
            assert_eq!(lookup(pattern), expected, "pattern {pattern:#07x}");
        }
        for row in CODES {
            for &pattern in &row {
                assert!(lookup(pattern).is_some());
            }
        }
    }

    #[test]
    fn dense_lookup_rejects_invalid_fixed_bits() {
        assert_eq!(lookup(0), None);
        assert_eq!(lookup(0x1_0001), None);
        assert_eq!(lookup(0xffff), None);
        for row in CODES {
            for &pattern in &row {
                assert_eq!(lookup(pattern | (1 << 20)), None);
            }
        }
    }

    #[test]
    #[expect(
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        reason = "Bounded test generator uses positive module widths and mirrors the integer guard's production casts."
    )]
    fn integer_guard_bounds_preserve_subpixel_accepted_starts() {
        let pattern = [8, 1, 1, 1, 1, 1, 1, 3];
        let mut seed = 48721_u32;
        let mut accepted = 0;
        for module in 1..=8 {
            for case in 0..512 {
                let mut random = || {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    seed
                };
                let mut widths = vec![5];
                widths.extend(
                    pattern.map(|n| (n * module + (random() % 3) as i32 - 1).max(1) as usize),
                );
                widths.push(5);
                let mut bits = Vec::new();
                let mut gray = Vec::new();
                for (i, width) in widths.into_iter().enumerate() {
                    let black = i % 2 == 1;
                    for _ in 0..width {
                        bits.push(black);
                        gray.push(if black {
                            (random() % 80) as u8
                        } else {
                            176 + (random() % 80) as u8
                        });
                    }
                }
                let reverse = case % 2 == 1;
                if reverse {
                    gray.reverse();
                }
                let (refined, offsets) = crate::refined_runs(&bits, &gray, reverse);
                let expected =
                    crate::linear::pattern_error(&refined[1..], &[8, 1, 1, 1, 1, 1, 1, 3]) <= 0.18;
                assert_eq!(accepted_start(&offsets, 1, &gray, reverse), expected);
                if expected {
                    accepted += 1;
                    assert!(possible_start(&offsets, 1));
                }
            }
        }
        assert!(accepted > 1000);
    }
    #[test]
    fn byte_compaction_continues_after_an_eci_boundary() {
        assert_eq!(
            payload(&[8, 901, 65, 927, 3, 66, 67, 900]),
            Some(b"ABC".to_vec())
        );
    }
    #[test]
    fn initialization_is_leading_metadata() {
        let read = parse_payload(&[3, 921, 1]).unwrap();
        assert_eq!(read.text, "AB");
        assert!(read.reader_initialization);
        assert!(parse_payload(&[4, 1, 921, 900]).is_none());
    }
    #[test]
    fn byte_shift_consumes_text_padding_shift() {
        assert_eq!(
            payload(&[5, 29, 913, 29, 13 * 30 + 4]),
            Some(b"A\x1dNE".to_vec())
        );
    }
    #[test]
    fn character_sets_change_at_eci_boundaries() {
        assert_eq!(
            payload(&[9, 927, 7, 913, 0xb0, 927, 3, 913, 0xa3]),
            Some("А£".as_bytes().to_vec())
        );
    }

    #[test]
    fn a_blurred_symbol_that_localizes_reads_after_sharpening() {
        // Low matches codewords against gray levels only at the image border.
        let symbol = grid::tests::render(true, 3., 2.);
        let (pixels, width, height) = shown(&symbol, symbol.1 + 60, 60);
        let mut regions = crate::regions::Regions::default();
        assert!(
            detect_plain(&pixels, width, height, &mut regions, 0)
                .0
                .is_empty()
        );
        let mut regions = crate::regions::Regions::default();
        let (reads, _) = detect(&pixels, width, height, &mut regions, 0);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, grid::tests::TEXT);
    }

    #[test]
    fn a_symbol_without_visible_narrow_bars_is_located_by_its_guard_and_reads() {
        let (pixels, width, height) = grid::tests::render(true, 4., 3.);
        let mut regions = crate::regions::Regions::default();
        let (reads, _) = detect_plain(&pixels, width, height, &mut regions, 1);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, grid::tests::TEXT);
    }

    #[test]
    fn grainy_symbols_with_wide_modules_read_from_smaller_crops() {
        for scale in [2, 4] {
            let (symbol, w, h) = grid::tests::render(true, 4., 0.6);
            let (width, height) = (w * scale, h * scale);
            let mut state = 1u32;
            let pixels: Vec<u8> = (0..width * height)
                .map(|i| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let level = symbol[i / width / scale * w + i % width / scale];
                    level.saturating_sub((state >> 26) as u8)
                })
                .collect();
            let mut regions = crate::regions::Regions::default();
            let (reads, _) = detect_plain(&pixels, width, height, &mut regions, 1);
            assert_eq!(reads.len(), 1, "{scale}");
            assert_eq!(reads[0].text, grid::tests::TEXT);
        }
    }

    #[test]
    fn a_symbol_that_fills_the_image_reads_in_both_directions() {
        let (symbol, w, h) = grid::tests::render(true, 3., 0.6);
        let (left, top) = (30, 8);
        let (width, height) = (w - 2 * left, h - 2 * top);
        let at = |x: usize, y: usize| symbol[(y + top) * w + x + left];
        let level: Vec<u8> = (0..width * height)
            .map(|i| at(i % width, i / width))
            .collect();
        let turned: Vec<u8> = (0..width * height)
            .map(|i| at(i / height, height - 1 - i % height))
            .collect();
        for (pixels, width, height) in [(level, width, height), (turned, height, width)] {
            let mut regions = crate::regions::Regions::default();
            let (reads, _) = detect_plain(&pixels, width, height, &mut regions, 1);
            assert_eq!(reads.len(), 1, "{width} by {height}");
            assert_eq!(reads[0].text, grid::tests::TEXT);
        }
    }

    #[test]
    fn a_crop_whose_rows_slope_is_laid_out_along_them() {
        // The rows sink by almost three of their heights over the symbol.
        let (pixels, w, h) = grid::tests::render(true, 3., 1.);
        let mut sloping = vec![255; w * (h + 24)];
        for (i, value) in sloping.iter_mut().enumerate() {
            let (x, y) = (i % w, i / w);
            if let Some(y) = y.checked_sub(x * 24 / w).filter(|&y| y < h) {
                *value = pixels[y * w + x];
            }
        }
        let size = (w, h + 24);
        let [right, bottom] = [w, h].map(usize_f32);
        let polygon = [[0., 0.], [right, 0.], [right, bottom], [0., bottom]];
        let mut rereads = Rereads {
            left: 1,
            most: 1,
            border: false,
        };
        let reads = read_proposal(&sloping, size, polygon, 1., &mut rereads).unwrap();
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, grid::tests::TEXT);
    }

    #[test]
    fn a_crop_laid_out_along_other_print_reads_as_it_was_localized() {
        // Stripes below the symbol slope, and its own rows do not.
        let (mut pixels, w, h) = grid::tests::render(true, 3., 1.);
        let below = (0..w * 2 * h).map(|i| (i / w + i % w * 24 / w) / 6 % 2 == 0);
        pixels.extend(below.map(|dark| if dark { 0 } else { 255 }));
        let h = 3 * h;
        let drift = drift::measure(&pixels, w, h).unwrap();
        assert!((drift + 24.).abs() < 3., "{drift}");
        let [right, bottom] = [w, h].map(usize_f32);
        let polygon = [[0., 0.], [right, 0.], [right, bottom], [0., bottom]];
        let mut rereads = Rereads {
            left: 2,
            most: 2,
            border: false,
        };
        let reads = read_proposal(&pixels, (w, h), polygon, 1., &mut rereads).unwrap();
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, grid::tests::TEXT);
    }

    #[test]
    fn a_row_without_indicators_does_not_hinder_the_others() {
        let mut rows = grid::tests::symbol_rows();
        (rows[4].left, rows[4].right) = (None, None);
        rows.extend(grid::tests::symbol_rows());
        let (payload, _) = decode_group(&rows).unwrap();
        assert_eq!(payload.text, grid::tests::TEXT);
    }

    #[test]
    fn the_rows_that_some_lines_show_tell_the_height_of_the_symbol() {
        // Lines on the rows 2 to 5 of 9, and one with indicators that disagree.
        let mut rows = grid::tests::symbol_rows();
        rows.truncate(7);
        rows[6].right = Some(89);
        for row in &mut rows {
            row.y = 100. - 10. * row.y;
        }
        let (top, bottom) = symbol_height(&rows[2..]).unwrap();
        assert!((top - 15.).abs() < 0.1 && (bottom - 105.).abs() < 0.1);
    }

    /// The first `width` columns of a symbol, or more light ones, between `margin` light lines.
    fn shown(
        (pixels, w, _): &(Vec<u8>, usize, usize),
        width: usize,
        margin: usize,
    ) -> (Vec<u8>, usize, usize) {
        let blank = vec![255; margin * width];
        let mut image = blank.clone();
        for line in pixels.chunks(*w) {
            image.extend_from_slice(&line[..width.min(*w)]);
            image.resize(image.len().next_multiple_of(width), 255);
        }
        image.extend_from_slice(&blank);
        let height = image.len() / width;
        (image, width, height)
    }

    #[test]
    fn low_reads_a_symbol_that_the_image_border_cuts() {
        // The right indicator and the stop pattern are missing, or half the stop pattern.
        let symbol = grid::tests::render(true, 3., 0.6);
        for modules in [10 + 17 * 6, 10 + 17 * 7 + 9] {
            let (pixels, w, h) = shown(&symbol, 3 * modules, 60);
            let mut regions = crate::regions::Regions::default();
            let (reads, _) = detect_plain(&pixels, w, h, &mut regions, 0);
            assert_eq!(reads.len(), 1, "{modules}");
            assert_eq!(reads[0].text, grid::tests::TEXT);
        }
    }

    #[test]
    fn a_crop_that_cuts_rows_off_is_laid_out_anew() {
        let symbol = grid::tests::render(true, 3., 1.6);
        let (pixels, w, h) = shown(&symbol, symbol.1, 20);
        let right = usize_f32(w);
        // Seven of nine rows of eight lines, which begin on line 28.
        let polygon = [[0., 28.], [right, 28.], [right, 84.], [0., 84.]];
        let mut rereads = Rereads {
            left: 2,
            most: 5,
            border: false,
        };
        let reads = read_proposal(&pixels, (w, h), polygon, 1., &mut rereads).unwrap();
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, grid::tests::TEXT);
        let [[_, top], _, [_, bottom], _] = reads[0].polygon;
        assert!((top - 28.).abs() < 3. && (bottom - 100.).abs() < 3.);
        // A read allows as many more as before.
        assert_eq!(rereads.left, 5);
    }

    #[test]
    fn a_flat_symbol_between_the_sampled_rows_is_located() {
        // Rows of two lines: 18 of 2,400 lines, of which every twelfth is probed.
        let (symbol, w, _) = grid::tests::render(true, 3., 0.6);
        let lines: Vec<&[u8]> = symbol.chunks(w).skip(8).take(72).step_by(4).collect();
        for y in 1200..1212 {
            let mut pixels = vec![255; w * 2400];
            pixels[y * w..][..lines.len() * w].copy_from_slice(&lines.concat());
            let (found, _) = crate::pdf_localize::proposals(&pixels, w, 2400);
            assert!(!found.is_empty(), "line {y}");
        }
    }

    #[test]
    fn a_stop_guard_that_runs_on_does_not_change_the_height() {
        let (mut pixels, w, h) = grid::tests::render(true, 3., 0.6);
        let line = pixels[8 * w..9 * w].to_vec();
        let stop = w - 30 - 54..w;
        for _ in 0..60 {
            let from = pixels.len();
            pixels.resize(from + w, 255);
            pixels[from..][stop.clone()].copy_from_slice(&line[stop.clone()]);
        }
        // The bars of the stop pattern go on below the symbol.
        for y in h - 8..h {
            pixels[y * w..][stop.clone()].copy_from_slice(&line[stop.clone()]);
        }
        let (found, _) = crate::pdf_localize::proposals(&pixels, w, h + 60);
        let [_, _, [_, bottom], _] = found[0].quad;
        assert!((70. ..95.).contains(&bottom), "{bottom}");
    }

    #[test]
    fn print_below_a_symbol_does_not_pull_its_edge_down() {
        // A Compact symbol with print two lines below its right half.
        let (mut pixels, width, height) = grid::tests::render(false, 3., 0.6);
        pixels.resize(width * (height + 40), 255);
        for line in pixels.chunks_mut(width).skip(82).take(28) {
            for (x, level) in line.iter_mut().enumerate().skip(width / 2) {
                if x / 4 % 3 != 0 {
                    *level = 40;
                }
            }
        }
        let (found, _) = crate::pdf_localize::proposals(&pixels, width, height + 40);
        assert!(found.iter().any(|p| {
            let side = |[x, y]: [f32; 2], [to, below]: [f32; 2]| (x - to).hypot(y - below);
            let (left, right) = (side(p.quad[0], p.quad[3]), side(p.quad[1], p.quad[2]));
            (left / right - 1.).abs() < 0.1 && left < 90.
        }));
    }

    #[test]
    fn rows_that_spread_are_outlined_by_both_edges() {
        // Seen at an angle: the rows leave the start guard askew and spread.
        let (symbol, width, height) = grid::tests::render(true, 3., 0.6);
        let (w, h) = (usize_f32(width), usize_f32(height));
        let tall = height * 3;
        for askew in [-0.2, 0.2] {
            let share = |x: f32| 0.6 + 0.4 * x / w;
            let pixels: Vec<u8> = (0..width * tall)
                .map(|i| {
                    let (x, y) = (usize_f32(i % width), usize_f32(i / width));
                    let middle = h * 1.5 + askew * (x - w / 2.);
                    let row = ((y - middle) / share(x) + h / 2.).round();
                    if (0. ..h).contains(&row) {
                        symbol[f32_usize(row) * width + i % width]
                    } else {
                        255
                    }
                })
                .collect();
            let (found, _) = crate::pdf_localize::proposals(&pixels, width, tall);
            assert!(
                found.iter().any(|p| {
                    let [left, right] = [[0, 3], [1, 2]].map(|[a, b]| {
                        let ([x, y], [to, below]) = (p.quad[a], p.quad[b]);
                        (x - to).hypot(y - below)
                    });
                    (0.5..0.8).contains(&(left / right))
                }),
                "askew by {askew}"
            );
        }
    }

    #[test]
    fn a_stroke_across_a_guard_does_not_cut_the_symbol_short() {
        // A dark stroke covers the start guard and the quiet zone beside it.
        let (mut pixels, width, height) = grid::tests::render(true, 3., 0.6);
        for line in pixels.chunks_mut(width).skip(36).take(12) {
            line[..90].fill(30);
        }
        let (boxes, _) = crate::pdf_localize::proposals(&pixels, width, height);
        let tallest = boxes
            .iter()
            .map(|p| p.quad)
            .map(|q| q[3][1].min(q[2][1]) - q[0][1].max(q[1][1]))
            .fold(0., f32::max);
        assert!(tallest > 66., "{tallest}");
    }

    /// The heights of the level crops of a symbol on `paper` whose start guard touches the
    /// left image border, with 200 lines of `surface` above and below it.
    fn heights_at_the_border(paper: u8, surface: u8) -> Vec<f32> {
        let (symbol, width, height) = grid::tests::render(true, 3., 0.6);
        let (cut, margin) = (29, 200);
        let size = (width - cut + 40, height + 2 * margin);
        let mut pixels = vec![surface; size.0 * size.1];
        for (y, line) in symbol.chunks(width).enumerate() {
            for (to, &level) in pixels[(y + margin) * size.0..].iter_mut().zip(&line[cut..]) {
                *to = level.min(paper);
            }
        }
        let (found, _) = crate::pdf_localize::proposals(&pixels, size.0, size.1);
        found
            .iter()
            .map(|p| p.quad)
            .filter(|q| (q[0][1] - q[1][1]).abs() < 1.)
            .map(|q| q[3][1] - q[0][1])
            .collect()
    }

    #[test]
    fn a_guard_at_the_image_border_ends_with_the_symbol() {
        // White and gray paper, and a white label on a dark table.
        for (paper, surface) in [(255, 255), (150, 150), (255, 40)] {
            let heights = heights_at_the_border(paper, surface);
            assert_ne!(heights.len(), 0);
            for height in heights {
                assert!(
                    (60. ..120.).contains(&height),
                    "{paper} {surface}: {height}"
                );
            }
        }
    }
}

#[cfg(test)]
mod micro_metadata_tests {
    #[test]
    fn reader_initialization_is_metadata_before_text_latch() {
        let payload = super::micro_payload(&[921, 900, 29]).unwrap();
        assert_eq!(payload.text, "A");
        assert_eq!(payload.bytes, b"A");
        assert!(payload.reader_initialization);
        assert!(super::micro_payload(&[900, 29, 921]).is_none());
    }
}
