use tapirscan_write::{Error, Format, Options, StructuredAppend, encode};
use tapirscan_write_roundtrip::{DIGITS, Rng, read, zint_path};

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
        let options = Options {
            mode: Some(mode),
            ..Options::default()
        };
        let module = [4.0, 2.5, 5.0, 4.5][i % 4];
        if let Some(got) = read_back(&options, &data, module) {
            assert_eq!(got, data, "mode {mode} {data:?}");
            done += 1;
        }
    }
    assert!(done > 60, "{done}");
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
        let options = Options {
            primary: Some(primary.clone()),
            ..Options::default()
        };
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
        let options = Options {
            eci: Some(eci),
            mode: Some(if i % 2 == 0 { 4 } else { 6 }),
            ..Options::default()
        };
        let got = read_back(&options, &data, 4.0).unwrap();
        assert_eq!(got, data, "eci {eci}");
    }
    for (index, total) in [(1u8, 2u8), (2, 2), (3, 8), (8, 8), (5, 7)] {
        let data = payload(&mut rng, 3, 25);
        let options = Options {
            structured_append: Some(StructuredAppend {
                index,
                count: total,
                id: 0,
            }),
            eci: (index % 2 == 0).then_some(26),
            ..Options::default()
        };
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
    let symbol = encode(
        Format::MaxiCode,
        b"INIT",
        &Options {
            reader_init: true,
            ..Options::default()
        },
    )
    .unwrap();
    let found = read(&symbol, 4.0);
    assert_eq!(found[0].reader_initialization, Some(true));
}

#[test]
fn option_errors() {
    let o = |mode, primary: Option<&str>| Options {
        mode,
        primary: primary.map(String::from),
        ..Options::default()
    };
    assert!(encode(Format::MaxiCode, b"A", &o(Some(2), None)).is_err());
    assert!(encode(Format::MaxiCode, b"A", &o(Some(7), None)).is_err());
    assert!(encode(Format::MaxiCode, b"A", &o(None, Some("ABC 840 001"))).is_ok());
    assert!(encode(Format::MaxiCode, b"A", &o(Some(2), Some("ABC 840 001"))).is_err());
    assert!(encode(Format::MaxiCode, &[b'A'; 200], &o(None, None)).is_err());
    assert!(encode(Format::MaxiCode, &[b'1'; 130], &o(None, None)).is_ok());
}

/// Rows of Zint's `--dump` (33 rows of 30 modules in 4 hex bytes), or `None`
/// when Zint is not installed.
fn zint_dump(args: &[&str], data: &str) -> Option<Vec<Vec<bool>>> {
    let out = std::process::Command::new(zint_path()?)
        .args(["-b", "MAXICODE", "--dump", "-d", data])
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let rows: Vec<Vec<bool>> = text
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
        .collect();
    Some(rows)
}

/// Only payloads whose shortest encoding is unique are compared: where two
/// codeword sequences have equal length (e.g. `ab, Gh`, a three-character
/// shift versus a one-character shift) Zint and this encoder may differ.
// The length comes from the table of cases.
#[allow(clippy::too_many_lines)]
#[test]
fn matches_zint() {
    let cases: &[(&[&str], &str, Options)] = &[
        (
            &["--mode=4"],
            "Hello",
            Options {
                mode: Some(4),
                ..Options::default()
            },
        ),
        (
            &["--mode=4"],
            "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
            Options {
                mode: Some(4),
                ..Options::default()
            },
        ),
        (
            &["--mode=4"],
            "abc def 0123456789012345 xyz",
            Options {
                mode: Some(4),
                ..Options::default()
            },
        ),
        (
            &["--mode=4"],
            "1234567890123456789",
            Options {
                mode: Some(4),
                ..Options::default()
            },
        ),
        (
            &["--mode=5"],
            "Enhanced error correction 42",
            Options {
                mode: Some(5),
                ..Options::default()
            },
        ),
        (
            &["--mode=6"],
            "Reader programming",
            Options {
                mode: Some(6),
                ..Options::default()
            },
        ),
        (
            &["--mode=2", "--primary=123456789840001"],
            "Parcel 7",
            Options {
                primary: Some("123456789 840 001".into()),
                ..Options::default()
            },
        ),
        (
            &["--mode=3", "--primary=B10500016001"],
            "Parcel 8",
            Options {
                primary: Some("B10500 016 001".into()),
                ..Options::default()
            },
        ),
        (
            &["--mode=4", "--eci=26"],
            "Unicode?",
            Options {
                mode: Some(4),
                eci: Some(26),
                ..Options::default()
            },
        ),
        (
            &["--mode=4", "--structapp=2,3"],
            "Part two",
            Options {
                mode: Some(4),
                structured_append: Some(StructuredAppend {
                    index: 2,
                    count: 3,
                    id: 0,
                }),
                ..Options::default()
            },
        ),
    ];
    if zint_path().is_none() {
        eprintln!("zint not available, skipping");
        return;
    }
    let mut compared = 0;
    for (args, data, options) in cases {
        let want = zint_dump(args, data).unwrap_or_else(|| panic!("zint failed: {args:?}"));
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
