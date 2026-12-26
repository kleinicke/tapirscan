use tapirscan_write::augment::{Code, Effects, Scene};
use tapirscan_write::{Error, Format, Options, StructuredAppend, encode};
use tapirscan_write_roundtrip::{
    DIGITS, Rng, read, read_formats_in, zint_for, zint_output, zint_path,
};

const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LOWER: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
const PUNCT: &[u8] = b" .,:/-+*#%&()!?;'\"<>=@[]_{}|~";

fn payload(rng: &mut Rng, kind: usize, len: usize) -> Vec<u8> {
    match kind % 7 {
        0 => rng.string(UPPER, len),
        1 => rng.string(LOWER, len),
        2 => rng.string(DIGITS, len),
        3 => {
            let mut all = UPPER.to_vec();
            all.extend_from_slice(LOWER);
            all.extend_from_slice(DIGITS);
            all.extend_from_slice(PUNCT);
            rng.string(&all, len)
        }
        4 => rng.bytes(len),
        5 => {
            // Runs of digits long enough for numeric compaction.
            let mut d = rng.string(UPPER, len / 4);
            d.extend(rng.string(DIGITS, len / 2 + 9));
            d.extend(rng.string(LOWER, len / 4));
            d
        }
        _ => {
            let mut d = rng.string(UPPER, 2);
            d.extend(rng.string(b"\x1c\x1d\x1e\r\x1b\xe9\xff", len));
            d
        }
    }
}

fn read_back(options: &Options, data: &[u8], module: f32) -> Option<Vec<u8>> {
    let symbol = match encode(Format::MaxiCode, data, options) {
        Ok(s) => s,
        Err(Error::DataTooLong) => return None,
        Err(e) => panic!("encode {data:?} {options:?}: {e}"),
    };
    let found = read(&symbol, module);
    assert!(
        !found.is_empty(),
        "nothing read at {module} px: {data:?} {options:?}"
    );
    let b = &found[0];
    Some(
        b.payload_bytes
            .clone()
            .unwrap_or_else(|| b.text.clone().into_bytes()),
    )
}

#[test]
fn modes_4_5_6() {
    let mut rng = Rng::new(11);
    let mut done = 0;
    for i in 0..90 {
        let mode = [4u8, 5, 6][i % 3];
        let max = if mode == 5 { 70 } else { 90 };
        let len = rng.range(1, max);
        let data = payload(&mut rng, i / 3, len);
        let mut options = Options::default();
        options.mode = Some(mode);
        let module = [4.0, 2.5, 5.0, 4.5][i % 4];
        if let Some(got) = read_back(&options, &data, module) {
            assert_eq!(got, data, "mode {mode} {data:?}");
            done += 1;
        }
    }
    assert!(done > 60, "{done}");
}

/// Gaussian blur of 0.4 modules on symbols tilted 35 and 25 degrees, read in Medium:
/// blur leaves the thresholded rings a fraction of a module off the module centers
/// and joins the outer ring to the data around it.
#[test]
fn blurred_tilted_symbols() {
    let total = 24u16;
    let mut read = 0;
    for seed in 0..total {
        let mut rng = Rng::new(u64::from(seed) + 100);
        let data = rng.string(UPPER, 20);
        let symbol = encode(Format::MaxiCode, &data, &Options::default()).expect("encode");
        let module = 3.5 + 0.5 * f32::from(seed % 3);
        let sample = Scene::new(400, 400)
            .seed(u64::from(seed))
            .effects({
                let mut effects = Effects::default();
                effects.blur = module * 0.4;
                effects.noise = 2.;
                effects.jpeg_quality = 80;
                effects
            })
            .add(
                Code::new(symbol, 200., 200.)
                    .module_size(module)
                    .rotate(f32::from(seed) * 37.)
                    .tilt(35., -25.),
            )
            .render()
            .expect("render");
        let found = read_formats_in(
            &sample.image,
            tapirscan::Format::MaxiCode.into(),
            tapirscan::Mode::Medium,
        );
        read += usize::from(found.iter().any(|b| b.text.as_bytes() == data));
    }
    // 24 of 24 when written; about half before the gray refinement.
    assert!(read >= 22, "{read}/{total}");
}

/// Symbols of under two pixels per module: their bullseye rings binarize one or two
/// pixels wide, too ragged for the cross checks at the frame's scale.
#[test]
fn small_symbols() {
    let total = 24u16;
    let mut read = 0;
    for seed in 0..total {
        let mut rng = Rng::new(u64::from(seed) + 300);
        let data = rng.string(UPPER, 20);
        let symbol = encode(Format::MaxiCode, &data, &Options::default()).expect("encode");
        let module = 1.6 + 0.1 * f32::from(seed % 4);
        let sample = Scene::new(200, 200)
            .seed(u64::from(seed))
            .effects({
                let mut effects = Effects::default();
                effects.blur = 0.4;
                effects.noise = 2.;
                effects.jpeg_quality = 85;
                effects
            })
            .add(
                Code::new(symbol, 100., 100.)
                    .module_size(module)
                    .rotate(f32::from(seed) * 37.),
            )
            .render()
            .expect("render");
        let found = read_formats_in(
            &sample.image,
            tapirscan::Format::MaxiCode.into(),
            tapirscan::Mode::Medium,
        );
        read += usize::from(found.iter().any(|b| b.text.as_bytes() == data));
    }
    // 22 of 24 when written; 11 without the enlarged crops.
    assert!(read >= 20, "{read}/{total}");
}

/// Large symbols drawn with their data rows 7 % closer than the hexagonal tiling around
/// a round bullseye, as some rasterizing encoders draw them. The bullseye then misplaces
/// the outer rows by a module, and at ten or more pixels per module the flat module
/// interiors give the gray refinement no slope to climb toward them.
#[test]
fn large_modules_on_a_compressed_row_pitch() {
    let total = 12u16;
    let mut read = 0;
    for seed in 0..total {
        let mut rng = Rng::new(u64::from(seed) + 200);
        let data = rng.string(UPPER, 20);
        let symbol = encode(Format::MaxiCode, &data, &Options::default()).expect("encode");
        let module = 10. + f32::from(seed % 4) * 2.;
        let (sin, cos) = (f32::from(seed) * 0.65).sin_cos();
        // The bullseye center in modules from the symbol's top-left corner.
        let (cx, cy) = (14.5, 16. * 0.866_025_4 + 0.577_350_3);
        let side = 720u16;
        let image = tapirscan_write::Image {
            width: side.into(),
            height: side.into(),
            channels: 1,
            data: (0..side)
                .flat_map(|row| (0..side).map(move |column| (column, row)))
                .map(|(column, row)| {
                    // Pixel center relative to the frame center, in modules, rotated.
                    let x = (f32::from(column) + 0.5 - 360.) / module;
                    let y = (f32::from(row) + 0.5 - 360.) / module;
                    let (u, v) = (x * cos - y * sin, x * sin + y * cos);
                    let stretch = if u.hypot(v) < 4.6 { 1. } else { 1. / 0.93 };
                    if symbol.dark_at(cx + u, cy + v * stretch) {
                        30
                    } else {
                        225
                    }
                })
                .collect(),
        };
        let found = read_formats_in(
            &image,
            tapirscan::Format::MaxiCode.into(),
            tapirscan::Mode::Medium,
        );
        read += usize::from(found.iter().any(|b| b.text.as_bytes() == data));
    }
    // 12 of 12 when written; 3 with one sample in each module.
    assert!(read >= 11, "{read}/{total}");
}

#[test]
fn modes_2_3() {
    let mut rng = Rng::new(12);
    let mut done = 0;
    for i in 0..60 {
        let numeric = i % 2 == 0;
        let postcode = if numeric {
            let n = rng.range(1, 9);
            String::from_utf8(rng.string(DIGITS, n)).unwrap()
        } else {
            let mut all = UPPER.to_vec();
            all.extend_from_slice(DIGITS);
            let n = rng.range(1, 6);
            String::from_utf8(rng.string(&all, n)).unwrap()
        };
        let country = rng.range(0, 999);
        let class = rng.range(0, 999);
        let primary = format!("{postcode} {country:03} {class:03}");
        let len = rng.range(1, 80);
        let mut data = payload(&mut rng, i / 2, len);
        if i % 5 == 0 {
            let mut d = b"[)>\x1e01\x1d96".to_vec();
            d.extend_from_slice(&data);
            data = d;
        }
        let mut options = Options::default();
        options.primary = Some(primary.clone());
        let mut expected = format!("{postcode}\x1d{country:03}\x1d{class:03}\x1d").into_bytes();
        let mut full = Vec::new();
        if data.starts_with(b"[)>\x1e01\x1d96") && data[7..9].iter().all(u8::is_ascii_digit) {
            full.extend_from_slice(&data[..9]);
            full.append(&mut expected);
            full.extend_from_slice(&data[9..]);
        } else {
            full.append(&mut expected);
            full.extend_from_slice(&data);
        }
        let module = [4.0, 2.5, 5.0][i % 3];
        if let Some(got) = read_back(&options, &data, module) {
            assert_eq!(got, full, "{primary} {data:?}");
            done += 1;
        }
    }
    assert!(done > 40, "{done}");
}

#[test]
fn text_has_the_address() {
    for primary in ["152382802 840 001", "B10500,016,001"] {
        for data in ["Parcel 7", "[)>\x1e01\x1d96Parcel 7", "[)>\x1e01\x1dA6"] {
            let mut options = Options::default();
            options.primary = Some(primary.into());
            let symbol = encode(Format::MaxiCode, data.as_bytes(), &options).unwrap();
            assert_eq!(read(&symbol, 4.0)[0].text, symbol.text, "{primary} {data}");
        }
    }
}

#[test]
fn eci_append_and_init() {
    let mut rng = Rng::new(13);
    // The reader converts only the ECIs of its decoder; others make it
    // refuse the symbol, so the long ECI forms are covered by a unit test.
    for (i, eci) in [3u32, 899, 26, 20, 170, 1, 899].into_iter().enumerate() {
        let data = if matches!(eci, 26 | 20 | 170) {
            rng.string(b"ABCxyz 019", 20)
        } else {
            payload(&mut rng, i, 20)
        };
        let mut options = Options::default();
        options.eci = Some(eci);
        options.mode = Some(if i % 2 == 0 { 4 } else { 6 });
        let got = read_back(&options, &data, 4.0).unwrap();
        assert_eq!(got, data, "eci {eci}");
    }
    for (index, total) in [(1u8, 2u8), (2, 2), (3, 8), (8, 8), (5, 7)] {
        let data = payload(&mut rng, 3, 25);
        let mut options = Options::default();
        options.structured_append = Some(StructuredAppend::new(index, total, 0));
        options.eci = (index % 2 == 0).then_some(26);
        let symbol = encode(Format::MaxiCode, &data, &options).unwrap();
        let found = read(&symbol, 4.0);
        let sa = found[0]
            .structured_append
            .as_ref()
            .expect("structured append");
        assert_eq!(
            (sa.index, sa.count),
            (usize::from(index), usize::from(total))
        );
        let got = found[0].payload_bytes.clone().unwrap();
        assert_eq!(got, data);
    }
    let symbol = encode(Format::MaxiCode, b"INIT", &{
        let mut o = Options::default();
        o.reader_init = true;
        o
    })
    .unwrap();
    let found = read(&symbol, 4.0);
    assert!(found[0].reader_initialization);
}

#[test]
fn option_errors() {
    let o = |mode, primary: Option<&str>| {
        let mut o = Options::default();
        o.mode = mode;
        o.primary = primary.map(String::from);
        o
    };
    assert!(encode(Format::MaxiCode, b"A", &o(Some(2), None)).is_err());
    assert!(encode(Format::MaxiCode, b"A", &o(Some(4), Some("ABC 840 001"))).is_err());
    assert!(encode(Format::MaxiCode, b"A", &o(Some(7), None)).is_err());
    assert!(encode(Format::MaxiCode, b"A", &o(None, Some("ABC 840 001"))).is_ok());
    assert!(encode(Format::MaxiCode, b"A", &o(Some(2), Some("ABC 840 001"))).is_err());
    assert!(encode(Format::MaxiCode, &[b'A'; 200], &o(None, None)).is_err());
    assert!(encode(Format::MaxiCode, &[b'1'; 130], &o(None, None)).is_ok());
}

/// Rows of Zint's `--dump` (33 rows of 30 modules in 4 hex bytes).
fn zint_dump(args: &[&str], data: &str) -> Vec<Vec<bool>> {
    let mut command = std::process::Command::new(zint_path().expect("zint"));
    command
        .args(["-b", "MAXICODE", "--dump", "-d", data])
        .args(args);
    String::from_utf8(zint_output(&mut command))
        .expect("zint dump")
        .lines()
        .map(|line| {
            let bytes: Vec<u8> = line
                .split_whitespace()
                .map(|h| u8::from_str_radix(h, 16).unwrap())
                .collect();
            (0..30)
                .map(|x| bytes[x / 8] & (0x80 >> (x % 8)) != 0)
                .collect()
        })
        .collect()
}

/// Only payloads whose shortest encoding is unique are compared: where two
/// codeword sequences have equal length (e.g. `ab, Gh`, a three-character
/// shift versus a one-character shift) Zint and this encoder may differ.
// The length comes from the table of cases.
#[allow(clippy::too_many_lines)]
#[test]
fn matches_zint() {
    let cases: &[(&[&str], &str, Options)] = &[
        (&["--mode=4"], "Hello", {
            let mut o = Options::default();
            o.mode = Some(4);
            o
        }),
        (&["--mode=4"], "ABCDEFGHIJKLMNOPQRSTUVWXYZ", {
            let mut o = Options::default();
            o.mode = Some(4);
            o
        }),
        (&["--mode=4"], "abc def 0123456789012345 xyz", {
            let mut o = Options::default();
            o.mode = Some(4);
            o
        }),
        (&["--mode=4"], "1234567890123456789", {
            let mut o = Options::default();
            o.mode = Some(4);
            o
        }),
        (&["--mode=5"], "Enhanced error correction 42", {
            let mut o = Options::default();
            o.mode = Some(5);
            o
        }),
        (&["--mode=6"], "Reader programming", {
            let mut o = Options::default();
            o.mode = Some(6);
            o
        }),
        (&["--mode=2", "--primary=123456789840001"], "Parcel 7", {
            let mut o = Options::default();
            o.primary = Some("123456789 840 001".into());
            o
        }),
        (&["--mode=3", "--primary=B10500016001"], "Parcel 8", {
            let mut o = Options::default();
            o.primary = Some("B10500 016 001".into());
            o
        }),
        (&["--mode=4", "--eci=26"], "Unicode?", {
            let mut o = Options::default();
            o.mode = Some(4);
            o.eci = Some(26);
            o
        }),
        (&["--mode=4", "--structapp=2,3"], "Part two", {
            let mut o = Options::default();
            o.mode = Some(4);
            o.structured_append = Some(StructuredAppend::new(2, 3, 0));
            o
        }),
    ];
    if zint_for("matches_zint").is_none() {
        return;
    }
    let mut compared = 0;
    for (args, data, options) in cases {
        let want = zint_dump(args, data);
        let symbol = encode(Format::MaxiCode, data.as_bytes(), options).unwrap();
        let tapirscan_write::SymbolKind::Hexagonal(m) = &symbol.kind else {
            panic!("not hexagonal");
        };
        assert_eq!((m.width, m.height), (30, 33));
        assert_eq!(want.len(), 33, "{args:?}");
        for (y, row) in want.iter().enumerate() {
            for (x, &dark) in row.iter().enumerate() {
                assert_eq!(m.get(x, y), dark, "{args:?} {data:?} module ({x},{y})");
            }
        }
        compared += 1;
    }
    eprintln!("{compared} symbols identical to Zint");
}
