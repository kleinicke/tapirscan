//! Whatever an image shows, a scan of it for all formats gives a result with finite outlines, and
//! the same one again.
use tapirscan::{
    EanAddOnPolicy, Format, Formats, Image, Mode, ScanOptions, Scanner, ScannerOptions,
};

/// The bars of "4006381333931" and the modules of "TAPIRSCAN-DM-42".
const EAN13: &[u8] = b"10100011010100111010111101111010001001011001101010100001010000101000010111010010000101100110101";
const DATA_MATRIX: [u16; 16] = [
    0xaaaa, 0xf44f, 0xe540, 0x8533, 0x9544, 0xcb13, 0xa5d2, 0xcda5, 0x80c8, 0xcc17, 0xe898, 0xc731,
    0xadce, 0xf9c5, 0xb022, 0xffff,
];

/// Numbers that are the same in every run.
struct Random(u32);

impl Random {
    fn number(&mut self, range: std::ops::Range<i32>) -> i32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        range.start + (self.0 >> 8).cast_signed() % (range.end - range.start)
    }
}

/// Whether the cell in column `u` and row `v` of a drawing is dark.
fn is_dark(drawing: i32, u: i32, v: i32) -> bool {
    let noise = |u: i32, v: i32| {
        let mixed = u.wrapping_mul(73_856_093) ^ v.wrapping_mul(19_349_663);
        mixed.wrapping_mul(83_492_791) >> 16 & 1 == 0
    };
    match drawing {
        0 => noise(u, v),
        1 => noise(u, 0),
        2 => u & 1 == 0,
        3 => (u ^ v) & 1 == 0,
        4 => {
            let bar = usize::try_from(u).ok().and_then(|u| EAN13.get(u));
            (0..40).contains(&v) && bar == Some(&b'1')
        }
        _ => {
            let row = usize::try_from(v).ok().and_then(|v| DATA_MATRIX.get(v));
            (0..16).contains(&u) && row.is_some_and(|row| row << u & 0x8000 != 0)
        }
    }
}

/// Noise, bars, a checkerboard or a symbol, upright or turned, in any size and place.
fn image(random: &mut Random) -> (Vec<u8>, usize, usize) {
    let [long, short, thin] = [150..400, 20..150, 3..9].map(|range| random.number(range));
    let [width, height] = match random.number(0..6) {
        0 => [thin, long],
        1 => [long, thin],
        2 => [short, long],
        3 => [long, short],
        _ => [long, long],
    };
    let drawing = random.number(0..6);
    // The cells from one pixel to the next one, in 256ths.
    let along = random.number(40..250);
    let across = random.number(0..2) * random.number(-250..250);
    let [left, top] = [width, height].map(|side| random.number(-side / 8..side / 4 + 1));
    let [ink, paper] = [0..256, 0..256].map(|range| random.number(range));
    let grain = random.number(0..2) * random.number(1..60);
    let pixels = (0..width * height).map(|i| {
        let [x, y] = [i % width - left, i / width - top];
        let [u, v] = [x * along + y * across, y * along - x * across].map(|at| at >> 8);
        let level = if is_dark(drawing, u, v) { ink } else { paper };
        let level = level + random.number(-grain..grain + 1);
        u8::try_from(level.clamp(0, 255)).unwrap()
    });
    let [width, height] = [width, height].map(|side| usize::try_from(side).unwrap());
    (pixels.collect(), width, height)
}

#[test]
fn any_image_gives_the_same_finite_result_twice() {
    let mut read = Vec::new();
    for (mode, images) in [(Mode::Low, 80), (Mode::Medium, 80), (Mode::High, 20)] {
        let options = ScannerOptions {
            mode,
            formats: Format::VALUES
                .iter()
                .fold(Formats::ALL, |all, &one| all | one),
            ean_add_on_policy: EanAddOnPolicy::Read,
            ..ScannerOptions::default()
        };
        let mut random = Random(5);
        let mut scanner = Scanner::new(options);
        for case in 0..images {
            let (pixels, w, h) = image(&mut random);
            let scan = |scanner: &mut Scanner| {
                let options = ScanOptions {
                    stop_after_first: case % 4 == 0,
                    ..ScanOptions::default()
                };
                let result = scanner.inspect_with_options(Image::gray(&pixels, w, h), options);
                let result = result.unwrap_or_else(|error| panic!("{mode:?} {case}: {error}"));
                let regions = result.undecoded.iter().map(|region| region.polygon);
                (result.barcodes, regions.collect::<Vec<_>>())
            };
            let (barcodes, regions) = scan(&mut scanner);
            let outlines = barcodes.iter().map(|barcode| &barcode.polygon);
            let mut places = outlines.chain(&regions).flatten().flatten();
            assert!(places.all(|place| place.is_finite()), "{mode:?} {case}");
            // Without what the earlier images left behind.
            let again = scan(&mut Scanner::new(options));
            assert_eq!(again, (barcodes.clone(), regions), "{mode:?} {case}");
            read.extend(barcodes.into_iter().map(|barcode| barcode.text));
        }
    }
    // Some of the drawn symbols are whole.
    for text in ["4006381333931", "TAPIRSCAN-DM-42"] {
        assert!(read.iter().any(|read| read == text), "{text}");
    }
}
