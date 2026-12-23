//! `DataBar` symbols that the scan lines of the whole image miss, read on patches of bars.
use crate::multiformat::databar_gray::{self, same_symbol};
use crate::multiformat::formats::{DATA_BAR, DATA_BAR_EXPANDED};
use crate::multiformat::numeric::f64_f32;
use crate::multiformat::{Detection, Scan, bar_patches};
use crate::scanner::Effort;
use crate::scanner::read::Read;

/// Patches that may fail beyond those that read, in Low and in Medium: in ordinary photos
/// most are print.
const PATIENCE: [usize; 2] = [3, 6];
/// Pixels of the failing patches and of the rows read again on them in one image.
const PIXELS: f32 = 2.5e6;
/// Drops of the rows of a symbol per pixel across its bars that are tried in Low and in Medium.
const SLOPES: [&[f32]; 2] = [&[0.], &[0., 0.08, -0.08]];

/// Reads the patches of the image that `reads` and `scans` do not cover in the `selected`
/// formats. `None` without a read, since a scan makes the caller merge the unread regions.
pub(super) fn read(
    pixels: &[u8],
    size: [usize; 2],
    selected: u64,
    effort: Effort,
    reads: &[Read],
    scans: &[Scan],
) -> Option<Scan> {
    let formats = selected & (DATA_BAR | DATA_BAR_EXPANDED);
    if formats == 0 {
        return None;
    }
    let known = reads
        .iter()
        .map(|read| read.polygon.map(|point| point.map(f64_f32)));
    let scanned = scans.iter().flat_map(|scan| &scan.barcodes);
    let mut known: Vec<_> = known.chain(scanned.map(|read| read.polygon)).collect();
    let mut barcodes: Vec<Detection> = Vec::new();
    let level = usize::from(effort.is_medium());
    let (mut chances, mut left) = (PATIENCE[level], PIXELS);
    for patch in bar_patches::find(pixels, size, &known) {
        if patch.area() > left {
            continue;
        }
        let mut rest = left;
        let mut found = databar_gray::read(
            pixels,
            size,
            &patch,
            formats,
            SLOPES[level],
            &mut rest,
            &mut known,
        );
        let is_new = |read: &Detection| !barcodes.iter().any(|known| same_symbol(known, read));
        found.retain(is_new);
        if found.is_empty() {
            (chances, left) = (chances - 1, rest);
        } else {
            chances += 1;
        }
        barcodes.append(&mut found);
        if chances == 0 {
            break;
        }
    }
    (!barcodes.is_empty()).then_some(Scan {
        barcodes,
        regions: Vec::new(),
        unfinished: false,
        lines: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::numeric::{f32_u8, usize_f32};

    /// Elements in modules of a `DataBar` symbol, from a bar on.
    const SYMBOL: &str = "111124241319112125121112111243119313231321111";

    /// `count` times the symbol with modules of 1.4 pixels, one under the other on a light
    /// page, too blurred for the scan lines.
    fn page(count: usize) -> (Vec<u8>, [usize; 2]) {
        let mut edges = vec![20.];
        for width in SYMBOL.bytes() {
            edges.push(edges[edges.len() - 1] + f32::from(width - b'0') * 1.4);
        }
        let row: Vec<f32> = (0..180)
            .map(|x| {
                let inside = |bar: &[f32; 2]| {
                    (usize_f32(x + 1).min(bar[1]) - usize_f32(x).max(bar[0])).max(0.)
                };
                230. - 190. * edges.as_chunks::<2>().0.iter().map(inside).sum::<f32>()
            })
            .collect();
        let row =
            |x: usize| (row[x.max(1) - 1] + 2. * row[x] + row[(x + 1).min(row.len() - 1)]) / 4.;
        let height = 60 + 52 * count;
        let gray = (0..height * 180).map(|i| {
            let y = i / 180;
            let bars = (30..30 + 52 * count).contains(&y) && (y - 30) % 52 < 40;
            f32_u8(if bars { row(i % 180) } else { 230. })
        });
        (gray.collect(), [180, height])
    }

    fn texts(scan: Option<&Scan>) -> Vec<&str> {
        let reads = scan.iter().flat_map(|scan| &scan.barcodes);
        reads.map(|read| read.text.as_str()).collect()
    }

    #[test]
    fn known_symbols_are_not_read_again() {
        let (gray, size) = page(3);
        let read = |known: &[Detection]| {
            let known = Scan {
                barcodes: known.to_vec(),
                regions: Vec::new(),
                unfinished: false,
                lines: 0,
            };
            super::read(&gray, size, u64::MAX, Effort::Medium, &[], &[known])
        };
        let all = read(&[]).expect("a scan").barcodes;
        assert_eq!(all.len(), 3);
        assert!(read(&all).is_none());
        // One small symbol in the middle of them hides none of the others.
        let mut small = all[1].clone();
        small.polygon = [[80., 100.], [110., 100.], [110., 110.], [80., 110.]];
        assert_eq!(texts(read(&[small]).as_ref()), ["0113454238512455"; 3]);
    }

    /// The whole scan hands over the pixels of any layout.
    #[test]
    fn color_and_padded_images_read_alike() {
        let (gray, [width, height]) = page(1);
        for (channels, padding) in [(1, 0), (1, 5), (3, 0), (3, 7)] {
            let stride = width * channels + padding;
            let mut data = Vec::new();
            for row in gray.chunks(width) {
                data.extend(row.iter().flat_map(|&value| vec![value; channels]));
                data.resize(data.len() + padding, 0);
            }
            let image = crate::scanner::Image {
                data: &data,
                width,
                height,
                channels,
                stride,
            };
            let options = crate::scanner::ScanOptions::default();
            let scan = crate::scanner::Scanner::default()
                .scan_formats_typed_with_addons(
                    image,
                    options,
                    DATA_BAR,
                    crate::scanner::formats::EanAddOnPolicy::Ignore,
                )
                .unwrap();
            let texts: Vec<_> = scan.barcodes.iter().map(|read| &read.text).collect();
            assert_eq!(
                texts,
                ["0113454238512455"],
                "{channels} channels, {padding} padding"
            );
        }
    }

    #[test]
    fn nothing_is_added_without_a_read() {
        let (gray, size) = page(1);
        let read = |gray: &[u8], formats| read(gray, size, formats, Effort::Medium, &[], &[]);
        assert_eq!(texts(read(&gray, u64::MAX).as_ref()), ["0113454238512455"]);
        assert!(read(&gray, !(DATA_BAR | DATA_BAR_EXPANDED)).is_none());
        assert!(read(&vec![230; gray.len()], u64::MAX).is_none());
    }
}
